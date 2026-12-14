//! `fxctl`: drive the companion core from the shell. Read-only by default; anything
//! that changes the SD card needs `--scratch-card` (plan §10.1).

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod remote_test;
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
    /// Measure the link and download speed for one file (read-only; data is discarded).
    Bench {
        /// Object handle (default: the first JPEG; over Wi-Fi handle 1, the newest).
        handle: Option<u32>,
        /// GetPartialObject chunk sizes to try, in KiB.
        #[arg(long, value_delimiter = ',', default_values_t = [64u32, 256, 1024, 4096])]
        chunks_kib: Vec<u32>,
    },
    /// Experiment: fetch a photo with the camera's resize (0xD226 = 1) and compare with
    /// the original. Writes only the allowlisted 0xD226 values 1 and 2.
    ResizeTest {
        #[arg(default_value_t = 1)]
        handle: u32,
        #[arg(long, default_value = "captures/wifi/resize")]
        out: PathBuf,
    },
    /// Experiment: list the card with MTP GetObjectPropList (0x9805), one request for
    /// every object, and compare with GetObjectInfo per object (read-only).
    ProplistTest,
    /// Show ObjectInfo for object handles (read-only).
    Objinfo { handles: Vec<u32> },
    /// Print a JPEG's EXIF: ISO, exposure bias and Fujifilm maker-note tags (no camera).
    Exif { files: Vec<PathBuf> },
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
        Command::Bench { handle, chunks_kib } => {
            let mut s = connect(&cli, policy).await?;
            bench(&mut s, &cli, *handle, chunks_kib).await
        }
        Command::ResizeTest { handle, out } => {
            use codes::properties::FUJI_COMPRESS_SMALL as D226;
            let mut s = connect(&cli, policy).await?;
            s.prepare_files().await?;
            std::fs::create_dir_all(out)?;
            println!("0xD226 before: {}", read_prop_hex(&mut s, D226).await);
            fetch_to_file(&mut s, *handle, out, "original").await?;
            match s.set_prop_u16(D226, 1).await {
                Ok(()) => {
                    println!(
                        "0xD226 = 1 accepted; now reads {}",
                        read_prop_hex(&mut s, D226).await
                    );
                    let r = fetch_to_file(&mut s, *handle, out, "resized").await;
                    let back = s.set_prop_u16(D226, 2).await;
                    println!("0xD226 = 2 (restore): {back:?}");
                    r?;
                }
                Err(e) => println!("0xD226 = 1 refused: {e}"),
            }
            s.close().await.ok();
            Ok(())
        }
        Command::ProplistTest => {
            let mut s = connect(&cli, policy).await?;
            s.prepare_files().await?;
            proplist_test(&mut s).await;
            s.close().await.ok();
            Ok(())
        }
        Command::Exif { files } => {
            for f in files {
                let data = std::fs::read(f)?;
                match fx_proto::exif::from_jpeg(&data) {
                    None => println!("{}: no EXIF", f.display()),
                    Some(e) => {
                        println!("{}:", f.display());
                        for (t, v) in &e.tags {
                            println!("  {t:04X}  {v}");
                        }
                        for (t, v) in &e.fuji {
                            println!("  fuji {t:04X}  {v}");
                        }
                    }
                }
            }
            Ok(())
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
    wifi: Option<fx_linux::camera::WifiGuard>,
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
        let (session, guard) = fx_linux::camera::connect_wifi(
            cli.wifi_interface.as_deref(),
            policy,
            fx_proto::ble_payload::WifiFunction::ImportSelectedOnApp,
            &mut |m| eprintln!("{m}"),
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
        println!("{}", prop_line(code, s.prop_desc(code).await));
    }
    s.close().await?;
    Ok(())
}

