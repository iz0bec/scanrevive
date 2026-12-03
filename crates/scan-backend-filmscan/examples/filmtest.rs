// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Diagnostica dello scanner per diapositive:
//! `cargo run -p scan-backend-filmscan --example filmtest -- out.png`
use std::time::{Duration, Instant};
use scan_backend_filmscan::{FilmSession, debayer, ov534::{HEIGHT, WIDTH}, raw_mean};

fn main() {
    let out = std::env::args().nth(1).unwrap_or("film.png".into());
    let t0 = Instant::now();
    let s = match FilmSession::open() {
        Ok(s) => s,
        Err(e) => { eprintln!("apertura fallita: {e}"); std::process::exit(1) }
    };
    println!("sensore 0x{:04x}, pacchetto iso {} B, init in {:.2}s", s.sensor_id, s.packet_size, t0.elapsed().as_secs_f32());
    let t1 = Instant::now();
    let mut last = None;
    for i in 0..12 {
        match s.next_raw(Duration::from_secs(4)) {
            Ok(raw) => {
                println!("frame {i:2}  t={:5.2}s  media={:6.1}  {:?}", t1.elapsed().as_secs_f32(), raw_mean(&raw), s.stats());
                last = Some(raw);
            }
            Err(e) => { println!("frame {i:2}  errore: {e}   {:?}", s.stats()); break; }
        }
    }
    drop(s);
    if let Some(raw) = last {
        let img = debayer::bggr_bilinear(&raw, WIDTH, HEIGHT);
        img.save(&out).unwrap();
        std::fs::write(format!("{out}.raw"), &raw).unwrap();
        println!("salvato {out} (+ .raw)");
    }
}
