// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Miglioramento delle immagini: polvere e graffi, rumore e grana, colore,
//! esposizione e contrasto, saturazione, nitidezza.
//!
//! Tutti i filtri costano O(pixel) qualunque sia il raggio (medie mobili,
//! guided filter, minimi/massimi a finestra) e lavorano in parallelo: così
//! reggono anche l'anteprima dal vivo. I raggi sono riferiti a un'immagine
//! larga circa 2600 px e si adattano alla dimensione reale, perché anteprima
//! e scatto mostrino lo stesso effetto.
//!
//! Ordine: polvere → rumore → toni (colore, livelli, esposizione, contrasto)
//! → saturazione; la nitidezza si applica a parte, dopo il ricampionamento.

use image::{DynamicImage, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::FilmType;

/// Regolazioni. Le intensità vanno da 0 a 1, le correzioni da -1 a +1;
/// 0 vuol dire "non toccare".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Enhance {
    /// Interruttore generale: spento, l'immagine non cambia.
    pub enabled: bool,
    /// Bilanciamento del bianco automatico (toglie le dominanti).
    pub auto_color: bool,
    /// Livelli automatici: punto del nero, del bianco e dei mezzitoni.
    pub auto_levels: bool,
    /// Esposizione, in stop (-1..+1).
    pub exposure: f32,
    /// Contrasto (-1..+1).
    pub contrast: f32,
    /// Saturazione (-1..+1): -1 è bianco e nero.
    pub saturation: f32,
    /// Riduzione di rumore e grana (0..1).
    pub denoise: f32,
    /// Nitidezza (0..1).
    pub sharpen: f32,
    /// Rimozione di polvere e piccoli graffi (0..1).
    pub dust: f32,
}

impl Enhance {
    /// Valori del pulsante "Migliora": correzioni automatiche e filtri
    /// moderati, adatti al tipo di originale.
    pub fn auto(film: FilmType) -> Self {
        let film_scan = film != FilmType::None;
        Self {
            enabled: true,
            auto_color: true,
            auto_levels: true,
            exposure: 0.0,
            contrast: 0.0,
            // Le diapositive vecchie sono spesso sbiadite.
            saturation: if film == FilmType::Positive { 0.12 } else { 0.0 },
            denoise: if film_scan { 0.4 } else { 0.25 },
            sharpen: 0.3,
            // Sui documenti la "polvere" potrebbe essere punteggiatura.
            dust: if film_scan { 0.35 } else { 0.0 },
        }
    }

    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.auto_color
                || self.auto_levels
                || self.exposure != 0.0
                || self.contrast != 0.0
                || self.saturation != 0.0
                || self.denoise > 0.0
                || self.sharpen > 0.0
                || self.dust > 0.0)
    }
}

/// Parte dei miglioramenti da applicare prima del ricampionamento.
pub fn enhance(img: DynamicImage, e: &Enhance, film: FilmType) -> DynamicImage {
    if !e.is_active() {
        return img;
    }
    with_rgb(img, |rgb| {
        let mut p = Planes::from_rgb(&rgb);
        let k = scale(p.w, p.h);
        if e.dust > 0.0 {
            p.remove_dust(e.dust.min(1.0), dust_polarity(film), k);
        }
        if e.denoise > 0.0 {
            p.denoise(e.denoise.min(1.0), k);
        }
        let mut out = p.to_rgb();
        tone(&mut out, e);
        if e.saturation != 0.0 {
            saturate(&mut out, e.saturation.clamp(-1.0, 1.0));
        }
        out
    })
}

/// Nitidezza, da applicare all'immagine nella sua dimensione finale.
pub fn sharpen(img: DynamicImage, e: &Enhance) -> DynamicImage {
    if !e.enabled || e.sharpen <= 0.0 {
        return img;
    }
    with_rgb(img, |rgb| {
        let mut p = Planes::from_rgb(&rgb);
        let k = scale(p.w, p.h);
        p.sharpen(e.sharpen.min(1.0), k);
        p.to_rgb()
    })
}

