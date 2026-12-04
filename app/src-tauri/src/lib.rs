// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Strato Tauri: comandi invocati dall'interfaccia. Tutta la logica vera sta
//! nei crate `scan-*`; qui si gestiscono solo stato, thread e serializzazione.

mod escl;

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, imageops::FilterType};
use scan_backend_camera::{CameraBackend, run_preview};
use scan_backend_filmscan::FilmscanBackend;
use scan_image::Processing;
use scan_image::export::ImageFormat;
use scan_backend_mock::MockBackend;
use scan_core::*;
use scan_ocr::{OcrEngine, OcrOptions, TesseractCli};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{State, async_runtime::spawn_blocking};

type CmdResult<T> = std::result::Result<T, String>;

fn to_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct StoredPage {
    id: u32,
    image: DynamicImage,
    dpi: u32,
    text: Option<String>,
    /// Versioni precedenti per "Annulla" (ritaglio, rotazione), dalla più vecchia.
    history: Vec<DynamicImage>,
}

/// Quante modifiche si possono annullare per pagina. Una foto a piena
/// risoluzione occupa circa 13 MB.
const HISTORY_LIMIT: usize = 5;

impl StoredPage {
    fn edit(&mut self, new_image: DynamicImage) {
        let old = std::mem::replace(&mut self.image, new_image);
        self.history.push(old);
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.text = None;
    }
}

struct Preview {
    device_id: String,
    cancel: CancelToken,
    thread: JoinHandle<()>,
}

/// Richiesta di scatto istantaneo: il thread di anteprima invia qui il
/// prossimo fotogramma grezzo a piena risoluzione.
type SnapshotRequest = Arc<Mutex<Option<mpsc::Sender<Vec<u8>>>>>;

#[derive(Default)]
struct AppState {
    preview: Mutex<Option<Preview>>,
    /// Elaborazione corrente: letta a ogni fotogramma di anteprima e a ogni scatto.
    processing: Arc<Mutex<Processing>>,
    snapshot: SnapshotRequest,
    /// Elaborazione della pellicola, anche quando nell'interfaccia è scelto
    /// un altro dispositivo: serve alle scansioni chieste da macOS.
    film_processing: Mutex<Option<Processing>>,
    pages: Mutex<Vec<StoredPage>>,
    next_id: AtomicU32,
}

impl AppState {
    /// Ferma l'anteprima e attende che la fotocamera sia rilasciata.
    fn stop_preview(&self) {
        if let Some(p) = self.preview.lock().unwrap().take() {
            p.cancel.cancel();
            let _ = p.thread.join();
        }
    }
}

fn jpeg_base64(img: &DynamicImage, max_side: u32, quality: u8) -> String {
    let img = if img.width().max(img.height()) > max_side {
        img.resize(max_side, max_side, FilterType::Triangle)
    } else {
        img.clone()
    };
    let mut buf = Vec::new();
    JpegEncoder::new_with_quality(&mut Cursor::new(&mut buf), quality)
        .encode_image(&img.to_rgb8())
        .expect("codifica JPEG in memoria");
    base64::engine::general_purpose::STANDARD.encode(buf)
}

fn is_mock(id: &str) -> bool {
    id.starts_with("mock:")
}

fn is_filmscan(id: &str) -> bool {
    id.starts_with("usb:05a9:1550")
}

// ───────────────────────────── dispositivi ─────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceEntry {
    #[serde(flatten)]
    info: DeviceInfo,
    /// "film" | "camera" | "mock": decide quali impostazioni mostrare.
    kind: &'static str,
    /// Risoluzione nativa, se nota senza aprire il dispositivo.
    max_dpi: Option<u32>,
}

#[tauri::command]
fn list_devices() -> CmdResult<Vec<DeviceEntry>> {
    let mut all: Vec<DeviceEntry> = CameraBackend::new()
        .list_devices()
        .unwrap_or_default()
        .into_iter()
        .map(|info| DeviceEntry { info, kind: "camera", max_dpi: None })
        .collect();
    all.extend(FilmscanBackend.list_devices().unwrap_or_default().into_iter().map(|info| DeviceEntry {
        info,
        kind: "film",
        max_dpi: Some(scan_backend_filmscan::estimated_dpi()),
    }));
    all.extend(
        MockBackend
            .list_devices()
            .map_err(to_err)?
            .into_iter()
            .map(|info| DeviceEntry { info, kind: "mock", max_dpi: Some(300) }),
    );
    Ok(all)
}

