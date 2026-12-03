// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Backend per document camera UVC tramite `nokhwa`: AVFoundation su macOS,
//! Media Foundation su Windows, V4L2 su Linux.
//!
//! La fotocamera viene aperta solo per la durata di uno scatto. Così la
//! lampada resta spenta quando non serve e si evita il vincolo `Send`, che
//! `nokhwa::Camera` non soddisfa.

use std::time::{Duration, Instant};

use image::{DynamicImage, RgbImage};
use nokhwa::Camera;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{ApiBackend, CameraIndex, CameraInfo, RequestedFormat, RequestedFormatType};
use scan_core::*;

const BACKEND: &str = "camera";

fn err(e: impl std::fmt::Display) -> ScanError {
    ScanError::Backend { backend: BACKEND, message: e.to_string() }
}

/// Parametri dell'attesa di stabilizzazione dopo l'apertura dello stream.
#[derive(Debug, Clone)]
pub struct WarmupPolicy {
    /// Fotogrammi scartati in ogni caso (la Doccamera emette fotogrammi neri all'avvio).
    pub min_frames: usize,
    /// Variazione massima di luminanza media (0–255) tra fotogrammi consecutivi
    /// perché l'esposizione sia considerata stabile.
    pub max_delta: f32,
    /// Quanti fotogrammi consecutivi devono risultare stabili.
    pub stable_frames: usize,
    /// Oltre questo tempo si scatta comunque con l'ultimo fotogramma.
    pub timeout: Duration,
}

impl Default for WarmupPolicy {
    fn default() -> Self {
        Self { min_frames: 3, max_delta: 1.5, stable_frames: 3, timeout: Duration::from_secs(6) }
    }
}

pub struct CameraBackend {
    warmup: WarmupPolicy,
}

impl CameraBackend {
    pub fn new() -> Self {
        Self::with_warmup(WarmupPolicy::default())
    }

    pub fn with_warmup(warmup: WarmupPolicy) -> Self {
        // Su macOS chiede il permesso d'uso della fotocamera (una volta sola).
        nokhwa::nokhwa_initialize(|_| {});
        Self { warmup }
    }
}

impl Default for CameraBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// Euristica: il nome suggerisce una document camera?
pub fn looks_like_document_camera(name: &str) -> bool {
    let n = name.to_lowercase();
    ["doc", "visualizer", "visualiser", "scanner", "czur", "ipevo"].iter().any(|k| n.contains(k))
}

fn to_device_info(c: &CameraInfo) -> DeviceInfo {
    DeviceInfo {
        // `misc` contiene l'identificativo univoco del sistema (uid AVFoundation, path V4L2…).
        id: c.misc(),
        name: c.human_name(),
        vendor: None,
        model: Some(c.description().to_string()).filter(|d| !d.is_empty()),
        backend: BackendKind::Camera,
    }
}

impl ScannerBackend for CameraBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Camera
    }

    /// Tutte le fotocamere, con quelle che sembrano document camera per prime.
    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut cams: Vec<DeviceInfo> =
            nokhwa::query(ApiBackend::Auto).map_err(err)?.iter().map(to_device_info).collect();
        cams.sort_by_key(|d| !looks_like_document_camera(&d.name));
        Ok(cams)
    }

    fn open(&self, id: &str) -> Result<Box<dyn ScannerDevice>> {
        let cams = nokhwa::query(ApiBackend::Auto).map_err(err)?;
        let cam = cams.iter().find(|c| c.misc() == id).ok_or_else(|| ScanError::NotFound(id.into()))?;
        Ok(Box::new(CameraDevice {
            info: to_device_info(cam),
            index: cam.index().clone(),
            warmup: self.warmup.clone(),
        }))
    }
}

pub struct CameraDevice {
    info: DeviceInfo,
    index: CameraIndex,
    warmup: WarmupPolicy,
}

impl CameraDevice {
    fn open_camera(&self) -> Result<Camera> {
        open_with_fallbacks(&self.index, None).map_err(|e| {
            let msg = e.to_string();
            if msg.to_lowercase().contains("permission") || msg.to_lowercase().contains("authori") {
                ScanError::Backend {
                    backend: BACKEND,
                    message: format!("accesso alla fotocamera negato dal sistema: {msg}"),
                }
            } else {
                err(msg)
            }
        })
    }
}

