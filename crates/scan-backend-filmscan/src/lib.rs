// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Driver in spazio utente per scanner di pellicola/diapositive basati su
//! OmniVision OV534 + OV5621 (USB `05a9:1550`: Irradio Filmscan, VEHO
//! Filmscanner e modelli rimarchiati). Vedi `docs/DEVICE-FILMSCAN.md`.
//!
//! Funziona senza driver di sistema: libusb parla direttamente con il
//! dispositivo (su Windows serve WinUSB associato al dispositivo).

pub mod debayer;
pub mod frame;
pub mod iso;
pub mod ov534;

use std::time::{Duration, Instant};

use image::{DynamicImage, RgbImage};
use rusb::{GlobalContext, UsbContext};
use scan_core::*;

use crate::iso::IsoStream;
use crate::ov534::{ALT_STREAMING, EP_VIDEO, FRAME_BYTES, INTERFACE, Ov534, PID, VID};

pub use crate::frame::Stats;
pub use crate::ov534::{HEIGHT, WIDTH};

const BACKEND: &str = "filmscan";

fn err(e: impl std::fmt::Display) -> ScanError {
    ScanError::Backend { backend: BACKEND, message: e.to_string() }
}

/// Spiegazione per l'utente quando il sistema non concede l'accesso allo
/// scanner: di solito manca il componente installato dall'installatore.
fn access_hint() -> &'static str {
    if cfg!(target_os = "linux") {
        "permesso negato: manca la regola udev. Reinstalla il pacchetto dell'app \
         oppure copia drivers/linux/60-scanrevive.rules in /etc/udev/rules.d/ e ricollega lo scanner"
    } else if cfg!(target_os = "windows") {
        "driver WinUSB non installato per lo scanner. Reinstalla l'app \
         (il programma di installazione lo associa) e ricollega lo scanner"
    } else {
        "accesso allo scanner negato dal sistema"
    }
}

fn usb_err(e: rusb::Error) -> ScanError {
    match e {
        rusb::Error::Access => ScanError::Backend { backend: "filmscan", message: access_hint().into() },
        // Windows senza WinUSB: libusb non sa aprire il dispositivo.
        rusb::Error::NotSupported | rusb::Error::NotFound if cfg!(target_os = "windows") => {
            ScanError::Backend { backend: "filmscan", message: access_hint().into() }
        }
        rusb::Error::Busy => ScanError::Busy,
        rusb::Error::NoDevice => ScanError::NotFound("scanner scollegato".into()),
        other => err(other),
    }
}

/// Byte per microframe dell'endpoint video nell'alternate setting di
/// streaming: `wMaxPacketSize` × (transazioni aggiuntive + 1).
fn iso_packet_size(dev: &rusb::Device<GlobalContext>) -> rusb::Result<usize> {
    let cfg = dev.active_config_descriptor()?;
    for iface in cfg.interfaces() {
        for alt in iface.descriptors() {
            if alt.interface_number() == INTERFACE && alt.setting_number() == ALT_STREAMING {
                for ep in alt.endpoint_descriptors() {
                    if ep.address() == EP_VIDEO {
                        let raw = ep.max_packet_size() as usize;
                        return Ok((raw & 0x7ff) * (((raw >> 11) & 0x3) + 1));
                    }
                }
            }
        }
    }
    Err(rusb::Error::NotFound)
}

/// Sessione aperta: dispositivo inizializzato e stream attivo.
pub struct FilmSession {
    ov: Ov534,
    stream: Option<IsoStream>,
    pub sensor_id: u16,
    pub packet_size: usize,
}

impl FilmSession {
    pub fn open() -> Result<Self> {
        let handle = rusb::open_device_with_vid_pid(VID, PID).ok_or_else(|| ScanError::NotFound("05a9:1550".into()))?;
        let packet_size = iso_packet_size(&handle.device()).map_err(usb_err)?;
        let _ = handle.set_auto_detach_kernel_driver(true); // Linux: stacca gspca_ov534_9
        handle.claim_interface(INTERFACE).map_err(usb_err)?;
        handle.set_alternate_setting(INTERFACE, 0).map_err(usb_err)?;

        let ov = Ov534::new(handle);
        let sensor_id = ov.init().map_err(err)?;
        ov.handle.set_alternate_setting(INTERFACE, ALT_STREAMING).map_err(usb_err)?;
        let stream = IsoStream::start(&ov.handle, EP_VIDEO, packet_size, FRAME_BYTES).map_err(usb_err)?;
        Ok(Self { ov, stream: Some(stream), sensor_id, packet_size })
    }

    /// Prossimo fotogramma Bayer grezzo (2592×1680, BGGR).
    pub fn next_raw(&self, timeout: Duration) -> Result<Vec<u8>> {
        self.stream.as_ref().expect("stream attivo").next_frame(timeout).map_err(usb_err)
    }

    pub fn stats(&self) -> Stats {
        self.stream.as_ref().map(|s| s.stats()).unwrap_or_default()
    }

    pub fn set_brightness(&self, value: i8) -> Result<()> {
        self.ov.set_brightness(value).map_err(err)
    }
}

impl Drop for FilmSession {
    fn drop(&mut self) {
        drop(self.stream.take()); // prima si fermano i trasferimenti
        let _ = self.ov.stop();
        let _ = self.ov.handle.set_alternate_setting(INTERFACE, 0);
        let _ = self.ov.handle.release_interface(INTERFACE);
    }
}

