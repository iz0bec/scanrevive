// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! `cargo run -p scan-image --example process -- in.png out.jpg [none|positive|color|bw] [rot] [dpi_in] [dpi_out]`
//! Con `SCAN_ENHANCE=auto` applica anche i miglioramenti automatici.
use scan_image::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = image::open(&a[1]).unwrap();
    let film = match a.get(3).map(String::as_str) {
        Some("positive") => FilmType::Positive,
        Some("color") => FilmType::ColorNegative,
        Some("bw") => FilmType::BwNegative,
        _ => FilmType::None,
    };
    let rotate = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let dpi_in = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1829);
    let target = a.get(6).and_then(|s| s.parse().ok());
    println!("ritaglio rilevato: {:?}", detect_frame(&img));
    let enhance = if std::env::var("SCAN_ENHANCE").is_ok_and(|v| v == "auto") { Enhance::auto(film) } else { Enhance::default() };
    let t = std::time::Instant::now();
    let p = Processing { film, orientation: Orientation { rotate, mirror: false }, auto_crop: true, target_dpi: target, crop: None, enhance };
    let (out, dpi) = process(img, dpi_in, &p);
    println!("{}x{} @ {dpi} dpi in {:.2}s", out.width(), out.height(), t.elapsed().as_secs_f32());
    out.to_rgb8().save(&a[2]).unwrap();
}