/// Lavora in RGB e restituisce lo stesso tipo di immagine ricevuto
/// (i negativi in bianco e nero restano in scala di grigi).
fn with_rgb(img: DynamicImage, f: impl FnOnce(RgbImage) -> RgbImage) -> DynamicImage {
    let gray = matches!(img, DynamicImage::ImageLuma8(_) | DynamicImage::ImageLuma16(_));
    let out = DynamicImage::ImageRgb8(f(img.into_rgb8()));
    if gray { DynamicImage::ImageLuma8(out.into_luma8()) } else { out }
}

/// Fattore di scala dei raggi rispetto a un fotogramma di riferimento.
fn scale(w: usize, h: usize) -> f32 {
    (w.max(h) as f32 / 2600.0).clamp(0.2, 3.0)
}

fn radius(base: f32, k: f32) -> usize {
    (base * k).round().max(1.0) as usize
}

/// Che aspetto ha la polvere nell'immagine finale: blocca la luce, quindi è
/// scura sulle diapositive e chiara sui negativi dopo l'inversione.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Polarity {
    Dark,
    Bright,
}

fn dust_polarity(film: FilmType) -> Polarity {
    match film {
        FilmType::ColorNegative | FilmType::BwNegative => Polarity::Bright,
        FilmType::None | FilmType::Positive => Polarity::Dark,
    }
}

// ───────────────────────────── piani di colore ─────────────────────────────

/// Immagine come luminanza (Y) e due differenze di colore (B-Y, R-Y), in 0..1.
struct Planes {
    w: usize,
    h: usize,
    y: Vec<f32>,
    cb: Vec<f32>,
    cr: Vec<f32>,
}

const KR: f32 = 0.299;
const KG: f32 = 0.587;
const KB: f32 = 0.114;

impl Planes {
    fn from_rgb(img: &RgbImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let n = w * h;
        let (mut y, mut cb, mut cr) = (vec![0f32; n], vec![0f32; n], vec![0f32; n]);
        let raw = img.as_raw();
        y.par_iter_mut()
            .zip(cb.par_iter_mut())
            .zip(cr.par_iter_mut())
            .enumerate()
            .for_each(|(i, ((y, cb), cr))| {
                let r = raw[i * 3] as f32 / 255.0;
                let g = raw[i * 3 + 1] as f32 / 255.0;
                let b = raw[i * 3 + 2] as f32 / 255.0;
                *y = KR * r + KG * g + KB * b;
                *cb = b - *y;
                *cr = r - *y;
            });
        Self { w, h, y, cb, cr }
    }

    fn to_rgb(&self) -> RgbImage {
        let mut raw = vec![0u8; self.w * self.h * 3];
        raw.par_chunks_mut(3).enumerate().for_each(|(i, px)| {
            let y = self.y[i];
            let r = y + self.cr[i];
            let b = y + self.cb[i];
            let g = (y - KR * r - KB * b) / KG;
            px[0] = to_u8(r);
            px[1] = to_u8(g);
            px[2] = to_u8(b);
        });
        RgbImage::from_raw(self.w as u32, self.h as u32, raw).expect("dimensioni coerenti")
    }

    /// Rumore e grana: guided filter leggero sulla luminanza (conserva i
    /// bordi) e più deciso sul colore, dove il sensore fa più rumore e
    /// l'occhio nota meno la perdita di dettaglio.
    fn denoise(&mut self, s: f32, k: f32) {
        let (w, h) = (self.w, self.h);
        let ey = 0.012 + 0.05 * s;
        self.y = guided(&self.y, w, h, radius(2.0, k), ey * ey);
        let ec = 0.02 + 0.08 * s;
        let rc = radius(3.0 + 6.0 * s, k);
        self.cb = guided(&self.cb, w, h, rc, ec * ec);
        self.cr = guided(&self.cr, w, h, rc, ec * ec);
    }

