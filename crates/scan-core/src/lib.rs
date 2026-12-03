// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Modello di dominio condiviso da backend, OCR e interfaccia.
//!
//! Ogni piattaforma (WIA/TWAIN su Windows, ImageCaptureCore su macOS, SANE su
//! Linux, eSCL ovunque) implementa [`ScannerBackend`]; il resto dell'app parla
//! solo con questi tipi.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

pub use image::DynamicImage;

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("dispositivo non trovato: {0}")]
    NotFound(String),
    #[error("dispositivo occupato")]
    Busy,
    #[error("alimentatore (ADF) vuoto")]
    FeederEmpty,
    #[error("carta inceppata")]
    PaperJam,
    #[error("impostazione non supportata: {0}")]
    Unsupported(String),
    #[error("acquisizione annullata")]
    Cancelled,
    #[error("errore del backend {backend}: {message}")]
    Backend { backend: &'static str, message: String },
}

pub type Result<T> = std::result::Result<T, ScanError>;

/// Quale sottosistema pilota il dispositivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendKind {
    Mock,
    /// Windows Image Acquisition 2.0
    Wia,
    /// TWAIN (Windows/macOS, driver del produttore)
    Twain,
    /// macOS ImageCaptureCore
    ImageCapture,
    /// Linux SANE
    Sane,
    /// eSCL / AirScan su rete o IPP-over-USB, senza driver
    Escl,
    /// Document camera / webcam (UVC): AVFoundation, Media Foundation, V4L2
    Camera,
    /// Driver USB in spazio utente scritto da noi (libusb), per dispositivi
    /// con protocollo proprietario.
    NativeUsb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Identificativo stabile all'interno del backend.
    pub id: String,
    pub name: String,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub backend: BackendKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Flatbed,
    AdfSimplex,
    AdfDuplex,
    /// Scatto singolo da document camera.
    Camera,
    /// Pellicola o diapositiva in uno scanner per film.
    Film,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMode {
    BlackWhite,
    Gray,
    Color,
}

/// Area di scansione in millimetri, origine in alto a sinistra.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AreaMm {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl AreaMm {
    pub const A4: AreaMm = AreaMm { x: 0.0, y: 0.0, width: 210.0, height: 297.0 };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    pub sources: Vec<Source>,
    pub resolutions_dpi: Vec<u32>,
    pub color_modes: Vec<ColorMode>,
    /// Area massima acquisibile dal piano/ADF.
    pub max_area: AreaMm,
    /// Solo per le fotocamere: risoluzioni del sensore in pixel (larghezza, altezza).
    /// Vuoto per gli scanner, che ragionano in dpi.
    pub frame_sizes: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSettings {
    pub source: Source,
    pub dpi: u32,
    pub color_mode: ColorMode,
    /// `None` = area massima.
    pub area: Option<AreaMm>,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self { source: Source::Flatbed, dpi: 300, color_mode: ColorMode::Color, area: None }
    }
}

/// Una pagina acquisita, così come arriva dal dispositivo.
#[derive(Debug, Clone)]
pub struct Page {
    pub image: DynamicImage,
    /// Per gli scanner è esatto; per le fotocamere è una stima, ottenuta
    /// supponendo che un A4 riempia l'inquadratura.
    pub dpi: u32,
    /// Indice progressivo nella sessione (utile con ADF/duplex).
    pub index: usize,
}

/// Token di annullamento condivisibile tra UI e thread di acquisizione.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Avanzamento di una scansione, per barre di progresso e anteprime.
#[derive(Debug, Clone)]
pub enum ScanEvent {
    Started,
    /// Frazione 0.0..=1.0 della pagina corrente, se il backend la conosce.
    Progress { page: usize, fraction: f32 },
    PageDone(Page),
    Finished { pages: usize },
}

/// Un sottosistema capace di trovare scanner.
pub trait ScannerBackend: Send + Sync {
    fn kind(&self) -> BackendKind;
    fn list_devices(&self) -> Result<Vec<DeviceInfo>>;
    fn open(&self, id: &str) -> Result<Box<dyn ScannerDevice>>;
}

/// Uno scanner aperto.
pub trait ScannerDevice: Send {
    fn info(&self) -> &DeviceInfo;
    fn capabilities(&self) -> Result<Capabilities>;
    /// Esegue l'acquisizione in modo bloccante (va chiamata da un thread di
    /// lavoro). Con l'ADF produce più pagine; ognuna arriva come
    /// [`ScanEvent::PageDone`] appena pronta.
    fn scan(
        &mut self,
        settings: &ScanSettings,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(ScanEvent),
    ) -> Result<()>;
}

/// Converte millimetri in pixel alla risoluzione indicata.
pub fn mm_to_px(mm: f32, dpi: u32) -> u32 {
    (mm / 25.4 * dpi as f32).round() as u32
}
