//! `fxctl`: drive the companion core from the shell. Read-only by default; anything
//! that changes the SD card needs `--scratch-card` (plan §10.1).

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod wifi;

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
    /// Talk to the camera over Wi-Fi instead of USB: wakes it over BLE (needs
    /// `ble pair`), joins its network, and restores your Wi-Fi afterwards.
    #[arg(long, global = true)]
    wifi: bool,
    /// Wi-Fi interface to use with --wifi (default: the first Wi-Fi device).
    #[arg(long, global = true)]
    wifi_interface: Option<String>,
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
    /// Show ObjectInfo for object handles (read-only).
    Objinfo { handles: Vec<u32> },
    /// Read raw property values by code, e.g. `getprop 0xD212 0xDF00` (read-only).
    /// 0xD212 (Fuji event list) is decoded as (property, value) pairs.
    Getprop { codes: Vec<String> },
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
    /// Wi-Fi (PTP/IP) probing and, later, control (plan §10.5).
    Wifi {
        #[command(subcommand)]
        command: wifi::WifiCommand,
    },
    /// Bluetooth LE probing (read-only; plan §10.4).
    Ble {
        /// Adapter to use, e.g. hci0 (default: the first one).
        #[arg(long)]
        adapter: Option<String>,
        #[command(subcommand)]
        command: BleCommand,
    },
}