    /// Polvere e piccoli graffi: le macchie più piccole del raggio spariscono
    /// con una chiusura (macchie scure) o un'apertura (macchie chiare)
    /// morfologica; dove la differenza supera la soglia si prende il valore
    /// ricostruito. Le zone grandi, anche se scure o chiare, restano intatte.
    fn remove_dust(&mut self, s: f32, polarity: Polarity, k: f32) {
        let (w, h) = (self.w, self.h);
        // I granelli, spesso sfocati, sono larghi 5-25 px su un fotogramma
        // da 2600 px: la finestra deve essere più larga del granello.
        let r = radius(5.0 + 15.0 * s, k);
        let filled = match polarity {
            Polarity::Dark => min_filter(&max_filter(&self.y, w, h, r), w, h, r),
            Polarity::Bright => max_filter(&min_filter(&self.y, w, h, r), w, h, r),
        };
        let thr = 0.26 - 0.13 * s;
        let mut mask: Vec<f32> = self
            .y
            .par_iter()
            .zip(filled.par_iter())
            .map(|(&v, &f)| {
                let d = if polarity == Polarity::Dark { f - v } else { v - f };
                if d > thr { 1.0 } else { 0.0 }
            })
            .collect();
        // Il bordo delle macchie è sfumato: si allarga la maschera e la si
        // ammorbidisce per non lasciare aloni.
        let grow = (r / 2).max(1);
        mask = box_blur(&max_filter(&mask, w, h, grow), w, h, (r / 4).max(1));
        let fill_cb = box_blur(&self.cb, w, h, r);
        let fill_cr = box_blur(&self.cr, w, h, r);
        self.y.par_iter_mut().zip(filled.par_iter()).zip(mask.par_iter()).for_each(|((v, &f), &m)| {
            *v += (f - *v) * m;
        });
        self.cb.par_iter_mut().zip(fill_cb.par_iter()).zip(mask.par_iter()).for_each(|((v, &f), &m)| {
            *v += (f - *v) * m;
        });
        self.cr.par_iter_mut().zip(fill_cr.par_iter()).zip(mask.par_iter()).for_each(|((v, &f), &m)| {
            *v += (f - *v) * m;
        });
    }

    /// Maschera di contrasto sulla luminanza; sotto una piccola soglia il
    /// dettaglio non viene rinforzato, per non accentuare la grana.
    fn sharpen(&mut self, s: f32, k: f32) {
        let (w, h) = (self.w, self.h);
        let r = radius(1.0, k);
        let blur = box_blur(&box_blur(&self.y, w, h, r), w, h, r);
        let amount = 1.6 * s;
        let thr = 0.008;
        self.y.par_iter_mut().zip(blur.par_iter()).for_each(|(v, &b)| {
            let d = *v - b;
            let d = d.signum() * (d.abs() - thr).max(0.0);
            *v += amount * d;
        });
    }
}

fn to_u8(v: f32) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

// ───────────────────────────── filtri di base ─────────────────────────────

/// Applica `f` a ogni riga in parallelo, poi alle colonne (tramite trasposta).
fn separable(src: &[f32], w: usize, h: usize, f: &(dyn Fn(&[f32], &mut [f32]) + Sync)) -> Vec<f32> {
    let mut rows = vec![0f32; w * h];
    rows.par_chunks_mut(w).zip(src.par_chunks(w)).for_each(|(o, i)| f(i, o));
    let t = transpose(&rows, w, h);
    let mut cols = vec![0f32; w * h];
    cols.par_chunks_mut(h).zip(t.par_chunks(h)).for_each(|(o, i)| f(i, o));
    transpose(&cols, h, w)
}

fn transpose(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    out.par_chunks_mut(h).enumerate().for_each(|(x, col)| {
        for (y, v) in col.iter_mut().enumerate() {
            *v = src[y * w + x];
        }
    });
    out
}

/// Media mobile di raggio `r` (finestra 2r+1); ai bordi si media solo ciò che c'è.
fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    separable(src, w, h, &|i, o| box_1d(i, o, r))
}

fn box_1d(src: &[f32], out: &mut [f32], r: usize) {
    let n = src.len();
    let mut prefix = Vec::with_capacity(n + 1);
    let mut acc = 0f64;
    prefix.push(0f64);
    for &v in src {
        acc += v as f64;
        prefix.push(acc);
    }
    for (x, o) in out.iter_mut().enumerate() {
        let a = x.saturating_sub(r);
        let b = (x + r + 1).min(n);
        *o = ((prefix[b] - prefix[a]) / (b - a) as f64) as f32;
    }
}

fn min_filter(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    separable(src, w, h, &|i, o| extreme_1d(i, o, r, |a, b| a <= b))
}

fn max_filter(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    separable(src, w, h, &|i, o| extreme_1d(i, o, r, |a, b| a >= b))
}

