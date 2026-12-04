// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! `scan` — strumento da riga di comando per provare backend e OCR senza UI.
//!
//! ```text
//! scan list
//! scan capture -o pagina.png [--device Doccamera] [--gray] [--ocr]
//! scan ocr pagina.png [--pdf pagina.pdf]
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use scan_backend_camera::{CameraBackend, looks_like_document_camera};
use scan_backend_mock::MockBackend;
use scan_core::*;
use scan_ocr::{OcrEngine, OcrOptions, TesseractCli};

#[derive(Parser)]
#[command(name = "scan", version, about = "Acquisizione documenti e OCR")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Elenca i dispositivi di tutti i backend
    List,
    /// Acquisisce una pagina e la salva su file
    Capture {
        /// File di uscita (.png, .jpg, .tiff)
        #[arg(short, long, default_value = "pagina.png")]
        out: PathBuf,
        /// Nome (anche parziale) o id del dispositivo; predefinito: la prima document camera
        #[arg(short, long)]
        device: Option<String>,
        /// Usa lo scanner virtuale
        #[arg(long)]
        mock: bool,
        /// Scala di grigi
        #[arg(long)]
        gray: bool,
        /// Esegue anche l'OCR: scrive <out>.txt e <out>.pdf ricercabile
        #[arg(long)]
        ocr: bool,
        /// Lingue OCR (codici Tesseract separati da +)
        #[arg(long, default_value = "ita+eng")]
        lang: String,
        #[command(flatten)]
        proc_: ProcArgs,
    },
    /// OCR di un'immagine esistente
    Ocr {
        image: PathBuf,
        /// Scrive anche un PDF ricercabile
        #[arg(long)]
        pdf: Option<PathBuf>,
        #[arg(long, default_value = "ita+eng")]
        lang: String,
        /// Risoluzione dell'immagine, se nota
        #[arg(long, default_value_t = 300)]
        dpi: u32,
    },
}

#[derive(clap::Args)]
struct ProcArgs {
    /// Tipo di pellicola: positive (diapositiva), color (negativo colore), bw (negativo B/N)
    #[arg(long)]
    film: Option<String>,
    /// Rotazione oraria: 0, 90, 180, 270
    #[arg(long, default_value_t = 0)]
    rotate: u16,
    /// Specchia orizzontalmente
    #[arg(long)]
    mirror: bool,
    /// Ritaglio automatico del fotogramma (pellicola)
    #[arg(long)]
    crop: bool,
    /// Miglioramenti automatici (polvere, rumore, colore, nitidezza)
    #[arg(long)]
    migliora: bool,
    /// dpi di uscita (sotto la risoluzione nativa)
    #[arg(long)]
    dpi: Option<u32>,
}

impl ProcArgs {
    fn processing(&self) -> Result<scan_image::Processing> {
        use scan_image::FilmType;
        let film = match self.film.as_deref() {
            None => FilmType::None,
            Some("positive") => FilmType::Positive,
            Some("color") => FilmType::ColorNegative,
            Some("bw") => FilmType::BwNegative,
            Some(other) => bail!("tipo di pellicola sconosciuto: {other}"),
        };
        if self.rotate % 90 != 0 {
            bail!("rotazione non valida: {}", self.rotate);
        }
        Ok(scan_image::Processing {
            film,
            orientation: scan_image::Orientation { rotate: self.rotate % 360, mirror: self.mirror },
            auto_crop: self.crop,
            target_dpi: self.dpi,
            crop: None,
            enhance: if self.migliora { scan_image::Enhance::auto(film) } else { Default::default() },
        })
    }
}

fn backends(mock: bool) -> Vec<Box<dyn ScannerBackend>> {
    if mock {
        vec![Box::new(MockBackend)]
    } else {
        vec![Box::new(CameraBackend::new()), Box::new(scan_backend_filmscan::FilmscanBackend)]
    }
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List => list(),
        Cmd::Capture { out, device, mock, gray, ocr, lang, proc_ } => {
            capture(&out, device, mock, gray, ocr.then_some(lang), &proc_.processing()?)
        }
        Cmd::Ocr { image, pdf, lang, dpi } => {
            let img = image::open(&image).with_context(|| format!("apertura {}", image.display()))?;
            run_ocr(&img, dpi, &lang, &image.with_extension("txt"), pdf.as_deref())
        }
    }
}

