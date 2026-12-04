// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Post-elaborazione delle acquisizioni, comune a tutti i dispositivi.
//!
//! Ordine fisso: ritaglio automatico → tipo di pellicola → orientamento →
//! ritaglio fisso → miglioramenti → ricampionamento ai dpi richiesti →
//! nitidezza. Il ritaglio va per primo perché i
//! livelli della pellicola si calcolano solo sull'immagine utile, non sul
//! telaietto nero né sul fotogramma adiacente.

pub mod enhance;
pub mod export;

pub use enhance::Enhance;

use image::{DynamicImage, GenericImageView, GrayImage, RgbImage, imageops::FilterType};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FilmType {
    /// Nessuna elaborazione: documenti, foto, stampe.
    #[default]
    None,
    /// Diapositiva / pellicola invertibile (positivo).
    Positive,
    /// Negativo a colori (con maschera arancione).
    ColorNegative,
    /// Negativo in bianco e nero.
    BwNegative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Orientation {
    /// Rotazione oraria in gradi: 0, 90, 180, 270.
    pub rotate: u16,
    /// Specchiatura orizzontale, applicata prima della rotazione
    /// (serve quando la pellicola è inserita dal lato dell'emulsione).
    pub mirror: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Processing {
    pub film: FilmType,
    pub orientation: Orientation,
    pub auto_crop: bool,
    /// dpi di uscita; `None` = risoluzione piena.
    pub target_dpi: Option<u32>,
    /// Ritaglio fisso scelto sull'anteprima, applicato a ogni scatto dopo
    /// orientamento e ritaglio automatico.
    #[serde(default)]
    pub crop: Option<NormRect>,
    /// Miglioramenti (polvere, rumore, colore, nitidezza…).
    #[serde(default)]
    pub enhance: Enhance,
}

/// Rettangolo normalizzato (0..1) rispetto all'immagine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct NormRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Applica l'intera catena. Restituisce l'immagine e i dpi risultanti.
pub fn process(img: DynamicImage, dpi: u32, p: &Processing) -> (DynamicImage, u32) {
    let mut img = img;
    if p.auto_crop {
        if let Some(r) = detect_frame(&img) {
            img = img.crop_imm(r.x, r.y, r.w, r.h);
        }
    }
    img = apply_film(img, p.film);
    img = orient(img, p.orientation);
    if let Some(c) = p.crop {
        img = crop_normalized(&img, c.x, c.y, c.w, c.h);
    }
    img = enhance::enhance(img, &p.enhance, p.film);
    let (img, dpi) = match p.target_dpi {
        Some(t) if t > 0 && t < dpi => (resample(&img, dpi, t), t),
        _ => (img, dpi),
    };
    (enhance::sharpen(img, &p.enhance), dpi)
}

/// Elaborazione senza ritaglio: l'immagine resta il fotogramma intero del
/// sensore (orientato), con colori calcolati sul fotogramma riconosciuto.
/// Serve quando chi riceve l'immagine conosce già l'area fisica
/// (scansioni eSCL: la geometria deve restare quella dichiarata).
pub fn process_full_frame(img: DynamicImage, p: &Processing) -> DynamicImage {
    let reference = if p.auto_crop { detect_frame(&img) } else { None };
    let img = apply_film_ref(img, p.film, reference);
    let img = enhance::enhance(orient(img, p.orientation), &p.enhance, p.film);
    enhance::sharpen(img, &p.enhance)
}

// ───────────────────────────── orientamento ─────────────────────────────

pub fn orient(img: DynamicImage, o: Orientation) -> DynamicImage {
    let img = if o.mirror { img.fliph() } else { img };
    match o.rotate % 360 {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    }
}

// ───────────────────────────── risoluzione ─────────────────────────────

pub fn resample(img: &DynamicImage, from_dpi: u32, to_dpi: u32) -> DynamicImage {
    let k = to_dpi as f64 / from_dpi as f64;
    let w = ((img.width() as f64 * k).round() as u32).max(1);
    let h = ((img.height() as f64 * k).round() as u32).max(1);
    img.resize_exact(w, h, FilterType::Lanczos3)
}

/// Dimensioni in pixel che si otterrebbero a `to_dpi`.
pub fn size_at(w: u32, h: u32, from_dpi: u32, to_dpi: u32) -> (u32, u32) {
    if to_dpi >= from_dpi {
        return (w, h);
    }
    let k = to_dpi as f64 / from_dpi as f64;
    ((w as f64 * k).round() as u32, (h as f64 * k).round() as u32)
}

// ───────────────────────────── pellicola ─────────────────────────────

/// Valori ai percentili `lo` e `hi` (0..1) di un istogramma a 256 livelli.
fn percentiles(hist: &[u64; 256], lo: f64, hi: f64) -> (u8, u8) {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return (0, 255);
    }
    let find = |q: f64| {
        let target = (total as f64 * q) as u64;
        let mut acc = 0;
        for (v, &c) in hist.iter().enumerate() {
            acc += c;
            if acc > target {
                return v as u8;
            }
        }
        255
    };
    (find(lo), find(hi))
}

fn stretch_lut(lo: u8, hi: u8) -> [u8; 256] {
    let mut lut = [0u8; 256];
    let span = (hi as f32 - lo as f32).max(1.0);
    for (v, out) in lut.iter_mut().enumerate() {
        *out = ((v as f32 - lo as f32) / span * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    lut
}

pub fn apply_film(img: DynamicImage, film: FilmType) -> DynamicImage {
    apply_film_ref(img, film, None)
}

/// Come [`apply_film`], ma i livelli si calcolano solo dentro `reference`
/// (il fotogramma) e si applicano a tutta l'immagine: così il telaietto
/// attorno non altera i colori della foto.
pub fn apply_film_ref(img: DynamicImage, film: FilmType, reference: Option<Rect>) -> DynamicImage {
    match film {
        FilmType::None => img,
        FilmType::Positive => DynamicImage::ImageRgb8(positive(img.into_rgb8(), reference)),
        FilmType::ColorNegative => DynamicImage::ImageRgb8(color_negative(img.into_rgb8(), reference)),
        FilmType::BwNegative => DynamicImage::ImageLuma8(bw_negative(img.into_luma8(), reference)),
    }
}

fn inside(r: Option<Rect>, x: u32, y: u32) -> bool {
    r.is_none_or(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
}

/// Negativo colore: inversione e poi livelli separati per canale. Allargare
/// ogni canale tra i suoi percentili 0,5% e 99,5% neutralizza la maschera
/// arancione e la dominante della base.
fn color_negative(mut img: RgbImage, reference: Option<Rect>) -> RgbImage {
    let mut hist = [[0u64; 256]; 3];
    for (x, y, p) in img.enumerate_pixels_mut() {
        let count = inside(reference, x, y);
        for c in 0..3 {
            p.0[c] = 255 - p.0[c];
            if count {
                hist[c][p.0[c] as usize] += 1;
            }
        }
    }
    let luts: Vec<[u8; 256]> = (0..3)
        .map(|c| {
            let (lo, hi) = percentiles(&hist[c], 0.005, 0.995);
            stretch_lut(lo, hi)
        })
        .collect();
    for p in img.pixels_mut() {
        for c in 0..3 {
            p.0[c] = luts[c][p.0[c] as usize];
        }
    }
    img
}

/// Diapositiva: livelli sulla luminanza, con la stessa curva su tutti i
/// canali per non alterare i colori originali.
fn positive(mut img: RgbImage, reference: Option<Rect>) -> RgbImage {
    let mut hist = [0u64; 256];
    for (x, y, p) in img.enumerate_pixels() {
        if inside(reference, x, y) {
            let [r, g, b] = p.0;
            hist[((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as usize] += 1;
        }
    }
    let (lo, hi) = percentiles(&hist, 0.001, 0.999);
    let lut = stretch_lut(lo, hi);
    for p in img.pixels_mut() {
        for c in 0..3 {
            p.0[c] = lut[p.0[c] as usize];
        }
    }
    img
}

fn bw_negative(mut img: GrayImage, reference: Option<Rect>) -> GrayImage {
    let mut hist = [0u64; 256];
    for (x, y, p) in img.enumerate_pixels_mut() {
        p.0[0] = 255 - p.0[0];
        if inside(reference, x, y) {
            hist[p.0[0] as usize] += 1;
        }
    }
    let (lo, hi) = percentiles(&hist, 0.005, 0.995);
    let lut = stretch_lut(lo, hi);
    for p in img.pixels_mut() {
        p.0[0] = lut[p.0[0] as usize];
    }
    img
}

// ───────────────────────────── ritaglio automatico ─────────────────────────────

/// Il segmento più lungo di valori "chiari" in un profilo, cioè non
/// telaietto. Restituisce `None` se il profilo è chiaro quasi ovunque.
fn widest_bright_run(profile: &[f32]) -> Option<(usize, usize)> {
    let n = profile.len();
    if n == 0 {
        return None;
    }
    let mut sorted = profile.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p90 = sorted[(n * 9) / 10];
    // Il telaietto (plastica o cartone) è molto più scuro di qualunque
    // pellicola in trasparenza, anche della base di un negativo.
    let thr = (p90 * 0.25).max(12.0);
    let min_dark = (n / 100).max(2);

    // Le zone scure più strette di `min_dark` contano come chiare (righe sottili, graffi).
    let dark: Vec<bool> = profile.iter().map(|&v| v < thr).collect();
    let mut bright = vec![true; n];
    let mut i = 0;
    while i < n {
        if dark[i] {
            let start = i;
            while i < n && dark[i] {
                i += 1;
            }
            if i - start >= min_dark {
                bright[start..i].iter_mut().for_each(|b| *b = false);
            }
        } else {
            i += 1;
        }
    }

    let (mut best, mut cur_start) = ((0, 0), None);
    for (i, &b) in bright.iter().chain(std::iter::once(&false)).enumerate() {
        match (b, cur_start) {
            (true, None) => cur_start = Some(i),
            (false, Some(s)) => {
                if i - s > best.1 - best.0 {
                    best = (s, i);
                }
                cur_start = None;
            }
            _ => {}
        }
    }
    if best.1 - best.0 < n / 5 { None } else { Some(best) }
}

/// Trova il fotogramma utile, escludendo telaietto e porzioni scure ai
/// bordi. Lavora su una copia ridotta per essere veloce anche a piena
/// risoluzione. Restituisce `None` se non c'è niente da ritagliare.
/// Ritaglio manuale con rettangolo normalizzato (0..1). Il risultato è sempre
/// dentro l'immagine e largo/alto almeno 1 pixel.
pub fn crop_normalized(img: &DynamicImage, x: f64, y: f64, w: f64, h: f64) -> DynamicImage {
    let (iw, ih) = (img.width(), img.height());
    let px = |v: f64, n: u32| (v.clamp(0.0, 1.0) * n as f64).round() as u32;
    let x0 = px(x, iw).min(iw - 1);
    let y0 = px(y, ih).min(ih - 1);
    let x1 = px(x + w, iw).clamp(x0 + 1, iw);
    let y1 = px(y + h, ih).clamp(y0 + 1, ih);
    img.crop_imm(x0, y0, x1 - x0, y1 - y0)
}

pub fn detect_frame(img: &DynamicImage) -> Option<Rect> {
    let (w, h) = img.dimensions();
    let scale = (w.max(h) / 512).max(1);
    let small = img.resize(w / scale, h / scale, FilterType::Triangle).into_luma8();
    let (sw, sh) = small.dimensions();

    // Prima le colonne su tutta l'altezza, poi le righe solo dentro le colonne trovate.
    let col: Vec<f32> = (0..sw)
        .map(|x| (0..sh).map(|y| small.get_pixel(x, y).0[0] as f32).sum::<f32>() / sh as f32)
        .collect();
    let (x0, x1) = widest_bright_run(&col).unwrap_or((0, sw as usize));
    let row: Vec<f32> = (0..sh)
        .map(|y| (x0..x1).map(|x| small.get_pixel(x as u32, y).0[0] as f32).sum::<f32>() / (x1 - x0) as f32)
        .collect();
    let (y0, y1) = widest_bright_run(&row).unwrap_or((0, sh as usize));

    if x1 - x0 >= sw as usize * 97 / 100 && y1 - y0 >= sh as usize * 97 / 100 {
        return None;
    }
    // Rientro dell'1%: elimina la sfumatura del bordo del telaietto.
    let inset_x = ((x1 - x0) / 100) as u32;
    let inset_y = ((y1 - y0) / 100) as u32;
    let x = (x0 as u32 + inset_x) * scale;
    let y = (y0 as u32 + inset_y) * scale;
    let rw = ((x1 - x0) as u32 - 2 * inset_x) * scale;
    let rh = ((y1 - y0) as u32 - 2 * inset_y) * scale;
    Some(Rect { x, y, w: rw.min(w - x), h: rh.min(h - y) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_crop_applies_after_orientation() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(400, 200));
        let p = Processing {
            orientation: Orientation { rotate: 90, mirror: false },
            crop: Some(NormRect { x: 0.0, y: 0.5, w: 1.0, h: 0.5 }),
            ..Default::default()
        };
        let (out, _) = process(img, 300, &p);
        // ruotata: 200x400, poi metà inferiore: 200x200
        assert_eq!((out.width(), out.height()), (200, 200));
    }

    #[test]
    fn crop_normalized_stays_inside() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(1000, 600));
        let c = crop_normalized(&img, 0.1, 0.25, 0.5, 0.5);
        assert_eq!((c.width(), c.height()), (500, 300));
        // fuori dai bordi: limitato all'immagine
        let c = crop_normalized(&img, 0.9, 0.9, 0.5, 0.5);
        assert_eq!((c.width(), c.height()), (100, 60));
        // degenere: almeno 1 pixel
        let c = crop_normalized(&img, 1.0, 1.0, 0.0, 0.0);
        assert_eq!((c.width(), c.height()), (1, 1));
    }
    use image::{Rgb, RgbImage};

    #[test]
    fn rotation_and_mirror() {
        let mut img = RgbImage::new(4, 2);
        img.put_pixel(0, 0, Rgb([255, 0, 0])); // rosso in alto a sinistra
        let img = DynamicImage::ImageRgb8(img);
        let r = orient(img.clone(), Orientation { rotate: 90, mirror: false });
        assert_eq!(r.dimensions(), (2, 4));
        assert_eq!(r.to_rgb8().get_pixel(1, 0).0, [255, 0, 0]); // ora in alto a destra
        let m = orient(img, Orientation { rotate: 0, mirror: true });
        assert_eq!(m.to_rgb8().get_pixel(3, 0).0, [255, 0, 0]);
    }

    #[test]
    fn resample_halves_size() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(2000, 1000));
        let (out, dpi) = process(img, 1800, &Processing { target_dpi: Some(900), ..Default::default() });
        assert_eq!((out.width(), out.height(), dpi), (1000, 500, 900));
        // una richiesta oltre la risoluzione nativa non ingrandisce
        let img = DynamicImage::ImageRgb8(RgbImage::new(20, 10));
        let (out, dpi) = process(img, 300, &Processing { target_dpi: Some(600), ..Default::default() });
        assert_eq!((out.width(), dpi), (20, 300));
    }

    #[test]
    fn color_negative_removes_orange_mask() {
        // Negativo di un grigio neutro: base arancione (alto R, medio G, basso B)
        // più una zona "esposta" più densa.
        let img = RgbImage::from_fn(100, 100, |x, _| if x < 50 { Rgb([230, 150, 90]) } else { Rgb([130, 70, 30]) });
        let out = color_negative(img, None);
        let a = out.get_pixel(10, 10).0;
        let b = out.get_pixel(90, 10).0;
        // dopo la conversione entrambe le zone devono essere neutre (r ≈ g ≈ b)
        for p in [a, b] {
            assert!(p.iter().max().unwrap() - p.iter().min().unwrap() <= 2, "{p:?}");
        }
        // la zona più densa del negativo diventa la più chiara
        assert!(b[0] > a[0]);
    }

    #[test]
    fn detects_frame_inside_dark_holder() {
        // 400x300: telaietto nero con finestra chiara in (100..380, 20..280)
        let img = RgbImage::from_fn(400, 300, |x, y| {
            if (100..380).contains(&x) && (20..280).contains(&y) { Rgb([180, 140, 100]) } else { Rgb([3, 3, 3]) }
        });
        let r = detect_frame(&DynamicImage::ImageRgb8(img)).expect("ritaglio");
        assert!((100..=106).contains(&r.x), "{r:?}");
        assert!((20..=26).contains(&r.y), "{r:?}");
        assert!(r.x + r.w <= 380 && r.x + r.w >= 372, "{r:?}");
    }

    #[test]
    fn no_crop_when_frame_fills_image() {
        let img = RgbImage::from_pixel(300, 200, Rgb([120, 120, 120]));
        assert!(detect_frame(&DynamicImage::ImageRgb8(img)).is_none());
    }
}