/// One property as `0xCODE name rw type = value  enum [...]`, or its error.
pub(crate) fn prop_line(
    code: u16,
    desc: Result<fx_proto::dataset::DevicePropDesc, fx_session::SessionError>,
) -> String {
    let name = codes::label(codes::properties::name(code), code);
    let d = match desc {
        Ok(d) => d,
        Err(e) => return format!("0x{code:04X} {name:<28} error: {e}"),
    };
    let form = match &d.form {
        PropForm::None => String::new(),
        PropForm::Range { min, max, step } => format!("  range {min}..{max} step {step}"),
        PropForm::Enum(v) => format!(
            "  enum [{}]",
            v.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    format!(
        "0x{code:04X} {name:<28} {} type 0x{:04X} = {}{form}",
        if d.writable { "rw" } else { "ro" },
        d.datatype,
        d.current
    )
}

async fn bench(
    s: &mut Connection,
    cli: &Cli,
    handle: Option<u32>,
    chunks_kib: &[u32],
) -> Result<()> {
    // Link details.
    if let Some(guard) = &s.wifi {
        match fx_linux::nm::wifi_link(guard.interface()) {
            Some(l) => println!("Link: Wi-Fi {l}"),
            None => println!("Link: Wi-Fi (no link details)"),
        }
    } else if !cli.sim {
        for c in usb::list_cameras(Some(fx_model::FUJIFILM_VID))?
            .iter()
            .filter(|c| c.mode == UsbMode::Ptp)
        {
            println!("Link: USB {:?} ({})", c.info.speed(), c.label());
        }
    }
    let entries = s.files().await?;
    let entry = match handle {
        Some(h) => entries
            .iter()
            .find(|e| e.handle == h)
            .cloned()
            .context("no such handle")?,
        None => entries
            .iter()
            .find(|e| e.info.object_format == codes::object_formats::EXIF_JPEG)
            .or(entries.first())
            .cloned()
            .context("the card is empty")?,
    };
    let size = entry.info.compressed_size;
    println!(
        "File: {} (handle {}), {:.2} MB",
        entry.path,
        entry.handle,
        size as f64 / 1e6
    );

    let report = |what: &str, secs: f64, bytes: u64, requests: u32| {
        println!(
            "  {what:<26} {:>6.2} s  {:>6.2} MB/s  ({requests} request{}, {:.0} ms each)",
            secs,
            bytes as f64 / 1e6 / secs,
            if requests == 1 { "" } else { "s" },
            secs * 1000.0 / requests.max(1) as f64
        )
    };
    let t = Instant::now();
    let mut n = 0u64;
    s.download(entry.handle, &mut |c, _| n += c.len() as u64)
        .await?;
    report("GetObject", t.elapsed().as_secs_f64(), n, 1);
    if n != size as u64 {
        println!("  (received {n} bytes, ObjectInfo says {size})");
    }
    for &kib in chunks_kib {
        let chunk = kib.saturating_mul(1024).max(1);
        let t = Instant::now();
        let (mut off, mut reqs) = (0u32, 0u32);
        while off < size {
            let got = s
                .download_partial(entry.handle, off, chunk, &mut |_, _| {})
                .await?;
            reqs += 1;
            if got == 0 {
                break;
            }
            off += got;
        }
        report(
            &format!("GetPartialObject {kib} KiB"),
            t.elapsed().as_secs_f64(),
            off as u64,
            reqs,
        );
    }
    s.close().await.ok();
    Ok(())
}

async fn read_prop_hex(s: &mut PtpSession<AnyTransport>, code: u16) -> String {
    match s
        .get_data(codes::operations::GET_DEVICE_PROP_VALUE, &[code as u32])
        .await
    {
        Ok(v) => fx_proto::ble::hex(&v),
        Err(e) => e.to_string(),
    }
}

async fn fetch_to_file(
    s: &mut PtpSession<AnyTransport>,
    handle: u32,
    out: &Path,
    label: &str,
) -> Result<()> {
    let info = s.object_info(handle).await?;
    let t = Instant::now();
    let mut data = Vec::new();
    s.download(handle, &mut |c, _| data.extend_from_slice(c))
        .await?;
    let secs = t.elapsed().as_secs_f64();
    let path = out.join(format!("{label}-{}", info.filename));
    std::fs::write(&path, &data)?;
    println!(
        "{label:<9} ObjectInfo {} B {}x{}; received {} B in {secs:.2} s -> {}",
        info.compressed_size,
        info.image_pix_width,
        info.image_pix_height,
        data.len(),
        path.display()
    );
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
    // First Ctrl-C stops after the current chunk (the Wi-Fi network still gets
    // restored); a second one exits at once.
    let cancel = Arc::new(AtomicBool::new(false));
    let watcher = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                eprintln!("\r\x1b[2KCancelling after this chunk (Ctrl-C again to quit now)…");
                cancel.store(true, Ordering::Relaxed);
                if tokio::signal::ctrl_c().await.is_ok() {
                    std::process::exit(130);
                }
            }
        }
    });
    let report = fx_session::import(s, entries, opts, Some(&cancel), &mut |p| match p {
        ImportProgress::Started {
            index, count, path, ..
        } => {
            current = format!("[{}/{count}] {path}", index + 1);
        }
        ImportProgress::Bytes { done, total, .. } => {
            let pct = (done * 100).checked_div(total).unwrap_or(100);
            eprint!("\r\x1b[2K{current}  {pct:>3}%");
            let _ = std::io::stderr().flush();
        }
        ImportProgress::Finished { path, .. } => {
            eprintln!("\r\x1b[2K{current}  → {}", path.display())
        }
        ImportProgress::Skipped { .. } => {}
        ImportProgress::Failed { path, error, .. } => eprintln!("\r\x1b[2K{path}: FAILED: {error}"),
        ImportProgress::Cancelled { path, .. } => {
            eprintln!("\r\x1b[2K{path}: cancelled, partial file removed")
        }
    })
    .await;
    watcher.abort();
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
    if report.cancelled {
        bail!("import cancelled");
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
    data.extend(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]]),
    );
    std::fs::write(&out, data)?;
    println!("(YUYV device: saved as {})", out.display());
    Ok(())
}

