// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Bridge OmniVision OV534 e sensore OV5621.
//!
//! Protocollo e sequenze di inizializzazione portati dal driver Linux
//! `drivers/media/usb/gspca/ov534_9.c` (GPL-2.0-or-later):
//!   Copyright (C) 2009-2011 Jean-Francois Moine
//!   Copyright (C) 2008 Antonio Ospite
//!   Copyright (C) 2008 Jim Paris (reverse engineering del protocollo USB)
//! Qui ridistribuiti sotto GPL-3.0-or-later, come consente la clausola
//! "or later".

use std::thread::sleep;
use std::time::Duration;

use rusb::{Direction, GlobalContext, Recipient, RequestType, request_type};

pub const VID: u16 = 0x05a9;
pub const PID: u16 = 0x1550;
pub const INTERFACE: u8 = 0;
/// Alternate setting con l'endpoint isocrono a banda piena.
pub const ALT_STREAMING: u8 = 1;
pub const EP_VIDEO: u8 = 0x81;

/// Formato prodotto dall'OV5621 con questa inizializzazione: Bayer BGGR 8 bit.
pub const WIDTH: u32 = 2592;
pub const HEIGHT: u32 = 1680;
pub const FRAME_BYTES: usize = (WIDTH * HEIGHT) as usize;

const TIMEOUT: Duration = Duration::from_millis(500);

// Registri del bridge per l'accesso SCCB (I²C OmniVision) al sensore.
const REG_ADDRESS: u16 = 0xf1;
const REG_SUBADDR: u16 = 0xf2;
const REG_WRITE: u16 = 0xf3;
const REG_READ: u16 = 0xf4;
const REG_OPERATION: u16 = 0xf5;
const REG_STATUS: u16 = 0xf6;
const OP_WRITE_3: u8 = 0x37;
const OP_WRITE_2: u8 = 0x33;
const OP_READ_2: u8 = 0xf9;

const SENSOR_ADDR: u8 = 0x60;

/// Registri del bridge per l'OV562x (ov534_9.c: `ov562x_init`).
const OV562X_BRIDGE_INIT: [[u8; 2]; 13] = [
    [0x88, 0x20], [0x89, 0x0a], [0x8a, 0x90], [0x8b, 0x06], [0x8c, 0x01], [0x8d, 0x10],
    [0x1c, 0x00], [0x1d, 0x48], [0x1d, 0x00], [0x1d, 0xff], [0x1c, 0x0a], [0x1d, 0x2e],
    [0x1d, 0x1e],
];

/// Registri del sensore OV5621 (ov534_9.c: `ov562x_init_2`).
const OV562X_SENSOR_INIT: [[u8; 2]; 99] = [
    [0x12, 0x80], [0x11, 0x41], [0x13, 0x00], [0x10, 0x1e], [0x3b, 0x07], [0x5b, 0x40],
    [0x39, 0x07], [0x53, 0x02], [0x54, 0x60], [0x04, 0x20], [0x27, 0x04], [0x3d, 0x40],
    [0x36, 0x00], [0xc5, 0x04], [0x4e, 0x00], [0x4f, 0x93], [0x50, 0x7b], [0xca, 0x0c],
    [0xcb, 0x0f], [0x39, 0x07], [0x4a, 0x10], [0x3e, 0x0a], [0x3d, 0x00], [0x0c, 0x38],
    [0x38, 0x90], [0x46, 0x30], [0x4f, 0x93], [0x50, 0x7b], [0xab, 0x00], [0xca, 0x0c],
    [0xcb, 0x0f], [0x37, 0x02], [0x44, 0x48], [0x8d, 0x44], [0x2a, 0x00], [0x2b, 0x00],
    [0x32, 0x00], [0x38, 0x90], [0x53, 0x02], [0x54, 0x60], [0x12, 0x00], [0x17, 0x12],
    [0x18, 0xb4], [0x19, 0x0c], [0x1a, 0xf4], [0x03, 0x4a], [0x89, 0x20], [0x83, 0x80],
    [0xb7, 0x9d], [0xb6, 0x11], [0xb5, 0x55], [0xb4, 0x00], [0xa9, 0xf0], [0xa8, 0x0a],
    [0xb8, 0xf0], [0xb9, 0xf0], [0xba, 0xf0], [0x81, 0x07], [0x63, 0x44], [0x13, 0xc7],
    [0x14, 0x60], [0x33, 0x75], [0x2c, 0x00], [0x09, 0x00], [0x35, 0x30], [0x27, 0x04],
    [0x3c, 0x07], [0x3a, 0x0a], [0x3b, 0x07], [0x01, 0x40], [0x02, 0x40], [0x16, 0x40],
    [0x52, 0xb0], [0x51, 0x83], [0x21, 0xbb], [0x22, 0x10], [0x23, 0x03], [0x35, 0x38],
    [0x20, 0x90], [0x28, 0x30], [0x73, 0xe1], [0x6c, 0x00], [0x6d, 0x80], [0x6e, 0x00],
    [0x70, 0x04], [0x71, 0x00], [0x8d, 0x04], [0x64, 0x00], [0x65, 0x00], [0x66, 0x00],
    [0x67, 0x00], [0x68, 0x00], [0x69, 0x00], [0x6a, 0x00], [0x6b, 0x00], [0x71, 0x94],
    [0x74, 0x20], [0x80, 0x09], [0x85, 0xc0],
];

#[derive(Debug)]
pub enum Ov534Error {
    Usb(rusb::Error),
    Sccb(&'static str, u8),
    UnknownSensor(u16),
}

impl std::fmt::Display for Ov534Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ov534Error::Usb(e) => write!(f, "USB: {e}"),
            Ov534Error::Sccb(op, reg) => write!(f, "SCCB {op} del registro 0x{reg:02x} fallita"),
            Ov534Error::UnknownSensor(id) => write!(f, "sensore sconosciuto 0x{id:04x} (atteso OV562x)"),
        }
    }
}

