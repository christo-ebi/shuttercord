//! `fxctl`: drive the companion core from the shell. Read-only by default; anything
//! that changes the SD card needs `--scratch-card` (plan §10.1).

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use fx_proto::{codes, dataset::PropForm, policy::Policy};
use fx_session::{CameraEntry, ImportOptions, ImportProgress, PtpSession};
use fx_transport::{
    AnyTransport, PtpTransport,
    sim::SimCamera,
    usb::{self, UsbMode, UsbTransport},
};

#[derive(Parser)]
#[command(version, about = "X-T200 companion command-line tool")]
struct Cli {
    /// Use the built-in simulated camera instead of USB.
    #[arg(long, global = true)]
    sim: bool,
    /// Accept PTP devices from any vendor (for testing with other cameras/phones).
    #[arg(long, global = true)]
    any_vendor: bool,
    /// Pick a USB device by `bus:address` when more than one is connected.
    #[arg(long, global = true)]
    device: Option<String>,
    /// Allow operations that change the SD card. Only with a scratch card inserted.
    #[arg(long, global = true)]
    scratch_card: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List connected cameras (USB PTP/UVC) and V4L2 video devices.
    Devices,
    /// Show DeviceInfo and storage details.
    Info,
    /// Dump every supported device property descriptor (read-only).
    Props,
    /// List files on the card.
    Ls {
        /// Show handles, formats and dimensions.
        #[arg(short, long)]
        long: bool,
    },
    /// Download files by camera path, file name or handle.
    Get {
        files: Vec<String>,
        #[arg(short, long, default_value = ".")]
        out: PathBuf,
    },
    /// Import the whole card (new files only) into per-day folders.
    Import {
        /// Destination; defaults to ~/Pictures/X-T200.
        #[arg(short, long)]
        dest: Option<PathBuf>,
        /// Put every file directly in the destination.
        #[arg(long)]
        flat: bool,
    },
    /// Save the camera's thumbnail of a file.
    Thumb {
        file: String,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Delete files from the card (requires --scratch-card).
    Rm { files: Vec<String> },
    /// USB WEBCAM mode helpers.
    Webcam {
        #[command(subcommand)]
        command: WebcamCommand,
    },
}

#[derive(Subcommand)]
enum WebcamCommand {
    /// List capture devices, marking FUJIFILM ones.
    List,
    /// Stream for a few frames, report the frame rate and save the last frame.
    Snap {
        /// Video device; defaults to the first FUJIFILM one.
        #[arg(short, long)]
        video: Option<PathBuf>,
        #[arg(short, long, default_value = "snap.jpg")]
        out: PathBuf,
        #[arg(long, default_value_t = 30)]
        frames: u32,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let policy = Policy {
        scratch_card: cli.scratch_card,
    };

    match &cli.command {
        Command::Devices => devices(&cli),
        Command::Webcam { command } => webcam(command),
        Command::Info => {
            let mut s = connect(&cli, policy).await?;
            info(&mut s).await
        }
        Command::Props => {
            let mut s = connect(&cli, policy).await?;
            props(&mut s).await
        }
        Command::Ls { long } => {
            let mut s = connect(&cli, policy).await?;
            for f in s.list_files().await? {
                if *long {
                    let i = &f.info;
                    println!(
                        "{:>8}  {:<10}  {:>10}  {:>9}  {}  {}",
                        f.handle,
                        codes::label(
                            codes::object_formats::name(i.object_format),
                            i.object_format
                        ),
                        i.compressed_size,
                        format!("{}x{}", i.image_pix_width, i.image_pix_height),
                        i.capture_date,
                        f.path
                    );
                } else {
                    println!("{}", f.path);
                }
            }
            s.close().await?;
            Ok(())
        }
        Command::Get { files, out } => {
            let mut s = connect(&cli, policy).await?;
            let entries = resolve(&mut s, files).await?;
            let opts = ImportOptions {
                dest: out.clone(),
                by_date: false,
            };
            run_import(&mut s, &entries, &opts).await
        }
        Command::Import { dest, flat } => {
            let mut s = connect(&cli, policy).await?;
            let dest = match dest {
                Some(d) => d.clone(),
                None => default_import_dir()?,
            };
            let entries = s.list_files().await?;
            println!("{} files on card → {}", entries.len(), dest.display());
            let opts = ImportOptions {
                dest,
                by_date: !flat,
            };
            run_import(&mut s, &entries, &opts).await
        }
        Command::Thumb { file, out } => {
            let mut s = connect(&cli, policy).await?;
            let entry = resolve(&mut s, std::slice::from_ref(file)).await?.remove(0);
            let jpeg = s.thumbnail(entry.handle).await?;
            std::fs::write(out, &jpeg)?;
            println!("{} ({} bytes)", out.display(), jpeg.len());
            Ok(())
        }
        Command::Rm { files } => {
            if !cli.scratch_card {
                bail!(
                    "rm changes the SD card; pass --scratch-card (and only with a scratch card in the camera)"
                );
            }
            let mut s = connect(&cli, policy).await?;
            for e in resolve(&mut s, files).await? {
                s.delete(e.handle).await?;
                println!("deleted {}", e.path);
            }
            Ok(())
        }
    }
}

async fn connect(cli: &Cli, policy: Policy) -> Result<PtpSession<AnyTransport>> {
    let transport = if cli.sim {
        AnyTransport::Sim(SimCamera::new(12))
    } else {
        let vendor = (!cli.any_vendor).then_some(fx_model::FUJIFILM_VID);
        let mut cams: Vec<_> = usb::list_cameras(vendor)?
            .into_iter()
            .filter(|c| c.mode == UsbMode::Ptp)
            .collect();
        if let Some(sel) = &cli.device {
            cams.retain(|c| format!("{}:{}", c.bus, c.address) == *sel);
        }
        let cam = match cams.len() {
            0 => {
                let webcam = usb::list_cameras(vendor)?
                    .into_iter()
                    .any(|c| c.mode == UsbMode::Webcam);
                if webcam {
                    bail!(
                        "the camera is in USB WEBCAM mode; set USB MODE → USB CARD READER for file access"
                    );
                }
                bail!(
                    "no FUJIFILM camera in USB CARD READER mode found. Check the cable is data-capable, \
                     the camera is on, and USB MODE is USB CARD READER (or try --sim)"
                );
            }
            1 => cams.remove(0),
            _ => bail!(
                "several cameras found; pick one with --device:\n{}",
                cams.iter()
                    .map(|c| format!("  {}:{}  {}", c.bus, c.address, c.label()))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        };
        AnyTransport::Usb(UsbTransport::open(&cam)?)
    };
    let label = transport.describe();
    let mut s = PtpSession::new(transport, policy);
    s.open()
        .await
        .with_context(|| format!("opening session on {label}"))?;
    Ok(s)
}

fn devices(cli: &Cli) -> Result<()> {
    let vendor = (!cli.any_vendor).then_some(fx_model::FUJIFILM_VID);
    let cams = usb::list_cameras(vendor)?;
    println!(
        "USB cameras{}:",
        if cli.any_vendor {
            ""
        } else {
            " (FUJIFILM only; --any-vendor for all)"
        }
    );
    if cams.is_empty() {
        println!("  none");
    }
    for c in &cams {
        let mode = match c.mode {
            UsbMode::Ptp => "USB CARD READER (PTP)",
            UsbMode::Webcam => "USB WEBCAM (UVC)",
        };
        println!("  {}:{}  {}  — {mode}", c.bus, c.address, c.label());
    }
    println!("Video capture devices:");
    let vids = fx_v4l::list_devices();
    if vids.is_empty() {
        println!("  none");
    }
    for v in vids {
        print_video(&v);
    }
    Ok(())
}

fn print_video(v: &fx_v4l::VideoDevice) {
    let fuji = v
        .usb_id
        .is_some_and(|(vid, _)| vid == fx_model::FUJIFILM_VID);
    println!(
        "  {}  {}{}  [{}]",
        v.path.display(),
        v.card,
        if fuji { "  ← FUJIFILM" } else { "" },
        v.driver
    );
    for (fmt, sizes) in &v.formats {
        let s: Vec<String> = sizes.iter().map(|(w, h)| format!("{w}x{h}")).collect();
        println!("      {fmt}: {}", s.join(" "));
    }
}

async fn info(s: &mut PtpSession<AnyTransport>) -> Result<()> {
    let di = s.device_info().cloned().unwrap();
    println!("Link:          {}", s.transport().describe());
    println!("Manufacturer:  {}", di.manufacturer);
    println!("Model:         {}", di.model);
    println!("Firmware:      {}", di.device_version);
    println!("Serial:        {}", di.serial_number);
    println!(
        "PTP version:   {}.{:02}",
        di.standard_version / 100,
        di.standard_version % 100
    );
    println!(
        "Vendor ext:    0x{:08X} v{} {:?}",
        di.vendor_extension_id, di.vendor_extension_version, di.vendor_extension_desc
    );
    let names = |codes: &[u16], f: fn(u16) -> Option<&'static str>| {
        codes
            .iter()
            .map(|&c| codes::label(f(c), c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "Operations:    {}",
        names(&di.operations_supported, codes::operations::name)
    );
    println!(
        "Events:        {}",
        names(&di.events_supported, codes::events::name)
    );
    println!(
        "Properties:    {}",
        names(&di.device_properties_supported, codes::properties::name)
    );
    println!(
        "Image formats: {}",
        names(&di.image_formats, codes::object_formats::name)
    );
    for id in s.storage_ids().await? {
        match s.storage_info(id).await {
            Ok(si) => println!(
                "Storage 0x{id:08X}: {} {:?} — {:.1} GB free of {:.1} GB, ~{} shots left",
                si.description,
                si.volume_label,
                si.free_space_bytes as f64 / 1e9,
                si.max_capacity as f64 / 1e9,
                si.free_space_images
            ),
            Err(e) => println!("Storage 0x{id:08X}: {e}"),
        }
    }
    s.close().await?;
    Ok(())
}

async fn props(s: &mut PtpSession<AnyTransport>) -> Result<()> {
    let codes_list = s.device_info().unwrap().device_properties_supported.clone();
    for code in codes_list {
        let name = codes::label(codes::properties::name(code), code);
        match s.prop_desc(code).await {
            Ok(d) => {
                let form = match &d.form {
                    PropForm::None => String::new(),
                    PropForm::Range { min, max, step } => {
                        format!("  range {min}..{max} step {step}")
                    }
                    PropForm::Enum(v) => {
                        format!(
                            "  enum [{}]",
                            v.iter()
                                .map(|x| x.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                };
                println!(
                    "0x{code:04X} {name:<28} {} type 0x{:04X} = {}{form}",
                    if d.writable { "rw" } else { "ro" },
                    d.datatype,
                    d.current
                );
            }
            Err(e) => println!("0x{code:04X} {name:<28} error: {e}"),
        }
    }
    s.close().await?;
    Ok(())
}

/// Match arguments against handle, full camera path, or bare file name.
async fn resolve(s: &mut PtpSession<AnyTransport>, wanted: &[String]) -> Result<Vec<CameraEntry>> {
    if wanted.is_empty() {
        bail!("name at least one file (see `fxctl ls`)");
    }
    let all = s.list_files().await?;
    wanted
        .iter()
        .map(|w| {
            all.iter()
                .find(|e| {
                    w.parse::<u32>().ok() == Some(e.handle)
                        || e.path == *w
                        || e.info.filename.eq_ignore_ascii_case(w)
                })
                .cloned()
                .with_context(|| format!("no file {w:?} on the camera"))
        })
        .collect()
}

async fn run_import(
    s: &mut PtpSession<AnyTransport>,
    entries: &[CameraEntry],
    opts: &ImportOptions,
) -> Result<()> {
    let started = Instant::now();
    let mut current = String::new();
    let report = fx_session::import(s, entries, opts, &mut |p| match p {
        ImportProgress::Started {
            index, count, path, ..
        } => {
            current = format!("[{}/{count}] {path}", index + 1);
        }
        ImportProgress::Bytes { done, total, .. } => {
            let pct = if total > 0 { done * 100 / total } else { 100 };
            eprint!("\r\x1b[2K{current}  {pct:>3}%");
            let _ = std::io::stderr().flush();
        }
        ImportProgress::Finished { path, .. } => {
            eprintln!("\r\x1b[2K{current}  → {}", path.display())
        }
        ImportProgress::Skipped { .. } => {}
        ImportProgress::Failed { path, error, .. } => eprintln!("\r\x1b[2K{path}: FAILED: {error}"),
    })
    .await;
    s.close().await.ok();
    let secs = started.elapsed().as_secs_f64().max(0.001);
    println!(
        "{} copied ({:.1} MB, {:.1} MB/s), {} already present, {} failed",
        report.copied.len(),
        report.bytes as f64 / 1e6,
        report.bytes as f64 / 1e6 / secs,
        report.skipped,
        report.failed.len()
    );
    if !report.failed.is_empty() {
        bail!("{} files failed", report.failed.len());
    }
    Ok(())
}

fn default_import_dir() -> Result<PathBuf> {
    let dirs = directories::UserDirs::new().context("no home directory")?;
    let base = dirs
        .picture_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dirs.home_dir().join("Pictures"));
    Ok(base.join("X-T200"))
}

fn webcam(cmd: &WebcamCommand) -> Result<()> {
    match cmd {
        WebcamCommand::List => {
            for v in fx_v4l::list_devices() {
                print_video(&v);
            }
            Ok(())
        }
        WebcamCommand::Snap { video, out, frames } => {
            let path = match video {
                Some(p) => p.clone(),
                None => fx_v4l::list_devices()
                    .into_iter()
                    .find(|v| v.usb_id.is_some_and(|(vid, _)| vid == fx_model::FUJIFILM_VID))
                    .map(|v| v.path)
                    .context("no FUJIFILM webcam found; set USB MODE → USB WEBCAM, or pass --video /dev/videoN")?,
            };
            let mut cap = fx_v4l::Capture::start(&path, (1920, 1080))?;
            println!(
                "{}: {} {}x{}",
                path.display(),
                cap.format,
                cap.width,
                cap.height
            );
            let start = Instant::now();
            let mut last = None;
            for _ in 0..*frames {
                last = Some(cap.next_frame(Duration::from_secs(3))?);
            }
            let fps = *frames as f64 / start.elapsed().as_secs_f64();
            match last {
                Some(fx_v4l::Frame::Jpeg(j)) => {
                    std::fs::write(out, fx_proto::mjpeg::ensure_huffman_tables(&j))?
                }
                Some(fx_v4l::Frame::Rgba {
                    width,
                    height,
                    pixels,
                }) => write_ppm(out, width, height, &pixels)?,
                None => bail!("no frames"),
            }
            println!(
                "{frames} frames at {fps:.1} fps; last frame saved to {}",
                out.display()
            );
            Ok(())
        }
    }
}

/// Uncompressed fallback for YUYV devices (keeps fxctl free of an image encoder).
fn write_ppm(out: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
    let out = out.with_extension("ppm");
    let mut data = format!("P6\n{w} {h}\n255\n").into_bytes();
    data.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(&out, data)?;
    println!("(YUYV device: saved as {})", out.display());
    Ok(())
}
