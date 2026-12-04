// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Diagnostica: luminanza di un pixel e del suo intorno.
//! `cargo run -p scan-image --example probe -- img.jpg x y [r]`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let img = image::open(&a[1]).unwrap().into_luma8();
    let (cx, cy): (i64, i64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let r: i64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(8);
    for y in (cy - r)..=(cy + r) {
        let row: Vec<String> = ((cx - r)..=(cx + r))
            .map(|x| format!("{:3}", img.get_pixel(x as u32, y as u32).0[0]))
            .collect();
        println!("{}", row.join(" "));
    }
}
