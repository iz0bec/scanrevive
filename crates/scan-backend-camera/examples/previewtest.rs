// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Prova l'anteprima di una fotocamera: `cargo run --example previewtest -- <id>`
use scan_core::CancelToken;
fn main() {
    let id = std::env::args().nth(1).expect("id fotocamera");
    let cancel = CancelToken::default();
    let mut n = 0;
    let r = scan_backend_camera::run_preview(&id, (1600, 1200), &cancel, &mut |f| {
        println!("fotogramma {}x{} luma {:.0}", f.image.width(), f.image.height(), f.luma);
        n += 1;
        n < std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(3)
    });
    println!("risultato: {r:?}");
}