/// Minimo o massimo a finestra mobile in O(n), con una coda di indici
/// monotona. `keep(a, b)` dice se `a` batte `b`.
fn extreme_1d(src: &[f32], out: &mut [f32], r: usize, keep: impl Fn(f32, f32) -> bool) {
    let n = src.len();
    let mut q = std::collections::VecDeque::with_capacity(2 * r + 2);
    let mut next = 0;
    for (x, o) in out.iter_mut().enumerate() {
        let hi = (x + r).min(n - 1);
        while next <= hi {
            while q.back().is_some_and(|&j: &usize| keep(src[next], src[j])) {
                q.pop_back();
            }
            q.push_back(next);
            next += 1;
        }
        while q.front().is_some_and(|&j| j + r < x) {
            q.pop_front();
        }
        *o = src[*q.front().expect("finestra non vuota")];
    }
}

/// Guided filter con l'immagine come guida (He et al.): leviga dove la
/// varianza locale è sotto `eps`, conserva i bordi dove è sopra.
fn guided(p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
    let mean = box_blur(p, w, h, r);
    let sq: Vec<f32> = p.par_iter().map(|v| v * v).collect();
    let mean_sq = box_blur(&sq, w, h, r);
    let (a, b): (Vec<f32>, Vec<f32>) = mean
        .par_iter()
        .zip(mean_sq.par_iter())
        .map(|(&m, &m2)| {
            let var = (m2 - m * m).max(0.0);
            let a = var / (var + eps);
            (a, m - a * m)
        })
        .unzip();
    let ma = box_blur(&a, w, h, r);
    let mb = box_blur(&b, w, h, r);
    p.par_iter().zip(ma.par_iter()).zip(mb.par_iter()).map(|((&v, &a), &b)| a * v + b).collect()
}

// ───────────────────────────── toni e colore ─────────────────────────────

/// Istogrammi dei tre canali, su un pixel ogni `step` per essere veloci.
fn histograms(img: &RgbImage) -> [[u64; 256]; 3] {
    let raw = img.as_raw();
    let n = raw.len() / 3;
    let step = (n / 400_000).max(1);
    let mut h = [[0u64; 256]; 3];
    for i in (0..n).step_by(step) {
        for c in 0..3 {
            h[c][raw[i * 3 + c] as usize] += 1;
        }
    }
    h
}

fn luma_histogram(img: &RgbImage) -> [u64; 256] {
    let raw = img.as_raw();
    let n = raw.len() / 3;
    let step = (n / 400_000).max(1);
    let mut h = [0u64; 256];
    for i in (0..n).step_by(step) {
        let (r, g, b) = (raw[i * 3] as u32, raw[i * 3 + 1] as u32, raw[i * 3 + 2] as u32);
        h[((r * 77 + g * 150 + b * 29) >> 8) as usize] += 1;
    }
    h
}

fn percentile(hist: &[u64; 256], q: f64) -> f32 {
    let total: u64 = hist.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let target = (total as f64 * q) as u64;
    let mut acc = 0;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc > target {
            return v as f32 / 255.0;
        }
    }
    1.0
}