/// Apre la fotocamera provando, nell'ordine:
/// 1. la risoluzione preferita (se indicata);
/// 2. la risoluzione più alta;
/// 3. su macOS, il formato già attivo: alcune fotocamere (iPhone via
///    Continuity) sono bloccate da un processo di sistema e non accettano
///    cambi di formato, ma funzionano così come sono.
fn open_with_fallbacks(
    index: &CameraIndex,
    preferred: Option<nokhwa::utils::Resolution>,
) -> std::result::Result<Camera, nokhwa::NokhwaError> {
    let mut attempts = Vec::new();
    if let Some(r) = preferred {
        attempts.push(RequestedFormatType::HighestResolution(r));
    }
    attempts.push(RequestedFormatType::AbsoluteHighestResolution);
    #[cfg(target_os = "macos")]
    if let Ok(active) = nokhwa_bindings_macos::AVCaptureDevice::new(index).and_then(|d| d.active_format()) {
        attempts.push(RequestedFormatType::Exact(active));
    }
    let mut last_err = None;
    for t in attempts {
        match Camera::new(index.clone(), RequestedFormat::new::<RgbFormat>(t)) {
            Ok(c) => return Ok(c),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.expect("almeno un tentativo"))
}

/// Fotogramma dell'anteprima live.
pub struct PreviewFrame {
    pub image: RgbImage,
    pub luma: f32,
}

/// Anteprima live a bassa risoluzione (circa 1080p, frame rate alto), separata
/// dallo scatto a piena risoluzione. Blocca il thread chiamante finché
/// `cancel` non viene attivato, o finché `on_frame` restituisce `false`.
pub fn run_preview(
    device_id: &str,
    target: (u32, u32),
    cancel: &CancelToken,
    on_frame: &mut dyn FnMut(PreviewFrame) -> bool,
) -> Result<()> {
    use nokhwa::utils::Resolution;
    let cams = nokhwa::query(ApiBackend::Auto).map_err(err)?;
    let info = cams.iter().find(|c| c.misc() == device_id).ok_or_else(|| ScanError::NotFound(device_id.into()))?;
    let mut cam = open_with_fallbacks(info.index(), Some(Resolution::new(target.0, target.1))).map_err(err)?;
    cam.open_stream().map_err(err)?;
    let result = (|| {
        while !cancel.is_cancelled() {
            let image = cam.frame().map_err(err)?.decode_image::<RgbFormat>().map_err(err)?;
            let luma = mean_luma(&image);
            if !on_frame(PreviewFrame { image, luma }) {
                break;
            }
        }
        Ok(())
    })();
    let _ = cam.stop_stream();
    result
}

/// Luminanza media su un campione di pixel: economica anche a 14 MP.
pub fn mean_luma(img: &RgbImage) -> f32 {
    let raw = img.as_raw();
    let step = 3 * 101; // un pixel ogni 101, sempre allineato all'inizio del pixel
    let (mut sum, mut n) = (0u64, 0u64);
    let mut i = 0;
    while i + 2 < raw.len() {
        sum += (raw[i] as u64 * 77 + raw[i + 1] as u64 * 150 + raw[i + 2] as u64 * 29) >> 8;
        n += 1;
        i += step;
    }
    if n == 0 { 0.0 } else { sum as f32 / n as f32 }
}

/// Stima dei dpi supponendo che il lato lungo di un A4 (297 mm) riempia il lato lungo del fotogramma.
pub fn estimated_dpi(width: u32, height: u32) -> u32 {
    (width.max(height) as f32 / (297.0 / 25.4)).round() as u32
}

impl ScannerDevice for CameraDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn capabilities(&self) -> Result<Capabilities> {
        let cam = self.open_camera()?;
        let res = cam.resolution();
        let (w, h) = (res.width(), res.height());
        Ok(Capabilities {
            sources: vec![Source::Camera],
            resolutions_dpi: vec![estimated_dpi(w, h)],
            color_modes: vec![ColorMode::Color, ColorMode::Gray],
            max_area: AreaMm { x: 0.0, y: 0.0, width: 297.0, height: 297.0 * h as f32 / w as f32 },
            frame_sizes: vec![(w, h)],
        })
    }

    fn scan(
        &mut self,
        settings: &ScanSettings,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(ScanEvent),
    ) -> Result<()> {
        if settings.source != Source::Camera {
            return Err(ScanError::Unsupported(format!("{:?} su una fotocamera", settings.source)));
        }
        let mut cam = self.open_camera()?;
        cam.open_stream().map_err(err)?;
        on_event(ScanEvent::Started);

        let result = (|| {
            let w = &self.warmup;
            let start = Instant::now();
            let (mut prev, mut stable, mut frames) = (None::<f32>, 0usize, 0usize);
            let frame = loop {
                if cancel.is_cancelled() {
                    return Err(ScanError::Cancelled);
                }
                let img = cam.frame().map_err(err)?.decode_image::<RgbFormat>().map_err(err)?;
                frames += 1;
                let luma = mean_luma(&img);
                if let Some(p) = prev {
                    stable = if (luma - p).abs() <= w.max_delta { stable + 1 } else { 0 };
                }
                prev = Some(luma);
                let fraction = (stable as f32 / w.stable_frames as f32).min(1.0);
                on_event(ScanEvent::Progress { page: 0, fraction });
                let ready = frames > w.min_frames && stable >= w.stable_frames;
                if ready || start.elapsed() >= w.timeout {
                    break img;
                }
            };
            let dpi = estimated_dpi(frame.width(), frame.height());
            let image = match settings.color_mode {
                ColorMode::Color => DynamicImage::ImageRgb8(frame),
                ColorMode::Gray | ColorMode::BlackWhite => DynamicImage::ImageLuma8(DynamicImage::ImageRgb8(frame).to_luma8()),
            };
            on_event(ScanEvent::PageDone(Page { image, dpi, index: 0 }));
            on_event(ScanEvent::Finished { pages: 1 });
            Ok(())
        })();

        let _ = cam.stop_stream();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_estimate_for_doccamera() {
        assert_eq!(estimated_dpi(4320, 3240), 369);
    }

    #[test]
    fn mean_luma_of_flat_images() {
        assert_eq!(mean_luma(&RgbImage::from_pixel(64, 64, image::Rgb([0, 0, 0]))), 0.0);
        let white = mean_luma(&RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])));
        assert!((white - 255.0).abs() < 1.0);
    }

    #[test]
    fn recognises_doccamera_name() {
        assert!(looks_like_document_camera("Doccamera"));
        assert!(!looks_like_document_camera("Fotocamera di MacBook Pro"));
    }
}