fn list() -> Result<()> {
    for b in backends(false).into_iter().chain(backends(true)) {
        match b.list_devices() {
            Ok(devs) => {
                for d in devs {
                    let star = if looks_like_document_camera(&d.name) { "★" } else { " " };
                    println!("{star} [{:?}] {}  —  id: {}", d.backend, d.name, d.id);
                }
            }
            Err(e) => eprintln!("[{:?}] errore: {e}", b.kind()),
        }
    }
    Ok(())
}

fn pick_device(backend: &dyn ScannerBackend, wanted: Option<&str>) -> Result<DeviceInfo> {
    let devs = backend.list_devices()?;
    let found = match wanted {
        Some(w) => {
            let w = w.to_lowercase();
            devs.into_iter().find(|d| d.id.eq_ignore_ascii_case(&w) || d.name.to_lowercase().contains(&w))
        }
        // list_devices mette le document camera per prime
        None => devs.into_iter().find(|d| looks_like_document_camera(&d.name) || d.backend == BackendKind::Mock),
    };
    match found {
        Some(d) => Ok(d),
        None => bail!("nessun dispositivo adatto trovato (usa `scan list` e `--device`)"),
    }
}

fn capture(
    out: &Path,
    device: Option<String>,
    mock: bool,
    gray: bool,
    ocr_lang: Option<String>,
    processing: &scan_image::Processing,
) -> Result<()> {
    // Primo backend che ha un dispositivo adatto.
    let (backend, info) = backends(mock)
        .into_iter()
        .find_map(|b| pick_device(b.as_ref(), device.as_deref()).ok().map(|d| (b, d)))
        .context("nessun dispositivo adatto trovato (usa `scan list` e `--device`)")?;
    eprintln!("Dispositivo: {} ({:?})", info.name, info.backend);

    let mut dev = backend.open(&info.id)?;
    let settings = ScanSettings {
        source: match info.backend {
            BackendKind::Mock => Source::Flatbed,
            BackendKind::NativeUsb => Source::Film,
            _ => Source::Camera,
        },
        color_mode: if gray { ColorMode::Gray } else { ColorMode::Color },
        ..Default::default()
    };

    let t0 = Instant::now();
    let mut page = None;
    dev.scan(&settings, &CancelToken::default(), &mut |ev| match ev {
        ScanEvent::Started => eprint!("Stabilizzazione esposizione "),
        ScanEvent::Progress { .. } => {
            eprint!(".");
            let _ = std::io::stderr().flush();
        }
        ScanEvent::PageDone(p) => page = Some(p),
        ScanEvent::Finished { .. } => eprintln!(" fatto in {:.1}s", t0.elapsed().as_secs_f32()),
    })?;
    let page = page.context("il dispositivo non ha restituito pagine")?;
    let (image, dpi) = scan_image::process(page.image, page.dpi, processing);
    let page = Page { image, dpi, index: page.index };

    page.image.save(out).with_context(|| format!("salvataggio {}", out.display()))?;
    eprintln!(
        "Salvato {} — {}×{} px, ~{} dpi stimati",
        out.display(),
        page.image.width(),
        page.image.height(),
        page.dpi
    );

    if let Some(lang) = ocr_lang {
        run_ocr(&page.image, page.dpi, &lang, &out.with_extension("txt"), Some(&out.with_extension("pdf")))?;
    }
    Ok(())
}

fn run_ocr(img: &DynamicImage, dpi: u32, lang: &str, txt: &Path, pdf: Option<&Path>) -> Result<()> {
    let engine = TesseractCli::from_path()?;
    let opts = OcrOptions { languages: lang.split('+').map(String::from).collect(), dpi };
    let t0 = Instant::now();
    let text = engine.recognize_text(img, &opts)?;
    std::fs::write(txt, &text)?;
    eprintln!(
        "OCR ({}) in {:.1}s: {} parole → {}",
        engine.name(),
        t0.elapsed().as_secs_f32(),
        text.split_whitespace().count(),
        txt.display()
    );
    if let Some(pdf) = pdf {
        std::fs::write(pdf, engine.searchable_pdf(img, &opts)?)?;
        eprintln!("PDF ricercabile → {}", pdf.display());
    }
    Ok(())
}
