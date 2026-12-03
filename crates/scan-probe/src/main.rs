// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! `cargo run -p scan-probe` — elenca i dispositivi USB e, per ognuno, segnala
//! gli indizi utili a capire come pilotare uno scanner:
//!
//! * interfaccia IPP-over-USB (classe 7/1/4) → quasi certamente eSCL/AirScan,
//!   pilotabile senza driver su tutte le piattaforme;
//! * classe Still Image (6/1/1) → PTP, raro negli scanner documentali;
//! * classe vendor-specific (0xFF) → protocollo proprietario: serve il driver
//!   del produttore (WIA/TWAIN/ICA) o un backend SANE esistente;
//! * classe Video (0x0e) → document camera UVC: si acquisisce come fotocamera
//!   (AVFoundation / Media Foundation / V4L2), senza driver;
//! * Vendor ID di un produttore noto di scanner.

use anyhow::Result;
use nusb::MaybeFuture;

const SCANNER_VENDORS: &[(u16, &str)] = &[
    (0x03f0, "HP"),
    (0x05a9, "OmniVision (bridge OV5xx: film/slide scanner, webcam)"),
    (0x040a, "Kodak"),
    (0x04a7, "Visioneer"),
    (0x04a9, "Canon"),
    (0x04b8, "Epson"),
    (0x04c5, "Fujitsu / PFU (ScanSnap, fi-)"),
    (0x04da, "Panasonic"),
    (0x04f9, "Brother"),
    (0x05ca, "Ricoh"),
    (0x0638, "Avision"),
    (0x07b3, "Plustek"),
    (0x0924, "Xerox"),
    (0x1083, "Canon Electronics (DR-, imageFORMULA)"),
    (0x1606, "Umax"),
    (0x0bd7, "Xerox / Fuji Xerox"),
    (0x04e8, "Samsung"),
    (0x043d, "Lexmark"),
    (0x0482, "Kyocera"),
];

fn vendor_hint(vid: u16) -> Option<&'static str> {
    SCANNER_VENDORS.iter().find(|(v, _)| *v == vid).map(|(_, n)| *n)
}

fn class_hint(class: u8, sub: u8, proto: u8) -> Option<&'static str> {
    match (class, sub, proto) {
        (0x07, 0x01, 0x04) => Some("IPP-over-USB → eSCL/AirScan probabile (driverless)"),
        (0x07, _, _) => Some("Printer class (multifunzione?)"),
        (0x06, 0x01, 0x01) => Some("Still Image / PTP"),
        (0x0e, 0x01, _) => Some("USB Video Class → document camera/webcam, acquisizione come fotocamera"),
        (0x0e, _, _) => Some("USB Video Class (streaming)"),
        (0x01, 0x01, _) => Some("Audio (microfono integrato)"),
        (0xff, _, _) => Some("vendor-specific → driver del produttore o backend SANE"),
        (0x08, _, _) => Some("Mass storage (alcuni scanner portatili salvano su SD)"),
        _ => None,
    }
}

/// `scan-probe --dump VID:PID`: descrittori completi (alternate setting,
/// endpoint, byte grezzi della configurazione). Serve a capire come un
/// dispositivo con protocollo proprietario trasmette i dati.
fn dump(target: &str) -> Result<()> {
    let (v, p) = target.split_once(':').ok_or_else(|| anyhow::anyhow!("formato atteso VID:PID"))?;
    let (vid, pid) = (u16::from_str_radix(v, 16)?, u16::from_str_radix(p, 16)?);
    let info = nusb::list_devices()
        .wait()?
        .find(|d| d.vendor_id() == vid && d.product_id() == pid)
        .ok_or_else(|| anyhow::anyhow!("dispositivo {target} non collegato"))?;
    let dev = info.open().wait()?;
    let dd = dev.device_descriptor();
    println!(
        "Dispositivo {:04x}:{:04x} USB {:x}.{:02x}  ep0 max {} B  bcdDevice {:04x}",
        vid,
        pid,
        dd.usb_version() >> 8,
        dd.usb_version() & 0xff,
        dd.max_packet_size_0(),
        dd.device_version()
    );
    for cfg in dev.configurations() {
        println!("Configurazione {}  ({} byte)", cfg.configuration_value(), cfg.as_bytes().len());
        for alt in cfg.interface_alt_settings() {
            println!(
                "  if#{} alt {}  classe {:02x}/{:02x}/{:02x}  {} endpoint",
                alt.interface_number(),
                alt.alternate_setting(),
                alt.class(),
                alt.subclass(),
                alt.protocol(),
                alt.num_endpoints()
            );
            for ep in alt.endpoints() {
                println!(
                    "    ep 0x{:02x} {:<4} {:?}  max {} B ×{}  intervallo {}",
                    ep.address(),
                    if ep.address() & 0x80 != 0 { "IN" } else { "OUT" },
                    ep.transfer_type(),
                    ep.max_packet_size(),
                    ep.packets_per_microframe(),
                    ep.interval()
                );
            }
        }
        let hex: Vec<String> = cfg.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        for chunk in hex.chunks(16) {
            println!("    {}", chunk.join(" "));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--dump") {
        return dump(args.get(2).map(String::as_str).unwrap_or(""));
    }
    let mut found_candidate = false;
    let mut count = 0;
    for dev in nusb::list_devices().wait()? {
        count += 1;
        let vid = dev.vendor_id();
        let pid = dev.product_id();
        let vendor_known = vendor_hint(vid);
        let mut hints: Vec<String> = Vec::new();
        if let Some(v) = vendor_known {
            hints.push(format!("produttore noto: {v}"));
        }
        for iface in dev.interfaces() {
            if let Some(h) = class_hint(iface.class(), iface.subclass(), iface.protocol()) {
                hints.push(format!(
                    "if#{} {:02x}/{:02x}/{:02x}: {h}",
                    iface.interface_number(),
                    iface.class(),
                    iface.subclass(),
                    iface.protocol()
                ));
            }
        }
        let candidate = vendor_known.is_some() || hints.iter().any(|h| h.contains("IPP") || h.contains("vendor") || h.contains("Video Class"));
        found_candidate |= candidate;

        println!(
            "{} {:04x}:{:04x}  {} — {}  (classe dispositivo {:02x}/{:02x}/{:02x}, bus {} )",
            if candidate { "★" } else { " " },
            vid,
            pid,
            dev.manufacturer_string().unwrap_or("?"),
            dev.product_string().unwrap_or("?"),
            dev.class(),
            dev.subclass(),
            dev.protocol(),
            dev.bus_id(),
        );
        for h in hints {
            println!("      · {h}");
        }
    }
    println!("\n{count} dispositivi USB enumerati.");
    if !found_candidate {
        println!("\nNessun candidato scanner trovato. Collega il dispositivo e rilancia.");
    }
    Ok(())
}