/// Curve dei tre canali (0..1 → 0..1) combinate in tabelle a 256 valori.
fn tone(img: &mut RgbImage, e: &Enhance) {
    if !(e.auto_color || e.auto_levels || e.exposure != 0.0 || e.contrast != 0.0) {
        return;
    }
    let mut curves: [Box<dyn Fn(f32) -> f32>; 3] = [Box::new(|v| v), Box::new(|v| v), Box::new(|v| v)];

    if e.auto_color {
        // Ogni canale tra i suoi percentili: neutralizza le dominanti. Il
        // guadagno è limitato per non stravolgere le foto con un colore
        // davvero prevalente (tramonti, interni a luce calda).
        let hist = histograms(img);
        for (c, curve) in curves.iter_mut().enumerate() {
            let lo = percentile(&hist[c], 0.003).min(0.35);
            let hi = percentile(&hist[c], 0.997).max(0.55);
            let gain = (1.0 / (hi - lo).max(1e-3)).min(2.5);
            *curve = Box::new(move |v| (v - lo) * gain);
        }
    }

    if e.auto_levels {
        // Stessa curva sui tre canali (non cambia i colori): nero e bianco
        // dalla luminanza, poi i mezzitoni verso un valore medio naturale.
        let mut probe = img.clone();
        apply_curves(&mut probe, &curves);
        let luma = luma_histogram(&probe);
        let lo = percentile(&luma, 0.002).min(0.3);
        let hi = percentile(&luma, 0.998).max(0.6);
        let mid = ((percentile(&luma, 0.5) - lo) / (hi - lo).max(1e-3)).clamp(0.05, 0.95);
        let gamma = ((0.46f32).ln() / mid.ln()).clamp(0.67, 1.5);
        curves = curves.map(|prev| {
            Box::new(move |v: f32| {
                let x = ((prev(v) - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
                x.powf(gamma)
            }) as Box<dyn Fn(f32) -> f32>
        });
    }

    let gain = 2f32.powf(e.exposure.clamp(-1.0, 1.0));
    let c = e.contrast.clamp(-1.0, 1.0);
    curves = curves.map(|prev| {
        Box::new(move |v: f32| {
            let x = (prev(v) * gain).clamp(0.0, 1.0);
            if c >= 0.0 {
                // Curva a S (smoothstep) dosata.
                x + c * (x * x * (3.0 - 2.0 * x) - x)
            } else {
                // Verso il grigio medio.
                x + (-c) * (0.5 - x) * 0.5
            }
        }) as Box<dyn Fn(f32) -> f32>
    });
    apply_curves(img, &curves);
}

fn apply_curves(img: &mut RgbImage, curves: &[Box<dyn Fn(f32) -> f32>; 3]) {
    let mut luts = [[0u8; 256]; 3];
    for (c, lut) in luts.iter_mut().enumerate() {
        for (v, out) in lut.iter_mut().enumerate() {
            *out = to_u8(curves[c](v as f32 / 255.0));
        }
    }
    img.par_chunks_mut(3).for_each(|px| {
        for c in 0..3 {
            px[c] = luts[c][px[c] as usize];
        }
    });
}

fn saturate(img: &mut RgbImage, s: f32) {
    let k = 1.0 + s;
    img.par_chunks_mut(3).for_each(|px| {
        let [r, g, b] = [px[0] as f32, px[1] as f32, px[2] as f32];
        let y = KR * r + KG * g + KB * b;
        px[0] = (y + (r - y) * k).round().clamp(0.0, 255.0) as u8;
        px[1] = (y + (g - y) * k).round().clamp(0.0, 255.0) as u8;
        px[2] = (y + (b - y) * k).round().clamp(0.0, 255.0) as u8;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn on() -> Enhance {
        Enhance { enabled: true, ..Default::default() }
    }

    #[test]
    fn disabled_is_identity() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 30, |x, y| Rgb([x as u8 * 5, y as u8 * 7, 99])));
        let e = Enhance { enabled: false, denoise: 1.0, sharpen: 1.0, ..Default::default() };
        assert_eq!(enhance(img.clone(), &e, FilmType::None), img);
        assert_eq!(sharpen(img.clone(), &e), img);
    }

    #[test]
    fn planes_round_trip() {
        let img = RgbImage::from_fn(17, 9, |x, y| Rgb([(x * 15) as u8, (y * 28) as u8, ((x + y) * 9) as u8]));
        let back = Planes::from_rgb(&img).to_rgb();
        for (a, b) in img.pixels().zip(back.pixels()) {
            for c in 0..3 {
                assert!((a.0[c] as i32 - b.0[c] as i32).abs() <= 1, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn min_max_filters() {
        let src = [5.0, 1.0, 7.0, 3.0, 9.0, 2.0];
        let mut out = [0f32; 6];
        extreme_1d(&src, &mut out, 1, |a, b| a <= b);
        assert_eq!(out, [1.0, 1.0, 1.0, 3.0, 2.0, 2.0]);
        extreme_1d(&src, &mut out, 1, |a, b| a >= b);
        assert_eq!(out, [5.0, 7.0, 7.0, 9.0, 9.0, 9.0]);
    }

    #[test]
    fn box_blur_keeps_flat_and_mean() {
        let (w, h) = (13, 7);
        let flat = vec![0.4f32; w * h];
        assert!(box_blur(&flat, w, h, 3).iter().all(|v| (v - 0.4).abs() < 1e-5));
    }

    #[test]
    fn dust_spot_removed_on_slide() {
        // Diapositiva grigia con un granello di polvere (macchia scura 3x3);
        // larga 1300 px perché i raggi si adattano alla dimensione.
        let mut img = RgbImage::from_pixel(1300, 150, Rgb([150, 140, 130]));
        for y in 70..73 {
            for x in 100..103 {
                img.put_pixel(x, y, Rgb([20, 20, 20]));
            }
        }
        let e = Enhance { dust: 0.6, ..on() };
        let out = enhance(DynamicImage::ImageRgb8(img), &e, FilmType::Positive).into_rgb8();
        let p = out.get_pixel(101, 71);
        assert!(p.0[1] > 120, "macchia rimasta: {p:?}");
    }

    #[test]
    fn dust_keeps_large_dark_areas() {
        // Una zona scura grande (un soggetto, non polvere) non va toccata.
        let mut img = RgbImage::from_pixel(200, 150, Rgb([150, 140, 130]));
        for y in 40..110 {
            for x in 60..140 {
                img.put_pixel(x, y, Rgb([20, 20, 20]));
            }
        }
        let e = Enhance { dust: 1.0, ..on() };
        let out = enhance(DynamicImage::ImageRgb8(img), &e, FilmType::Positive).into_rgb8();
        assert!(out.get_pixel(100, 75).0[1] < 40);
    }

    #[test]
    fn denoise_reduces_noise_keeps_edge() {
        // Metà scura e metà chiara, con rumore pseudo-casuale.
        let mut seed = 12345u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            ((seed >> 16) % 31) as i32 - 15
        };
        let img = RgbImage::from_fn(120, 80, |x, _| {
            let base = if x < 60 { 60 } else { 190 };
            Rgb([0, 1, 2].map(|_| (base + rnd()).clamp(0, 255) as u8))
        });
        let stdev = |im: &RgbImage| {
            let v: Vec<f32> = (10..50).flat_map(|x| (10..70).map(move |y| (x, y))).map(|(x, y)| im.get_pixel(x, y).0[1] as f32).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|a| (a - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
        };
        let e = Enhance { denoise: 1.0, ..on() };
        let out = enhance(DynamicImage::ImageRgb8(img.clone()), &e, FilmType::None).into_rgb8();
        assert!(stdev(&out) < stdev(&img) * 0.6, "{} -> {}", stdev(&img), stdev(&out));
        // Il bordo resta netto.
        assert!(out.get_pixel(56, 40).0[1] < 100 && out.get_pixel(63, 40).0[1] > 150);
    }

    #[test]
    fn auto_color_removes_cast() {
        // Immagine con dominante rossa: dopo la correzione i canali si avvicinano.
        let img = RgbImage::from_fn(100, 100, |x, _| {
            let v = (x * 2) as u8 + 30;
            Rgb([v.saturating_add(50), v, v / 2 + 20])
        });
        let e = Enhance { auto_color: true, ..on() };
        let out = enhance(DynamicImage::ImageRgb8(img), &e, FilmType::None).into_rgb8();
        // Prima della correzione la differenza tra i canali è 95.
        let p = out.get_pixel(50, 50).0;
        let spread = p.iter().max().unwrap() - p.iter().min().unwrap();
        assert!(spread < 30, "{p:?}");
    }

    #[test]
    fn exposure_and_saturation() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(10, 10, Rgb([100, 80, 60])));
        let brighter = enhance(img.clone(), &Enhance { exposure: 0.5, ..on() }, FilmType::None).into_rgb8();
        assert!(brighter.get_pixel(0, 0).0[0] > 130);
        let gray = enhance(img, &Enhance { saturation: -1.0, ..on() }, FilmType::None).into_rgb8();
        let p = gray.get_pixel(0, 0).0;
        assert!(p[0] == p[1] && p[1] == p[2], "{p:?}");
    }

    #[test]
    fn grayscale_stays_grayscale() {
        let img = DynamicImage::ImageLuma8(image::GrayImage::from_pixel(30, 20, image::Luma([90])));
        let out = enhance(img, &Enhance { exposure: 0.3, denoise: 0.5, ..on() }, FilmType::BwNegative);
        assert!(matches!(out, DynamicImage::ImageLuma8(_)));
    }
}