#[derive(Subcommand)]
enum BleCommand {
    /// Listen for advertisements and list FUJIFILM devices (company ID 0x04D8).
    Scan {
        #[arg(short, long, default_value_t = 8)]
        seconds: u64,
        /// List every advertiser, not just FUJIFILM ones.
        #[arg(long)]
        all: bool,
        /// Save the results as JSON.
        #[arg(long)]
        json: Option<PathBuf>,
    },
    /// Connect without pairing and dump the GATT map.
    Gatt {
        /// Device address, e.g. AA:BB:CC:DD:EE:FF.
        address: String,
        /// Save the map as JSON (e.g. under captures/ble/gatt/).
        #[arg(long)]
        json: Option<PathBuf>,
        /// Skip reading characteristic values (reads can trigger pairing on encrypted ones).
        #[arg(long)]
        no_read: bool,
    },
    /// Subscribe to a characteristic and print notifications until Ctrl-C.
    Watch {
        address: String,
        /// Characteristic UUID (full form, or 0xNNNN for SIG ones).
        characteristic: String,
    },
    /// Pair with a camera in PAIRING REGISTRATION and save the pairing.
    ///
    /// The camera keeps one pairing destination, so this may replace your phone.
    Pair {
        /// Name shown on the camera (ASCII, at most 26 characters).
        #[arg(long)]
        name: Option<String>,
        /// How long to look for a camera in pairing registration.
        #[arg(short, long, default_value_t = 15)]
        seconds: u64,
    },
    /// List saved pairings.
    Paired,
    /// Delete a saved pairing (the camera keeps its side until re-registered).
    Forget { address: String },
    /// Set the camera clock to this computer's local time, optionally with a location.
    Sync {
        /// Camera address (default: the only saved pairing).
        #[arg(long)]
        address: Option<String>,
        /// Latitude in degrees (needs --lon).
        #[arg(long, requires = "lon", allow_hyphen_values = true)]
        lat: Option<f64>,
        /// Longitude in degrees (needs --lat).
        #[arg(long, requires = "lat", allow_hyphen_values = true)]
        lon: Option<f64>,
        /// Altitude in metres.
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        alt: i32,
    },
    /// Ask the camera to start Wi-Fi for live view or for importing images.
    Wifi {
        #[arg(value_enum)]
        function: WifiFunctionArg,
        #[arg(long)]
        address: Option<String>,
        /// Seconds to wait for the camera to report Wi-Fi ready.
        #[arg(long, default_value_t = 20)]
        timeout: u64,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(crate) enum WifiFunctionArg {
    /// "Live view shooting".
    Live,
    /// "Import images selected on app".
    Import,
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
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,fx_ble_bluez=info".into()),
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
        Command::Ble { adapter, command } => ble(adapter.as_deref(), command).await,
        Command::Wifi { command } => wifi::run(command).await,
        Command::Info => {
            let mut s = connect(&cli, policy).await?;
            info(&mut s).await
        }
        Command::Objinfo { handles } => {
            let mut s = connect(&cli, policy).await?;
            s.prepare_files().await?;
            for &h in handles {
                match s.object_info(h).await {
                    Ok(i) => println!(
                        "{h:>6}  {:<10} {:>10} B  {}x{}  {}  {}  thumb {} B  parent 0x{:X} storage 0x{:08X}",
                        codes::label(
                            codes::object_formats::name(i.object_format),
                            i.object_format
                        ),
                        i.compressed_size,
                        i.image_pix_width,
                        i.image_pix_height,
                        i.capture_date,
                        i.filename,
                        i.thumb_compressed_size,
                        i.parent_object,
                        i.storage_id
                    ),
                    Err(e) => println!("{h:>6}  error: {e}"),
                }
            }
            s.close().await.ok();
            Ok(())
        }
        Command::Getprop { codes } => {
            let parsed: Vec<u16> = codes
                .iter()
                .map(|c| {
                    u16::from_str_radix(c.trim_start_matches("0x").trim_start_matches("0X"), 16)
                })
                .collect::<Result<_, _>>()
                .context("property codes are hex, e.g. 0xD212")?;
            let mut s = connect(&cli, policy).await?;
            for code in parsed {
                let name = codes::label(codes::properties::name(code), code);
                match s
                    .get_data(codes::operations::GET_DEVICE_PROP_VALUE, &[code as u32])
                    .await
                {
                    Ok(v) => {
                        println!(
                            "0x{code:04X} {name:<24} [{}] {}",
                            v.len(),
                            fx_proto::ble::hex(&v)
                        );
                        if code == 0xD212 {
                            for (prop, value) in fx_proto::dataset::decode_fuji_events(&v) {
                                println!("    0x{prop:04X} = 0x{value:X} ({value})");
                            }
                        }
                    }
                    Err(e) => println!("0x{code:04X} {name:<24} error: {e}"),
                }
            }
            s.close().await.ok();
            Ok(())
        }
        Command::Props => {
            let mut s = connect(&cli, policy).await?;
            props(&mut s).await
        }
        Command::Ls { long } => {
            let mut s = connect(&cli, policy).await?;
            for f in s.files().await? {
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
            let entries = s.files().await?;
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

/// An open session, plus whatever must be undone when it ends (the Wi-Fi network).
struct Connection {
    session: PtpSession<AnyTransport>,
    wifi: Option<wifi::WifiGuard>,
    /// Object count once the Wi-Fi gallery has been entered.
    gallery: Option<u32>,
}

impl Connection {
    /// Over Wi-Fi the card is hidden until the client declares a mode; enter the
    /// gallery once (this writes allowlisted Fuji protocol properties).
    async fn prepare_files(&mut self) -> Result<()> {
        if self.wifi.is_some() && self.gallery.is_none() {
            let n = self
                .session
                .fuji_wifi_enter_gallery()
                .await
                .context("entering the camera's gallery over Wi-Fi")?;
            eprintln!("Camera reports {n} object(s).");
            self.gallery = Some(n);
        }
        Ok(())
    }

    /// Every file on the card: folder walk over USB, handles 1..=N over Wi-Fi.
    async fn files(&mut self) -> Result<Vec<CameraEntry>> {
        self.prepare_files().await?;
        Ok(match self.gallery {
            Some(n) => self.session.list_files_by_index(n).await?,
            None => self.session.list_files().await?,
        })
    }
}

impl std::ops::Deref for Connection {
    type Target = PtpSession<AnyTransport>;
    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl std::ops::DerefMut for Connection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}

async fn connect(cli: &Cli, policy: Policy) -> Result<Connection> {
    if cli.wifi {
        let (session, guard) = wifi::connect_camera(
            cli.wifi_interface.as_deref(),
            policy,
            fx_proto::ble_payload::WifiFunction::ImportSelectedOnApp,
        )
        .await?;
        return Ok(Connection {
            session,
            wifi: Some(guard),
            gallery: None,
        });
    }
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
    Ok(Connection {
        session: s,
        wifi: None,
        gallery: None,
    })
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
async fn resolve(s: &mut Connection, wanted: &[String]) -> Result<Vec<CameraEntry>> {
    if wanted.is_empty() {
        bail!("name at least one file (see `fxctl ls`)");
    }
    let all = s.files().await?;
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

async fn ble(adapter: Option<&str>, cmd: &BleCommand) -> Result<()> {
    use fx_proto::ble;
    use fx_transport::ble::BleLink;

    let bluez = fx_ble_bluez::Bluez::new(adapter).await?;
    match cmd {
        BleCommand::Scan { seconds, all, json } => {
            eprintln!("Scanning on {} for {seconds} s…", bluez.adapter_name());
            let found = bluez.scan(Duration::from_secs(*seconds)).await?;
            let total = found.len();
            let shown: Vec<_> = found
                .into_iter()
                .filter(|d| *all || d.fujifilm_payload().is_some())
                .collect();
            for d in &shown {
                println!(
                    "{}  {:>4} dBm  {:<24} {}{}",
                    d.address,
                    d.rssi.map(|r| r.to_string()).unwrap_or_else(|| "?".into()),
                    d.name.as_deref().unwrap_or("(no name)"),
                    if d.paired { "[paired] " } else { "" },
                    if d.connected { "[connected]" } else { "" },
                );
                for (id, data) in &d.manufacturer_data {
                    let company = ble::company_ids::name(*id).unwrap_or("");
                    println!(
                        "      mfr 0x{id:04X} {company:<9} [{}] {}",
                        data.len(),
                        ble::hex(data)
                    );
                }
                for u in &d.service_uuids {
                    let label = ble::parse_uuid(u).and_then(ble::uuid_name).unwrap_or("");
                    println!("      uuid {u} {label}");
                }
            }
            if shown.is_empty() {
                println!(
                    "No FUJIFILM advertisers among {total} device(s). On the camera open \
                     Bluetooth SETTINGS → PAIRING REGISTRATION, or use --all."
                );
            }
            if let Some(path) = json {
                write_json(path, &shown)?;
                eprintln!("saved {}", path.display());
            }
            Ok(())
        }
        BleCommand::Gatt {
            address,
            json,
            no_read,
        } => {
            eprintln!("Connecting to {address} (no pairing)…");
            let link = bluez.connect(address).await?;
            let map = link.gatt_map(!no_read).await;
            link.disconnect().await.ok();
            let map = map?;
            for s in &map {
                println!(
                    "service {} {}{}",
                    s.uuid,
                    s.name.unwrap_or(""),
                    if s.primary { "" } else { " (secondary)" }
                );
                for c in &s.characteristics {
                    println!(
                        "  char {} {:<24} [{}]",
                        c.uuid,
                        c.name.unwrap_or(""),
                        c.flags.join(",")
                    );
                    for d in &c.descriptors {
                        println!("    desc {d}");
                    }
                    if let Some(v) = &c.value {
                        match &c.text {
                            Some(t) => println!("    value {t:?}  ({v})"),
                            None => println!("    value {v}"),
                        }
                    }
                    if let Some(e) = &c.read_error {
                        println!("    read error: {e}");
                    }
                }
            }
            let skipped = map
                .iter()
                .flat_map(|s| &s.characteristics)
                .filter_map(|c| c.read_error.as_deref())
                .find(|e| e.starts_with("not attempted"));
            if let Some(why) = skipped {
                eprintln!(
                    "Note: the device closed the connection mid-dump ({}). Unregistered clients \
                     can't read the camera's vendor characteristics.",
                    why.trim_start_matches("not attempted: ")
                );
            }
            if let Some(path) = json {
                write_json(path, &map)?;
                eprintln!("saved {}", path.display());
            }
            Ok(())
        }
        BleCommand::Watch {
            address,
            characteristic,
        } => {
            let uuid = ble::parse_uuid(characteristic)
                .context("characteristic must be a UUID or 0xNNNN")?;
            let link = bluez.connect(address).await?;
            let mut rx = link.subscribe(uuid).await?;
            eprintln!(
                "Watching {} on {address}; Ctrl-C to stop.",
                ble::uuid_short(uuid)
            );
            let start = Instant::now();
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    v = rx.recv() => match v {
                        Some(v) => println!("{:>9.3}s  [{}] {}", start.elapsed().as_secs_f64(), v.len(), ble::hex(&v)),
                        None => { eprintln!("subscription ended"); break; }
                    },
                }
            }
            drop(rx);
            link.disconnect().await.ok();
            Ok(())
        }
        BleCommand::Pair { name, seconds } => ble_pair(&bluez, name.as_deref(), *seconds).await,
        BleCommand::Paired => {
            let store = fx_store::Store::load()?;
            if store.pairings.is_empty() {
                println!("No saved pairings. Pair with `fxctl ble pair`.");
            }
            for p in &store.pairings {
                println!(
                    "{}  {} fw {}  Wi-Fi {}  as {:?}",
                    p.address, p.model, p.firmware, p.wifi_ssid, p.client_name
                );
            }
            Ok(())
        }
        BleCommand::Forget { address } => {
            let mut store = fx_store::Store::load()?;
            if !store.remove(address) {
                bail!("no saved pairing for {address}");
            }
            store.save()?;
            println!("Forgot {address}.");
            Ok(())
        }
        BleCommand::Sync {
            address,
            lat,
            lon,
            alt,
        } => {
            let location = match (lat, lon) {
                (Some(lat), Some(lon)) => {
                    // Validate now; the fix is rebuilt with a fresh timestamp when the camera asks.
                    fx_proto::ble_payload::GeoFix::new(*lat, *lon, *alt, utc_now())
                        .context("latitude must be within ±90 and longitude within ±180")?;
                    Some((*lat, *lon, *alt))
                }
                _ => None,
            };
            let cam = connect_paired(&bluez, address.as_deref()).await?;
            let result = async {
                let mut events = cam.subscribe_events().await?;
                let fix = |(lat, lon, alt): (f64, f64, i32)| {
                    move || {
                        fx_proto::ble_payload::GeoFix::new(lat, lon, alt, utc_now())
                            .expect("validated above")
                    }
                };
                let fix_fn = location.map(fix);
                let served = cam
                    .serve_requests(
                        &mut events,
                        &local_now,
                        fix_fn.as_ref().map(|f| f as &(dyn Fn() -> _ + Sync)),
                        SERVE_WINDOW,
                        true,
                    )
                    .await?;
                report_served(&served, location.is_some());
                anyhow::Ok(())
            }
            .await;
            cam.into_inner().disconnect().await.ok();
            result
        }
        BleCommand::Wifi {
            function,
            address,
            timeout,
        } => {
            let ssid = wake_wifi(
                &bluez,
                address.as_deref(),
                (*function).into(),
                Duration::from_secs(*timeout),
            )
            .await?;
            println!("Camera Wi-Fi is ready: join the open network {ssid:?}.");
            println!("  nmcli device wifi connect {ssid:?}");
            println!("Or let `fxctl wifi probe --join` do it and record how the camera answers.");
            Ok(())
        }
    }
}

impl From<WifiFunctionArg> for fx_proto::ble_payload::WifiFunction {
    fn from(a: WifiFunctionArg) -> Self {
        match a {
            WifiFunctionArg::Live => Self::LiveView,
            WifiFunctionArg::Import => Self::ImportSelectedOnApp,
        }
    }
}

/// Over BLE: register, answer any time request, ask for `function`, wait for "ready".
/// Returns the camera's (open) Wi-Fi SSID.
pub(crate) async fn wake_wifi(
    bluez: &fx_ble_bluez::Bluez,
    address: Option<&str>,
    function: fx_proto::ble_payload::WifiFunction,
    timeout: Duration,
) -> Result<String> {
    let cam = connect_paired(bluez, address).await?;
    let result = async {
        let ssid = cam.wifi_ssid().await?;
        let mut events = cam.subscribe_events().await?;
        // Answer any time request first, as the app does, without forcing a write.
        let served = cam
            .serve_requests(&mut events, &local_now, None, Duration::from_secs(2), false)
            .await?;
        if served.time_requests > 0 {
            eprintln!("Camera asked for the time; clock synced.");
        }
        eprintln!("Asking the camera to start Wi-Fi ({function:?})…");
        cam.start_wifi(&mut events, function, timeout).await?;
        anyhow::Ok(ssid)
    }
    .await;
    cam.into_inner().disconnect().await.ok();
    result
}

async fn ble_pair(bluez: &fx_ble_bluez::Bluez, name: Option<&str>, seconds: u64) -> Result<()> {
    use fx_proto::ble_payload::PairingToken;

    eprintln!("Looking for a camera in PAIRING REGISTRATION for {seconds} s…");
    let found = bluez.scan(Duration::from_secs(seconds)).await?;
    let mut candidates: Vec<_> = found
        .iter()
        .filter_map(|d| Some((d, PairingToken::from_advert(d.fujifilm_payload()?)?)))
        .collect();
    candidates.sort_by_key(|(d, _)| std::cmp::Reverse(d.rssi));
    let Some((dev, token)) = candidates.first().copied() else {
        bail!(
            "no camera in pairing registration found. On the camera open Bluetooth SETTINGS → \
             PAIRING REGISTRATION, keep it on that screen, and run this again"
        );
    };
    if candidates.len() > 1 {
        eprintln!(
            "{} cameras are in pairing registration; using the strongest signal.",
            candidates.len()
        );
    }
    let client_name = name.map(str::to_owned).unwrap_or_else(default_client_name);
    eprintln!(
        "Pairing with {} ({}) as {client_name:?}…",
        dev.name.as_deref().unwrap_or("camera"),
        dev.address
    );

    let link = bluez.connect(&dev.address).await?;
    let cam = fx_session::CameraBle::new(link);
    let result = async {
        cam.register(token, &client_name).await?;
        let model = cam.model().await?;
        let firmware = cam.firmware().await?;
        let ssid = cam.wifi_ssid().await?;
        // Like the app: subscribe, then answer the camera's own time request. Writing the
        // time unprompted makes the pairing screen report a date/time failure.
        let mut events = cam.subscribe_events().await?;
        let served = cam
            .serve_requests(&mut events, &local_now, None, SERVE_WINDOW, true)
            .await?;
        anyhow::Ok((model, firmware, ssid, served))
    }
    .await;
    cam.into_inner().disconnect().await.ok();
    let (model, firmware, ssid, served) = result?;

    let mut store = fx_store::Store::load()?;
    let paired_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    store.upsert(fx_store::Pairing::new(
        &dev.address,
        token,
        &client_name,
        &model,
        &firmware,
        &ssid,
        paired_at,
    ));
    store.save()?;
    if fx_model::by_ble_gap_name(&model).is_none() {
        eprintln!(
            "Note: {model:?} is not a model this tool knows; only the X-T200 has been tested."
        );
    }
    println!(
        "Paired with {model} (firmware {firmware}) at {}.",
        dev.address
    );
    report_served(&served, false);
    println!(
        "Camera Wi-Fi network: {ssid} (open). Saved to {}.",
        fx_store::Store::default_path()?.display()
    );
    Ok(())
}

/// Connect to a saved camera and present its token.
async fn connect_paired(
    bluez: &fx_ble_bluez::Bluez,
    address: Option<&str>,
) -> Result<fx_session::CameraBle<fx_ble_bluez::BluezLink>> {
    let store = fx_store::Store::load()?;
    let pairing = match store.find(address) {
        Some(p) => p.clone(),
        None if store.pairings.is_empty() => bail!("no saved pairing; run `fxctl ble pair` first"),
        None if address.is_none() => {
            bail!("several saved pairings; pick one with --address (see `fxctl ble paired`)")
        }
        None => bail!("no saved pairing for {}", address.unwrap_or_default()),
    };
    let token = pairing
        .token()
        .context("saved pairing has an invalid token; pair again")?;
    eprintln!("Connecting to {} ({})…", pairing.model, pairing.address);
    let cam = fx_session::CameraBle::new(bluez.connect(&pairing.address).await?);
    if let Err(e) = cam.register(token, &pairing.client_name).await {
        cam.into_inner().disconnect().await.ok();
        return Err(anyhow::Error::new(e).context(
            "the camera rejected the saved pairing; it may have been paired with another device since. \
             Pair again with `fxctl ble pair`",
        ));
    }
    Ok(cam)
}

/// How long to stay connected answering the camera's time/location requests. The
/// camera asks right after the subscriptions; the app stayed connected longer still.
const SERVE_WINDOW: Duration = Duration::from_secs(5);

fn report_served(served: &fx_session::Served, have_location: bool) {
    if served.time_requests > 0 {
        let n = served.time_requests;
        println!(
            "Camera asked for the time {n} time{}; clock synced.",
            if n == 1 { "" } else { "s" }
        );
    } else {
        println!("Camera did not ask for the time; set it anyway.");
    }
    match (served.geotag_requests, served.geotags_sent) {
        (0, _) if have_location => println!("Camera did not ask for a location; none sent."),
        (0, _) => {}
        (_, 0) => println!("Camera asked for a location; none given (use --lat/--lon)."),
        (_, n) => println!("Location sent ({n}x)."),
    }
}

fn default_client_name() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host = host.trim();
    if host.is_empty() {
        "fxctl".into()
    } else {
        format!("{host}-fxctl")
    }
}

/// This computer's local wall-clock time, for the camera clock.
fn local_now() -> fx_proto::ble_payload::BleDateTime {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    fx_proto::ble_payload::BleDateTime {
        year: (tm.tm_year + 1900) as u16,
        month: (tm.tm_mon + 1) as u8,
        day: tm.tm_mday as u8,
        hour: tm.tm_hour as u8,
        minute: tm.tm_min as u8,
        second: tm.tm_sec.min(59) as u8,
    }
}

fn utc_now() -> fx_proto::ble_payload::BleDateTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    fx_proto::ble_payload::BleDateTime::from_unix_utc(secs)
}

/// Save `value` as pretty JSON, creating the parent folders (e.g. `captures/ble/adv/`).
fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, serde_json::to_string_pretty(value)?)
        .with_context(|| format!("writing {}", path.display()))
}