#[tauri::command]
fn set_processing(processing: Processing, state: State<'_, AppState>) {
    *state.processing.lock().unwrap() = processing;
}

#[tauri::command]
fn set_film_processing(processing: Processing, state: State<'_, AppState>) {
    *state.film_processing.lock().unwrap() = Some(processing);
}

/// Elaborazione per l'anteprima: stessa catena dello scatto, ma senza ricampionamento.
fn preview_process(img: DynamicImage, proc_: &Arc<Mutex<Processing>>) -> DynamicImage {
    // L'anteprima resta intera: il ritaglio fisso si vede come riquadro sopra.
    let p = Processing { target_dpi: None, crop: None, ..*proc_.lock().unwrap() };
    scan_image::process(img, 0, &p).0
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewFrameMsg {
    /// JPEG in base64
    data: String,
    width: u32,
    height: u32,
    luma: f32,
    /// Messaggio d'errore quando l'anteprima non può partire o si interrompe.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl PreviewFrameMsg {
    fn error(e: impl std::fmt::Display) -> Self {
        Self { data: String::new(), width: 0, height: 0, luma: 0.0, error: Some(e.to_string()) }
    }
}

#[tauri::command]
fn start_preview(device_id: String, on_frame: Channel<PreviewFrameMsg>, state: State<'_, AppState>) -> CmdResult<()> {
    state.stop_preview();
    let cancel = CancelToken::default();
    let thread_cancel = cancel.clone();
    let proc_ = state.processing.clone();
    let snapshot = state.snapshot.clone();
    let preview_device = device_id.clone();
    let thread = std::thread::spawn(move || {
        if is_mock(&device_id) {
            // Lo scanner virtuale non ha un flusso live: mostra una pagina di esempio.
            if let Ok(mut dev) = MockBackend.open(&device_id) {
                let settings = ScanSettings { dpi: 100, ..Default::default() };
                let _ = dev.scan(&settings, &thread_cancel, &mut |e| {
                    if let ScanEvent::PageDone(p) = e {
                        let _ = on_frame.send(PreviewFrameMsg {
                            data: jpeg_base64(&p.image, 1280, 75),
                            width: p.image.width(),
                            height: p.image.height(),
                            luma: 200.0,
                            error: None,
                        });
                    }
                });
            }
            return;
        }
        if is_filmscan(&device_id) {
            // Lo scanner per diapositive produce circa 2 fps: si inoltra tutto.
            let r = scan_backend_filmscan::run_preview(&thread_cancel, &mut |f| {
                let scan_backend_filmscan::PreviewFrame { image, luma, raw } = f;
                // Scatto istantaneo: il fotogramma grezzo va a chi l'ha chiesto.
                if let Some(tx) = snapshot.lock().unwrap().take() {
                    let _ = tx.send(raw);
                }
                let img = preview_process(DynamicImage::ImageRgb8(image), &proc_);
                on_frame
                    .send(PreviewFrameMsg {
                        data: jpeg_base64(&img, 1296, 75),
                        width: img.width(),
                        height: img.height(),
                        luma,
                        error: None,
                    })
                    .is_ok()
            });
            if let Err(e) = r {
                eprintln!("anteprima scanner diapositive terminata con errore: {e}");
                let _ = on_frame.send(PreviewFrameMsg::error(e));
            }
            return;
        }
        // ~15 fps verso la UI bastano e lasciano respirare la CPU.
        let min_interval = Duration::from_millis(66);
        let mut last = Instant::now() - min_interval;
        // 4:3 come lo scatto a piena risoluzione, così l'inquadratura coincide.
        let r = run_preview(&device_id, (1600, 1200), &thread_cancel, &mut |f| {
            if last.elapsed() < min_interval {
                return true;
            }
            last = Instant::now();
            let img = preview_process(DynamicImage::ImageRgb8(f.image), &proc_);
            on_frame
                .send(PreviewFrameMsg {
                    data: jpeg_base64(&img, 1280, 70),
                    width: img.width(),
                    height: img.height(),
                    luma: f.luma,
                    error: None,
                })
                .is_ok()
        });
        if let Err(e) = r {
            eprintln!("anteprima terminata con errore: {e}");
            let _ = on_frame.send(PreviewFrameMsg::error(e));
        }
    });
    *state.preview.lock().unwrap() = Some(Preview { device_id: preview_device, cancel, thread });
    Ok(())
}

#[tauri::command]
fn stop_preview(state: State<'_, AppState>) {
    state.stop_preview();
}

// ───────────────────────────── pagine ─────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageMeta {
    id: u32,
    thumb: String,
    width: u32,
    height: u32,
    dpi: u32,
    has_text: bool,
    can_undo: bool,
    /// Scatto preso dall'anteprima in corso: l'interfaccia non deve riavviarla.
    instant: bool,
}

