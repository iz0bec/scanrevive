// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Conversione da Bayer BGGR 8 bit a RGB.
//!
//! Disposizione:  riga pari  B G B G …
//!                riga dispari G R G R …

use image::RgbImage;

/// Mezza risoluzione: ogni blocco 2×2 diventa un pixel. Veloce, adatta
/// all'anteprima.
pub fn bggr_half(raw: &[u8], w: u32, h: u32) -> RgbImage {
    let (ow, oh) = (w / 2, h / 2);
    let w = w as usize;
    let mut out = RgbImage::new(ow, oh);
    for (y, row) in out.rows_mut().enumerate() {
        let r0 = 2 * y * w;
        let r1 = r0 + w;
        for (x, px) in row.enumerate() {
            let c = 2 * x;
            let b = raw[r0 + c];
            let g = ((raw[r0 + c + 1] as u16 + raw[r1 + c] as u16) / 2) as u8;
            let r = raw[r1 + c + 1];
            px.0 = [r, g, b];
        }
    }
    out
}

/// Risoluzione piena, interpolazione bilineare. Ai bordi le coordinate sono
/// riflesse, mantenendo la parità del pattern.
pub fn bggr_bilinear(raw: &[u8], w: u32, h: u32) -> RgbImage {
    let (wi, hi) = (w as i64, h as i64);
    let at = |x: i64, y: i64| -> u16 {
        let x = if x < 0 { -x } else if x >= wi { 2 * wi - 2 - x } else { x };
        let y = if y < 0 { -y } else if y >= hi { 2 * hi - 2 - y } else { y };
        raw[(y * wi + x) as usize] as u16
    };
    let mut out = RgbImage::new(w, h);
    for y in 0..hi {
        for x in 0..wi {
            let cross = (at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1)) / 4;
            let diag = (at(x - 1, y - 1) + at(x + 1, y - 1) + at(x - 1, y + 1) + at(x + 1, y + 1)) / 4;
            let horiz = (at(x - 1, y) + at(x + 1, y)) / 2;
            let vert = (at(x, y - 1) + at(x, y + 1)) / 2;
            let c = at(x, y);
            let (r, g, b) = match (y & 1, x & 1) {
                (0, 0) => (diag, cross, c),  // B
                (0, 1) => (vert, c, horiz),  // G su riga blu
                (1, 0) => (horiz, c, vert),  // G su riga rossa
                _ => (c, cross, diag),       // R
            };
            out.put_pixel(x as u32, y as u32, image::Rgb([r as u8, g as u8, b as u8]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mosaico di un'immagine a tinta unita (r, g, b).
    fn mosaic(w: u32, h: u32, (r, g, b): (u8, u8, u8)) -> Vec<u8> {
        (0..h)
            .flat_map(|y| {
                (0..w).map(move |x| match (y & 1, x & 1) {
                    (0, 0) => b,
                    (1, 1) => r,
                    _ => g,
                })
            })
            .collect()
    }

    #[test]
    fn flat_color_survives_both_methods() {
        let raw = mosaic(8, 6, (200, 100, 30));
        for img in [bggr_half(&raw, 8, 6), bggr_bilinear(&raw, 8, 6)] {
            for p in img.pixels() {
                assert_eq!(p.0, [200, 100, 30]);
            }
        }
    }
}
