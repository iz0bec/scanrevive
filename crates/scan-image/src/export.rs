// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Salvataggio delle immagini in TIFF, JPEG o PNG, con la risoluzione (dpi)
//! scritta nei metadati: così stampa e fotoritocco conoscono le dimensioni
//! fisiche reali (per esempio una diapositiva a 1829 dpi misura 36 mm).

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use image::DynamicImage;
use image::codecs::jpeg::{JpegEncoder, PixelDensity};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    /// Senza perdita, compressione LZW: per l'archivio.
    Tiff,
    /// Compatto, qualità 95.
    Jpeg,
    /// Senza perdita, più compatto del TIFF sulle foto.
    Png,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Tiff => "tif",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Png => "png",
        }
    }
}

#[derive(Debug)]
pub struct ExportError(pub String);

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExportError {}

fn e(x: impl std::fmt::Display) -> ExportError {
    ExportError(x.to_string())
}

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Tiff => "image/tiff",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Png => "image/png",
        }
    }
}

pub fn save(img: &DynamicImage, dpi: u32, format: ImageFormat, path: &Path) -> Result<(), ExportError> {
    std::fs::write(path, encode(img, dpi, format)?).map_err(e)
}

/// Codifica in memoria, con i dpi nei metadati.
pub fn encode(img: &DynamicImage, dpi: u32, format: ImageFormat) -> Result<Vec<u8>, ExportError> {
    let mut w = Cursor::new(Vec::new());
    let gray = matches!(img, DynamicImage::ImageLuma8(_));
    match format {
        ImageFormat::Jpeg => {
            let mut enc = JpegEncoder::new_with_quality(&mut w, 95);
            enc.set_pixel_density(PixelDensity::dpi(dpi.min(u16::MAX as u32) as u16));
            if gray {
                enc.encode_image(&img.to_luma8()).map_err(e)?;
            } else {
                enc.encode_image(&img.to_rgb8()).map_err(e)?;
            }
        }
        ImageFormat::Png => {
            let mut enc = png::Encoder::new(&mut w, img.width(), img.height());
            enc.set_color(if gray { png::ColorType::Grayscale } else { png::ColorType::Rgb });
            enc.set_depth(png::BitDepth::Eight);
            // PNG esprime la densità in pixel per metro.
            let ppm = (dpi as f64 / 0.0254).round() as u32;
            enc.set_pixel_dims(Some(png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter }));
            let mut writer = enc.write_header().map_err(e)?;
            if gray {
                writer.write_image_data(img.to_luma8().as_raw()).map_err(e)?;
            } else {
                writer.write_image_data(img.to_rgb8().as_raw()).map_err(e)?;
            }
            writer.finish().map_err(e)?;
        }
        ImageFormat::Tiff => {
            use tiff::encoder::{Compression, Predictor, Rational, TiffEncoder, colortype};
            use tiff::tags::ResolutionUnit;
            let mut enc = TiffEncoder::new(&mut w)
                .map_err(e)?
                .with_compression(Compression::Lzw)
                .with_predictor(Predictor::Horizontal);
            let res = Rational { n: dpi, d: 1 };
            if gray {
                let mut im = enc.new_image::<colortype::Gray8>(img.width(), img.height()).map_err(e)?;
                im.resolution(ResolutionUnit::Inch, res);
                im.write_data(img.to_luma8().as_raw()).map_err(e)?;
            } else {
                let mut im = enc.new_image::<colortype::RGB8>(img.width(), img.height()).map_err(e)?;
                im.resolution(ResolutionUnit::Inch, res);
                im.write_data(img.to_rgb8().as_raw()).map_err(e)?;
            }
        }
    }
    w.flush().map_err(e)?;
    Ok(w.into_inner())
}

/// Primo nome libero del tipo `base_001.ext`, `base_002.ext`, … in `dir`.
pub fn next_free_path(dir: &Path, base: &str, start: usize, format: ImageFormat) -> (PathBuf, usize) {
    let mut n = start.max(1);
    loop {
        let p = dir.join(format!("{base}_{n:03}.{}", format.extension()));
        if !p.exists() {
            return (p, n);
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("scan-image-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_all_formats_with_dpi() {
        let dir = tmpdir("fmt");
        let img = DynamicImage::ImageRgb8(RgbImage::from_fn(64, 40, |x, y| Rgb([x as u8 * 4, y as u8 * 6, 128])));
        for f in [ImageFormat::Tiff, ImageFormat::Jpeg, ImageFormat::Png] {
            let p = dir.join(format!("t.{}", f.extension()));
            save(&img, 1829, f, &p).unwrap();
            let back = image::open(&p).unwrap();
            assert_eq!((back.width(), back.height()), (64, 40), "{f:?}");
        }
        // dpi nei metadati
        let tif = std::fs::read(dir.join("t.tif")).unwrap();
        let mut dec = tiff::decoder::Decoder::new(std::io::Cursor::new(tif)).unwrap();
        let xres = dec.get_tag(tiff::tags::Tag::XResolution).unwrap();
        assert!(format!("{xres:?}").contains("1829"), "{xres:?}");
        let png = std::fs::read(dir.join("t.png")).unwrap();
        let info = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let dims = info.info().pixel_dims.unwrap();
        assert_eq!(dims.xppu, (1829.0f64 / 0.0254).round() as u32);
        let jpg = std::fs::read(dir.join("t.jpg")).unwrap();
        // JFIF: unità 1 (dpi) seguita da Xdensity 1829 = 0x0725
        assert!(jpg.windows(5).any(|w| w == [1, 0x07, 0x25, 0x07, 0x25]));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn never_overwrites() {
        let dir = tmpdir("names");
        std::fs::write(dir.join("Foto_001.jpg"), b"x").unwrap();
        let (p, n) = next_free_path(&dir, "Foto", 1, ImageFormat::Jpeg);
        assert_eq!(n, 2);
        assert!(p.ends_with("Foto_002.jpg"));
        std::fs::remove_dir_all(dir).ok();
    }
}