impl From<rusb::Error> for Ov534Error {
    fn from(e: rusb::Error) -> Self {
        Ov534Error::Usb(e)
    }
}

pub type Result<T> = std::result::Result<T, Ov534Error>;

pub struct Ov534 {
    pub handle: rusb::DeviceHandle<GlobalContext>,
}

impl Ov534 {
    pub fn new(handle: rusb::DeviceHandle<GlobalContext>) -> Self {
        Self { handle }
    }

    pub fn reg_w(&self, reg: u16, val: u8) -> Result<()> {
        let rt = request_type(Direction::Out, RequestType::Vendor, Recipient::Device);
        self.handle.write_control(rt, 0x01, 0x00, reg, &[val], TIMEOUT)?;
        Ok(())
    }

    pub fn reg_r(&self, reg: u16) -> Result<u8> {
        let rt = request_type(Direction::In, RequestType::Vendor, Recipient::Device);
        let mut b = [0u8; 1];
        self.handle.read_control(rt, 0x01, 0x00, reg, &mut b, TIMEOUT)?;
        Ok(b[0])
    }

    /// 0x00 = completato, 0x04 = errore/NACK, 0x03 = occupato.
    fn sccb_ok(&self) -> Result<bool> {
        for _ in 0..5 {
            sleep(Duration::from_millis(20));
            match self.reg_r(REG_STATUS)? {
                0x00 => return Ok(true),
                0x04 => return Ok(false),
                _ => {}
            }
        }
        Ok(false)
    }

    pub fn sccb_write(&self, reg: u8, val: u8) -> Result<()> {
        self.reg_w(REG_SUBADDR, reg)?;
        self.reg_w(REG_WRITE, val)?;
        self.reg_w(REG_OPERATION, OP_WRITE_3)?;
        if !self.sccb_ok()? {
            return Err(Ov534Error::Sccb("scrittura", reg));
        }
        Ok(())
    }

    pub fn sccb_read(&self, reg: u8) -> Result<u8> {
        self.reg_w(REG_SUBADDR, reg)?;
        self.reg_w(REG_OPERATION, OP_WRITE_2)?;
        if !self.sccb_ok()? {
            return Err(Ov534Error::Sccb("selezione", reg));
        }
        self.reg_w(REG_OPERATION, OP_READ_2)?;
        if !self.sccb_ok()? {
            return Err(Ov534Error::Sccb("lettura", reg));
        }
        self.reg_r(REG_READ)
    }

    fn sccb_write_array(&self, data: &[[u8; 2]]) -> Result<()> {
        for &[reg, val] in data {
            if reg == 0xff {
                self.sccb_read(val)?;
                self.sccb_write(0xff, 0x00)?;
            } else {
                self.sccb_write(reg, val)?;
            }
        }
        Ok(())
    }

    /// Reset del bridge e del sensore e inizializzazione completa
    /// (ov534_9.c `sd_init`, ramo OV562x). Alla fine lo stream è attivo.
    pub fn init(&self) -> Result<u16> {
        self.reg_w(0xe7, 0x3a)?;
        self.reg_w(0xe0, 0x08)?;
        sleep(Duration::from_millis(100));

        self.reg_w(REG_ADDRESS, SENSOR_ADDR)?;
        self.sccb_write(0x12, 0x80)?; // reset sensore
        sleep(Duration::from_millis(10));

        // La prima lettura di ciascun registro è scartata, come nel driver originale.
        self.sccb_read(0x0a)?;
        let hi = self.sccb_read(0x0a)?;
        self.sccb_read(0x0b)?;
        let lo = self.sccb_read(0x0b)?;
        let id = (hi as u16) << 8 | lo as u16;
        if id & 0xfff0 != 0x5620 {
            return Err(Ov534Error::UnknownSensor(id));
        }

        for &[reg, val] in &OV562X_BRIDGE_INIT {
            self.reg_w(reg as u16, val)?;
        }
        self.sccb_write_array(&OV562X_SENSOR_INIT)?;
        self.reg_w(0xe0, 0x00)?; // avvia il trasferimento
        Ok(id)
    }

    /// ov534_9.c `sd_stopN`.
    pub fn stop(&self) -> Result<()> {
        self.reg_w(0xe0, 0x01)?;
        self.set_led(false)?;
        self.reg_w(0xe0, 0x00)?;
        Ok(())
    }

    /// Due bit controllano il LED: 0x21 bit 7 (direzione) e 0x23 bit 7 (uscita).
    pub fn set_led(&self, on: bool) -> Result<()> {
        let d = self.reg_r(0x21)? | 0x80;
        self.reg_w(0x21, d)?;
        let o = self.reg_r(0x23)?;
        self.reg_w(0x23, if on { o | 0x80 } else { o & !0x80 })?;
        if !on {
            let d = self.reg_r(0x21)? & !0x80;
            self.reg_w(0x21, d)?;
        }
        Ok(())
    }

    /// Luminosità del sensore, -90..=90 (ov534_9.c `setbrightness`, ramo OV562x).
    pub fn set_brightness(&self, value: i8) -> Result<()> {
        let v = value.clamp(-90, 90);
        self.sccb_write(0x24, 0x76u8.wrapping_add(v as u8))?;
        self.sccb_write(0x25, 0x6au8.wrapping_add(v as u8))?;
        self.sccb_write(0x26, if v < -40 { 0x71 } else if v < 20 { 0x94 } else { 0xe6 })?;
        Ok(())
    }
}