async fn ble(adapter: Option<&str>, cmd: &BleCommand) -> Result<()> {
    use fx_proto::ble;
    use fx_transport::ble::BleLink;

    let bluez = fx_ble_bluez::Bluez::new(adapter).await?;
    let mut say = |m: &str| eprintln!("{m}");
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
        BleCommand::Pair { name, seconds } => {
            let client_name = name
                .clone()
                .unwrap_or_else(|| fx_linux::camera::default_client_name("fxctl"));
            let p = fx_linux::camera::pair(
                &bluez,
                &client_name,
                Duration::from_secs(*seconds),
                &mut say,
            )
            .await?;
            println!(
                "Paired with {} (firmware {}) at {}.",
                p.model, p.firmware, p.address
            );
            report_served(&p.served, false);
            println!(
                "Camera Wi-Fi network: {} (open). Saved to {}.",
                p.wifi_ssid,
                fx_store::Store::default_path()?.display()
            );
            Ok(())
        }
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
                (Some(lat), Some(lon)) => Some((*lat, *lon, *alt)),
                _ => None,
            };
            let served =
                fx_linux::camera::sync(&bluez, address.as_deref(), location, &mut say).await?;
            report_served(&served, location.is_some());
            Ok(())
        }
        BleCommand::Wifi {
            function,
            address,
            timeout,
        } => {
            let ssid = fx_linux::camera::wake_wifi(
                &bluez,
                address.as_deref(),
                (*function).into(),
                Duration::from_secs(*timeout),
                &mut say,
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

/// Save `value` as pretty JSON, creating the parent folders (e.g. `captures/ble/adv/`).
fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, serde_json::to_string_pretty(value)?)
        .with_context(|| format!("writing {}", path.display()))
}

async fn proplist_test<T: PtpTransport>(s: &mut PtpSession<T>) {
    use codes::operations as op;
    let t = std::time::Instant::now();
    for h in 1..=10 {
        if let Err(e) = s.object_info(h).await {
            println!("GetObjectInfo {h}: {e}");
        }
    }
    println!(
        "GetObjectInfo x10: {:.0} ms each",
        t.elapsed().as_secs_f64() * 100.0
    );
    let all = 0xFFFF_FFFF;
    let tries: [(&str, [u32; 5]); 4] = [
        ("all objects, filename only", [all, 0, 0xDC07, 0, 0]),
        ("all objects, all props, depth 0", [all, 0, all, 0, 0]),
        ("all objects, all props, depth all", [all, 0, all, 0, all]),
        ("root, all props, depth all", [0, 0, all, 0, all]),
    ];
    for (what, params) in tries {
        let t = std::time::Instant::now();
        let r = s.get_data(op::GET_OBJECT_PROP_LIST, &params).await;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        match r {
            Ok(b) => match fx_proto::dataset::decode_object_prop_list(&b) {
                Ok(items) => {
                    let mut handles: Vec<u32> = items.iter().map(|(h, ..)| *h).collect();
                    handles.dedup();
                    println!(
                        "{what}: {} bytes, {} elements, {} objects in {ms:.0} ms",
                        b.len(),
                        items.len(),
                        handles.len()
                    );
                    for (h, p, v) in items.iter().take(16) {
                        println!("    {h:>5} {p:04X} {v}");
                    }
                }
                Err(e) => println!("{what}: {} bytes in {ms:.0} ms, undecodable: {e}", b.len()),
            },
            Err(e) => println!("{what}: {e} ({ms:.0} ms)"),
        }
    }
    match s
        .get_data(
            op::GET_OBJECT_PROPS_SUPPORTED,
            &[codes::object_formats::EXIF_JPEG as u32],
        )
        .await
    {
        Ok(b) => {
            let props = fx_proto::codec::Reader::new(&b)
                .u16_array()
                .unwrap_or_default();
            let props: Vec<String> = props.iter().map(|p| format!("{p:04X}")).collect();
            println!("GetObjectPropsSupported(JPEG): {}", props.join(" "));
        }
        Err(e) => println!("GetObjectPropsSupported(JPEG): {e}"),
    }
}
