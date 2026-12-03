// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! OCR dietro un trait, così da poter affiancare a Tesseract motori nativi
//! (Apple Vision su macOS, Windows.Media.Ocr su Windows) senza toccare il resto.
//!
//! Per ora Tesseract è invocato come eseguibile: zero problemi di linking in
//! sviluppo. Nella distribuzione verrà incluso nel bundle (o collegato come
//! libreria) insieme ai file `.traineddata` delle lingue scelte.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use image::{DynamicImage, ImageFormat};

#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    #[error("motore OCR non disponibile: {0}")]
    Unavailable(String),
    #[error("lingua non installata: {0}")]
    MissingLanguage(String),
    #[error("OCR fallito: {0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, OcrError>;

#[derive(Debug, Clone)]
pub struct OcrOptions {
    /// Codici lingua Tesseract, es. `["ita", "eng"]`.
    pub languages: Vec<String>,
    /// Risoluzione dell'immagine, usata da Tesseract per stimare le dimensioni dei caratteri.
    pub dpi: u32,
}

impl Default for OcrOptions {
    fn default() -> Self {
        Self { languages: vec!["ita".into(), "eng".into()], dpi: 300 }
    }
}

pub trait OcrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn available_languages(&self) -> Result<Vec<String>>;
    /// Testo semplice.
    fn recognize_text(&self, image: &DynamicImage, opts: &OcrOptions) -> Result<String>;
    /// PDF di una pagina con l'immagine originale e il testo invisibile sovrapposto
    /// (selezionabile e ricercabile).
    fn searchable_pdf(&self, image: &DynamicImage, opts: &OcrOptions) -> Result<Vec<u8>>;
}

pub struct TesseractCli {
    binary: PathBuf,
}

impl TesseractCli {
    /// Usa `tesseract` dal PATH.
    pub fn from_path() -> Result<Self> {
        Self::with_binary("tesseract")
    }

    pub fn with_binary(binary: impl Into<PathBuf>) -> Result<Self> {
        let binary = binary.into();
        let ok = Command::new(&binary)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return Err(OcrError::Unavailable(format!("{} non eseguibile", binary.display())));
        }
        Ok(Self { binary })
    }

    fn check_languages(&self, opts: &OcrOptions) -> Result<()> {
        let have = self.available_languages()?;
        match opts.languages.iter().find(|l| !have.contains(l)) {
            Some(missing) => Err(OcrError::MissingLanguage(missing.clone())),
            None => Ok(()),
        }
    }

    /// Passa l'immagine via stdin come PNG e restituisce lo stdout.
    fn run(&self, image: &DynamicImage, opts: &OcrOptions, output_kind: &[&str]) -> Result<Vec<u8>> {
        self.check_languages(opts)?;
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
            .map_err(|e| OcrError::Failed(e.to_string()))?;

        let mut child = Command::new(&self.binary)
            .args(["stdin", "stdout", "-l", &opts.languages.join("+")])
            .args(["--dpi", &opts.dpi.to_string()])
            .args(output_kind)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().expect("stdin piped").write_all(&png)?;
        let out = child.wait_with_output()?;
        if !out.status.success() {
            return Err(OcrError::Failed(String::from_utf8_lossy(&out.stderr).into_owned()));
        }
        Ok(out.stdout)
    }
}

impl OcrEngine for TesseractCli {
    fn name(&self) -> &'static str {
        "Tesseract"
    }

    fn available_languages(&self) -> Result<Vec<String>> {
        let out = Command::new(&self.binary).arg("--list-langs").output()?;
        // La prima riga è un'intestazione ("List of available languages ...").
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    fn recognize_text(&self, image: &DynamicImage, opts: &OcrOptions) -> Result<String> {
        let bytes = self.run(image, opts, &[])?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn searchable_pdf(&self, image: &DynamicImage, opts: &OcrOptions) -> Result<Vec<u8>> {
        self.run(image, opts, &["pdf"])
    }
}

impl TesseractCli {
    /// PDF ricercabile multipagina da immagini su disco, una pagina per
    /// immagine e nell'ordine dato. I JPEG vengono incorporati senza
    /// ricompressione, così il PDF resta compatto.
    pub fn searchable_pdf_files(&self, images: &[PathBuf], opts: &OcrOptions, out_pdf: &Path) -> Result<()> {
        self.check_languages(opts)?;
        let list = out_pdf.with_extension("pages.txt");
        let body: String = images.iter().map(|p| format!("{}\n", p.display())).collect();
        std::fs::write(&list, body)?;
        // Tesseract aggiunge da sé l'estensione .pdf
        let base = out_pdf.with_extension("");
        let out = Command::new(&self.binary)
            .arg(&list)
            .arg(&base)
            .args(["-l", &opts.languages.join("+")])
            .args(["--dpi", &opts.dpi.to_string()])
            .arg("pdf")
            .output()?;
        let _ = std::fs::remove_file(&list);
        if !out.status.success() {
            return Err(OcrError::Failed(String::from_utf8_lossy(&out.stderr).into_owned()));
        }
        let produced = base.with_extension("pdf");
        if produced != out_pdf {
            std::fs::rename(produced, out_pdf)?;
        }
        Ok(())
    }
}

/// Comodità per test e strumenti: OCR di un file su disco.
pub fn ocr_file(engine: &dyn OcrEngine, path: &Path, opts: &OcrOptions) -> Result<String> {
    let img = image::open(path).map_err(|e| OcrError::Failed(e.to_string()))?;
    engine.recognize_text(&img, opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Richiede Tesseract installato; viene saltato altrimenti.
    #[test]
    fn tesseract_has_italian() {
        let Ok(t) = TesseractCli::from_path() else { return };
        let langs = t.available_languages().unwrap();
        assert!(langs.iter().any(|l| l == "ita"), "manca il modello 'ita'");
    }
}