/// Luminanza media (campionata) di un mosaico Bayer.
pub fn raw_mean(raw: &[u8]) -> f32 {
    let step = 97;
    let n = raw.len() / step;
    if n == 0 {
        return 0.0;
    }
    (0..n).map(|i| raw[i * step] as u64).sum::<u64>() as f32 / n as f32
}

/// Fotogramma di anteprima: immagine a mezza risoluzione (1296×840) più il
/// mosaico grezzo a piena risoluzione, per lo scatto istantaneo senza
/// riaprire il dispositivo.
pub struct PreviewFrame {
    pub image: RgbImage,
    pub luma: f32,
    pub raw: Vec<u8>,
}

/// Converte un mosaico grezzo a piena risoluzione in una pagina.
pub fn raw_to_page(raw: &[u8], color_mode: ColorMode) -> Page {
    let rgb = DynamicImage::ImageRgb8(debayer::bggr_bilinear(raw, WIDTH, HEIGHT));
    let image = match color_mode {
        ColorMode::Color => rgb,
        _ => DynamicImage::ImageLuma8(rgb.to_luma8()),
    };
    Page { image, dpi: estimated_dpi(), index: 0 }
}

/// Anteprima continua: blocca il thread finché `cancel` non scatta o
/// `on_frame` restituisce `false`.
pub fn run_preview(cancel: &CancelToken, on_frame: &mut dyn FnMut(PreviewFrame) -> bool) -> Result<()> {
    let s = FilmSession::open()?;
    while !cancel.is_cancelled() {
        let raw = s.next_raw(Duration::from_secs(5))?;
        let luma = raw_mean(&raw);
        let image = debayer::bggr_half(&raw, WIDTH, HEIGHT);
        if !on_frame(PreviewFrame { image, luma, raw }) {
            break;
        }
    }
    Ok(())
}

/// Area utile di un fotogramma 35 mm (36 mm sul lato lungo).
pub fn estimated_dpi() -> u32 {
    (WIDTH as f32 / (36.0 / 25.4)).round() as u32
}

pub struct FilmscanBackend;

fn device_info(dev: &rusb::Device<GlobalContext>) -> DeviceInfo {
    DeviceInfo {
        id: format!("usb:{:04x}:{:04x}:{}-{}", VID, PID, dev.bus_number(), dev.address()),
        name: "Scanner diapositive (OV5621)".into(),
        vendor: Some("OmniVision".into()),
        model: Some("Irradio Filmscan / VEHO Filmscanner".into()),
        backend: BackendKind::NativeUsb,
    }
}

impl ScannerBackend for FilmscanBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::NativeUsb
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let devs = GlobalContext::default().devices().map_err(usb_err)?;
        Ok(devs
            .iter()
            .filter(|d| d.device_descriptor().map(|dd| dd.vendor_id() == VID && dd.product_id() == PID).unwrap_or(false))
            .map(|d| device_info(&d))
            .collect())
    }

    fn open(&self, id: &str) -> Result<Box<dyn ScannerDevice>> {
        let info = self
            .list_devices()?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| ScanError::NotFound(id.into()))?;
        Ok(Box::new(FilmscanDevice { info }))
    }
}

pub struct FilmscanDevice {
    info: DeviceInfo,
}

impl ScannerDevice for FilmscanDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            sources: vec![Source::Film],
            resolutions_dpi: vec![estimated_dpi()],
            color_modes: vec![ColorMode::Color, ColorMode::Gray],
            max_area: AreaMm { x: 0.0, y: 0.0, width: 36.0, height: 36.0 * HEIGHT as f32 / WIDTH as f32 },
            frame_sizes: vec![(WIDTH, HEIGHT)],
        })
    }

    fn scan(&mut self, settings: &ScanSettings, cancel: &CancelToken, on_event: &mut dyn FnMut(ScanEvent)) -> Result<()> {
        let s = FilmSession::open()?;
        on_event(ScanEvent::Started);

        // Attende che l'esposizione automatica del sensore si stabilizzi.
        let start = Instant::now();
        let (mut prev, mut stable, mut n) = (None::<f32>, 0, 0);
        let raw = loop {
            if cancel.is_cancelled() {
                return Err(ScanError::Cancelled);
            }
            let raw = s.next_raw(Duration::from_secs(5))?;
            n += 1;
            let m = raw_mean(&raw);
            // L'esposizione automatica dell'OV5621 converge lentamente: basta
            // una variazione sotto il 3% per due fotogrammi consecutivi.
            if let Some(p) = prev {
                stable = if (m - p).abs() <= 0.03 * p.max(1.0) { stable + 1 } else { 0 };
            }
            prev = Some(m);
            on_event(ScanEvent::Progress { page: 0, fraction: (stable as f32 / 2.0).min(1.0) });
            if (n > 2 && stable >= 2) || start.elapsed() > Duration::from_secs(6) {
                break raw;
            }
        };
        drop(s); // libera subito il dispositivo: la conversione colore richiede tempo

        on_event(ScanEvent::PageDone(raw_to_page(&raw, settings.color_mode)));
        on_event(ScanEvent::Finished { pages: 1 });
        Ok(())
    }
}
