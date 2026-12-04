// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Condivisione dello scanner di diapositive con le app di sistema
//! (Acquisizione Immagine, Anteprima, …) tramite il server eSCL locale.
//!
//! Un thread controlla ogni pochi secondi se lo scanner è collegato: quando
//! compare avvia e annuncia il server, quando sparisce lo ritira.

use std::sync::Arc;
use std::time::Duration;

use scan_backend_filmscan::FilmscanBackend;
use scan_core::{ColorMode, ScannerBackend};
use scan_escl::{EsclServer, ScanProvider, ScannerInfo};
use scan_image::{FilmType, Orientation, Processing};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

/// Elaborazione predefinita per la pellicola, finché l'interfaccia non manda la sua.
pub fn default_film_processing() -> Processing {
    Processing {
        film: FilmType::ColorNegative,
        orientation: Orientation { rotate: 90, mirror: false },
        auto_crop: true,
        target_dpi: None,
        crop: None,
        enhance: Default::default(),
    }
}

/// Avviso all'interfaccia: una scansione richiesta da un'altra app.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EsclEvent {
    phase: &'static str, // "start" | "end"
    /// Lo scatto ha dovuto chiudere l'anteprima: l'interfaccia la riapre.
    restart_preview: bool,
    error: Option<String>,
}

struct FilmProvider {
    app: AppHandle,
    device_id: String,
}

impl ScanProvider for FilmProvider {
    fn info(&self) -> ScannerInfo {
        let p = film_processing(&self.app);
        let dpi = scan_backend_filmscan::estimated_dpi() as f64;
        let (w, h) = (
            scan_backend_filmscan::WIDTH as f64 / dpi,
            scan_backend_filmscan::HEIGHT as f64 / dpi,
        );
        let area = if p.orientation.rotate % 180 == 90 { (h, w) } else { (w, h) };
        ScannerInfo {
            name: "Scanner diapositive (ScanRevive)".into(),
            make_and_model: "Irradio Filmscan OV5621".into(),
            manufacturer: "Irradio".into(),
            uuid: scan_escl::stable_uuid("scanrevive:05a9:1550"),
            area_inches: area,
            resolutions: vec![75, 150, 300, 600, 1200, dpi as u32],
        }
    }

    fn scan(&self, color: ColorMode) -> Result<(image::DynamicImage, u32), String> {
        let state = self.app.state::<AppState>();
        let instant = crate::preview_running_for(&state, &self.device_id);
        let _ = self.app.emit("escl-scan", EsclEvent { phase: "start", restart_preview: false, error: None });
        eprintln!("[escl] scansione richiesta (istantanea: {instant})");
        let page = if instant {
            crate::snapshot_blocking(&state.snapshot, color)
        } else {
            state.stop_preview();
            crate::scan_cold_blocking(&self.device_id, color)
        };
        // Fotogramma intero: deve coincidere con l'area dichiarata a macOS,
        // che poi ritaglia da sé (anteprima, selezione, elementi separati).
        let result = page.map(|page| {
            (scan_image::process_full_frame(page.image, &film_processing(&self.app)), page.dpi)
        });
        let _ = self.app.emit(
            "escl-scan",
            EsclEvent { phase: "end", restart_preview: !instant, error: result.as_ref().err().cloned() },
        );
        result
    }
}

fn film_processing(app: &AppHandle) -> Processing {
    app.state::<AppState>().film_processing.lock().unwrap().unwrap_or_else(default_film_processing)
}

fn find_filmscan() -> Option<String> {
    FilmscanBackend.list_devices().ok()?.into_iter().next().map(|d| d.id)
}

/// Avvia il thread che tiene il server allineato alla presenza dello scanner.
pub fn spawn_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("escl-watch".into())
        .spawn(move || {
            let mut current: Option<(String, EsclServer)> = None;
            loop {
                let found = find_filmscan();
                let same = matches!((&current, &found), (Some((a, _)), Some(b)) if a == b);
                if !same {
                    if current.take().is_some() {
                        eprintln!("[escl] scanner scollegato: annuncio ritirato");
                    }
                    if let Some(id) = found {
                        let provider = Arc::new(FilmProvider { app: app.clone(), device_id: id.clone() });
                        match EsclServer::start(provider) {
                            Ok(srv) => {
                                eprintln!("[escl] scanner condiviso con il sistema sulla porta {}", srv.port());
                                current = Some((id, srv));
                            }
                            Err(e) => eprintln!("[escl] condivisione non disponibile: {e}"),
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        })
        .expect("thread escl");
}