fn meta(p: &StoredPage) -> PageMeta {
    PageMeta {
        can_undo: !p.history.is_empty(),
        id: p.id,
        thumb: jpeg_base64(&p.image, 360, 80),
        width: p.image.width(),
        height: p.image.height(),
        dpi: p.dpi,
        has_text: p.text.is_some(),
        instant: false,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureRequest {
    device_id: String,
    color_mode: ColorMode,
}

/// Scatto istantaneo dallo scanner di pellicola: prende il prossimo
/// fotogramma dalla sessione di anteprima già attiva, quindi niente
/// reinizializzazione del sensore né attesa dell'esposizione.
async fn capture_from_preview(state: &AppState, color_mode: ColorMode) -> CmdResult<Page> {
    let snapshot = state.snapshot.clone();
    spawn_blocking(move || snapshot_blocking(&snapshot, color_mode)).await.map_err(to_err)?
}

/// Prossimo fotogramma a piena risoluzione dall'anteprima dello scanner di pellicola.
fn snapshot_blocking(snapshot: &SnapshotRequest, color_mode: ColorMode) -> CmdResult<Page> {
    let (tx, rx) = mpsc::channel();
    *snapshot.lock().unwrap() = Some(tx);
    let raw = rx.recv_timeout(Duration::from_secs(5));
    snapshot.lock().unwrap().take();
    let raw = raw.map_err(|_| "l'anteprima non ha fornito fotogrammi".to_string())?;
    Ok(scan_backend_filmscan::raw_to_page(&raw, color_mode))
}

fn preview_running_for(state: &AppState, device_id: &str) -> bool {
    state
        .preview
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|p| p.device_id == device_id && !p.thread.is_finished())
}

#[tauri::command]
async fn capture(req: CaptureRequest, state: State<'_, AppState>) -> CmdResult<PageMeta> {
    let t0 = Instant::now();
    eprintln!("[capture] richiesta per {}", req.device_id);
    let instant = is_filmscan(&req.device_id) && preview_running_for(&state, &req.device_id);
    let page = if instant {
        let p = capture_from_preview(&state, req.color_mode).await?;
        eprintln!("[capture] istantaneo dall'anteprima in {:.2}s", t0.elapsed().as_secs_f32());
        p
    } else {
        capture_cold(req, &state).await?
    };
    let mut m = finish_capture(page, &state).await?;
    m.instant = instant;
    eprintln!("[capture] completato in {:.2}s", t0.elapsed().as_secs_f32());
    Ok(m)
}

/// Scatto "a freddo": apre il dispositivo appositamente. Per le fotocamere
/// è sempre così, perché l'anteprima usa una risoluzione più bassa dello scatto.
async fn capture_cold(req: CaptureRequest, state: &AppState) -> CmdResult<Page> {
    // Il dispositivo non può essere aperto due volte: prima si chiude l'anteprima.
    state.stop_preview();
    spawn_blocking(move || scan_cold_blocking(&req.device_id, req.color_mode)).await.map_err(to_err)?
}

fn scan_cold_blocking(device_id: &str, color_mode: ColorMode) -> CmdResult<Page> {
    let (backend, source): (Box<dyn ScannerBackend>, Source) = if is_mock(device_id) {
        (Box::new(MockBackend), Source::Flatbed)
    } else if is_filmscan(device_id) {
        (Box::new(FilmscanBackend), Source::Film)
    } else {
        (Box::new(CameraBackend::new()), Source::Camera)
    };
    let mut dev = backend.open(device_id).map_err(to_err)?;
    let settings = ScanSettings { source, color_mode, ..Default::default() };
    let mut page = None;
    dev.scan(&settings, &CancelToken::default(), &mut |e| {
        if let ScanEvent::PageDone(p) = e {
            page = Some(p)
        }
    })
    .map_err(to_err)?;
    page.ok_or_else(|| "nessuna pagina acquisita".to_string())
}

async fn finish_capture(page: Page, state: &AppState) -> CmdResult<PageMeta> {
    eprintln!("[capture] pagina {}x{} @ {} dpi", page.image.width(), page.image.height(), page.dpi);
    let proc_ = *state.processing.lock().unwrap();
    let (image, dpi) = spawn_blocking(move || scan_image::process(page.image, page.dpi, &proc_))
        .await
        .map_err(to_err)?;
    let page = Page { image, dpi, index: page.index };
    eprintln!("[capture] elaborata: {}x{} @ {} dpi ({:?})", page.image.width(), page.image.height(), page.dpi, proc_);

    let stored = StoredPage {
        id: state.next_id.fetch_add(1, Ordering::Relaxed) + 1,
        image: page.image,
        dpi: page.dpi,
        text: None,
        history: Vec::new(),
    };
    let m = meta(&stored);
    state.pages.lock().unwrap().push(stored);
    Ok(m)
}

fn with_page<T>(state: &AppState, id: u32, f: impl FnOnce(&mut StoredPage) -> T) -> CmdResult<T> {
    let mut pages = state.pages.lock().unwrap();
    let p = pages.iter_mut().find(|p| p.id == id).ok_or("pagina inesistente")?;
    Ok(f(p))
}

/// Immagine della pagina per il visualizzatore, ridotta a 2400 px sul lato lungo.
#[tauri::command]
async fn page_image(id: u32, state: State<'_, AppState>) -> CmdResult<String> {
    let img = with_page(&state, id, |p| p.image.clone())?;
    spawn_blocking(move || jpeg_base64(&img, 2400, 85)).await.map_err(to_err)
}

/// Pagine già acquisite, per risincronizzare l'interfaccia dopo un ricaricamento.
#[tauri::command]
fn list_pages(state: State<'_, AppState>) -> Vec<PageMeta> {
    state.pages.lock().unwrap().iter().map(meta).collect()
}

#[tauri::command]
fn rotate_page(id: u32, clockwise: bool, state: State<'_, AppState>) -> CmdResult<PageMeta> {
    with_page(&state, id, |p| {
        let rotated = if clockwise { p.image.rotate90() } else { p.image.rotate270() };
        p.edit(rotated);
        meta(p)
    })
}

/// Rettangolo di ritaglio in coordinate normalizzate (0..1) rispetto all'immagine.
#[derive(Deserialize)]
struct NormRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[tauri::command]
fn crop_page(id: u32, rect: NormRect, state: State<'_, AppState>) -> CmdResult<PageMeta> {
    with_page(&state, id, |p| {
        let cropped = scan_image::crop_normalized(&p.image, rect.x, rect.y, rect.w, rect.h);
        p.edit(cropped);
        meta(p)
    })
}

/// Valori automatici del pulsante "Migliora" per il tipo di originale.
#[tauri::command]
fn auto_enhance(film: scan_image::FilmType) -> scan_image::Enhance {
    scan_image::Enhance::auto(film)
}

/// Applica i miglioramenti a una foto già acquisita (annullabile).
#[tauri::command]
fn enhance_page(id: u32, enhance: scan_image::Enhance, film: scan_image::FilmType, state: State<'_, AppState>) -> CmdResult<PageMeta> {
    let enhance = scan_image::Enhance { enabled: true, ..enhance };
    with_page(&state, id, |p| {
        let img = scan_image::enhance::enhance(p.image.clone(), &enhance, film);
        p.edit(scan_image::enhance::sharpen(img, &enhance));
        meta(p)
    })
}

/// Annulla l'ultima modifica (ritaglio, rotazione o miglioramento).
#[tauri::command]
fn undo_page(id: u32, state: State<'_, AppState>) -> CmdResult<PageMeta> {
    with_page(&state, id, |p| {
        if let Some(prev) = p.history.pop() {
            p.image = prev;
            p.text = None;
        }
        meta(p)
    })
}

#[tauri::command]
fn delete_page(id: u32, state: State<'_, AppState>) {
    state.pages.lock().unwrap().retain(|p| p.id != id);
}

#[tauri::command]
fn reorder_pages(ids: Vec<u32>, state: State<'_, AppState>) {
    let mut pages = state.pages.lock().unwrap();
    pages.sort_by_key(|p| ids.iter().position(|i| *i == p.id).unwrap_or(usize::MAX));
}

// ───────────────────────────── OCR ed esportazione ─────────────────────────────

fn ocr_options(languages: &[String], dpi: u32) -> OcrOptions {
    OcrOptions { languages: languages.to_vec(), dpi }
}

#[tauri::command]
async fn ocr_page(id: u32, languages: Vec<String>, state: State<'_, AppState>) -> CmdResult<String> {
    let (img, dpi) = with_page(&state, id, |p| (p.image.clone(), p.dpi))?;
    let text = spawn_blocking(move || -> CmdResult<String> {
        let engine = TesseractCli::from_path().map_err(to_err)?;
        engine.recognize_text(&img, &ocr_options(&languages, dpi)).map_err(to_err)
    })
    .await
    .map_err(to_err)??;
    with_page(&state, id, |p| p.text = Some(text.clone()))?;
    Ok(text)
}

#[tauri::command]
fn ocr_languages() -> CmdResult<Vec<String>> {
    TesseractCli::from_path().and_then(|t| t.available_languages()).map_err(to_err)
}

#[tauri::command]
async fn export_pdf(path: String, languages: Vec<String>, state: State<'_, AppState>) -> CmdResult<String> {
    let pages: Vec<(DynamicImage, u32)> =
        state.pages.lock().unwrap().iter().map(|p| (p.image.clone(), p.dpi)).collect();
    if pages.is_empty() {
        return Err("nessuna pagina da esportare".into());
    }
    spawn_blocking(move || -> CmdResult<String> {
        let dir = std::env::temp_dir().join(format!("scan-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(to_err)?;
        let mut files = Vec::new();
        for (i, (img, _)) in pages.iter().enumerate() {
            let f = dir.join(format!("p{:04}.jpg", i + 1));
            let mut out = std::fs::File::create(&f).map_err(to_err)?;
            JpegEncoder::new_with_quality(&mut out, 88).encode_image(&img.to_rgb8()).map_err(to_err)?;
            files.push(f);
        }
        let engine = TesseractCli::from_path().map_err(to_err)?;
        let out = PathBuf::from(&path);
        engine
            .searchable_pdf_files(&files, &ocr_options(&languages, pages[0].1), &out)
            .map_err(to_err)?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(out.display().to_string())
    })
    .await
    .map_err(to_err)?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportImagesRequest {
    dir: String,
    format: ImageFormat,
    base_name: String,
}

/// Salva ogni pagina come file separato (`base_001.tif`, …) senza mai
/// sovrascrivere file esistenti. Restituisce i percorsi scritti.
#[tauri::command]
async fn export_images(req: ExportImagesRequest, state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    let pages: Vec<(DynamicImage, u32)> =
        state.pages.lock().unwrap().iter().map(|p| (p.image.clone(), p.dpi)).collect();
    if pages.is_empty() {
        return Err("nessuna immagine da salvare".into());
    }
    spawn_blocking(move || -> CmdResult<Vec<String>> {
        let dir = PathBuf::from(&req.dir);
        let mut written = Vec::new();
        let mut n = 1;
        for (img, dpi) in &pages {
            let (path, used) = scan_image::export::next_free_path(&dir, &req.base_name, n, req.format);
            scan_image::export::save(img, *dpi, req.format, &path).map_err(to_err)?;
            written.push(path.display().to_string());
            n = used + 1;
        }
        Ok(written)
    })
    .await
    .map_err(to_err)?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .on_window_event(|_, e| {
            if let tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed = e {
                eprintln!("[app] finestra chiusa: {e:?}");
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .setup(|app| {
            escl::spawn_watcher(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_devices,
            set_processing,
            set_film_processing,
            start_preview,
            stop_preview,
            capture,
            page_image,
            list_pages,
            crop_page,
            auto_enhance,
            enhance_page,
            undo_page,
            rotate_page,
            delete_page,
            reorder_pages,
            ocr_page,
            ocr_languages,
            export_pdf,
            export_images,
        ])
        .run(tauri::generate_context!())
        .expect("avvio dell'applicazione");
}
