// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Ricostruzione dei fotogrammi dai pacchetti isocroni.
//!
//! Ogni payload (al massimo 2040 byte in isocrono) inizia con un'intestazione
//! di 12 byte in stile UVC. Un fotogramma comincia quando cambiano FID o PTS e
//! finisce con il flag EOF (logica di ov534_9.c `sd_pkt_scan`).

pub const PAYLOAD_LEN: usize = 2040;
const HEADER_LEN: usize = 12;

const FLAG_FID: u8 = 1 << 0;
const FLAG_EOF: u8 = 1 << 1;
const FLAG_PTS: u8 = 1 << 2;
const FLAG_ERR: u8 = 1 << 6;

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub payloads: u64,
    pub bad_header: u64,
    pub errors: u64,
    pub frames_ok: u64,
    /// Fotogrammi scartati perché di lunghezza diversa da quella attesa.
    pub frames_wrong_size: u64,
    pub last_wrong_size: usize,
}

pub struct FrameAssembler {
    expected: usize,
    buf: Vec<u8>,
    in_frame: bool,
    last_pts: u32,
    last_fid: u8,
    pub stats: Stats,
}

impl FrameAssembler {
    pub fn new(expected: usize) -> Self {
        Self {
            expected,
            buf: Vec::with_capacity(expected),
            in_frame: false,
            last_pts: 0,
            last_fid: 0,
            stats: Stats::default(),
        }
    }

    /// Elabora i dati di un pacchetto isocrono; restituisce gli eventuali
    /// fotogrammi completati.
    pub fn push_packet(&mut self, mut data: &[u8], out: &mut Vec<Vec<u8>>) {
        while !data.is_empty() {
            let len = data.len().min(PAYLOAD_LEN);
            self.push_payload(&data[..len], out);
            data = &data[len..];
        }
    }

    fn finish(&mut self, out: &mut Vec<Vec<u8>>) {
        if self.in_frame {
            if self.buf.len() == self.expected {
                self.stats.frames_ok += 1;
                out.push(std::mem::replace(&mut self.buf, Vec::with_capacity(self.expected)));
            } else {
                self.stats.frames_wrong_size += 1;
                self.stats.last_wrong_size = self.buf.len();
            }
        }
        self.buf.clear();
        self.in_frame = false;
    }

    fn push_payload(&mut self, p: &[u8], out: &mut Vec<Vec<u8>>) {
        self.stats.payloads += 1;
        if p.len() < HEADER_LEN || p[0] as usize != HEADER_LEN {
            self.stats.bad_header += 1;
            self.discard();
            return;
        }
        let flags = p[1];
        if flags & FLAG_ERR != 0 || flags & FLAG_PTS == 0 {
            self.stats.errors += 1;
            self.discard();
            return;
        }
        let pts = u32::from_le_bytes([p[2], p[3], p[4], p[5]]);
        let fid = flags & FLAG_FID;
        let body = &p[HEADER_LEN..];

        if pts != self.last_pts || fid != self.last_fid {
            // nuovo fotogramma: chiude il precedente, se c'era
            self.finish(out);
            self.last_pts = pts;
            self.last_fid = fid;
            self.in_frame = true;
            self.buf.extend_from_slice(body);
        } else if flags & FLAG_EOF != 0 {
            self.last_pts = 0;
            if self.in_frame {
                self.buf.extend_from_slice(body);
            }
            self.finish(out);
        } else if self.in_frame {
            self.buf.extend_from_slice(body);
        }
    }

    fn discard(&mut self) {
        self.buf.clear();
        self.in_frame = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(fid: u8, pts: u32, eof: bool, body: &[u8]) -> Vec<u8> {
        let mut p = vec![12, FLAG_PTS | fid | if eof { FLAG_EOF } else { 0 }];
        p.extend_from_slice(&pts.to_le_bytes());
        p.extend_from_slice(&[0; 6]);
        p.extend_from_slice(body);
        p
    }

    #[test]
    fn assembles_frame_across_payloads() {
        let mut a = FrameAssembler::new(10);
        let mut out = Vec::new();
        a.push_packet(&payload(0, 7, false, &[1, 2, 3, 4]), &mut out);
        a.push_packet(&payload(0, 7, false, &[5, 6, 7]), &mut out);
        a.push_packet(&payload(0, 7, true, &[8, 9, 10]), &mut out);
        assert_eq!(out, vec![vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10]]);
    }

    #[test]
    fn drops_frame_with_wrong_size() {
        let mut a = FrameAssembler::new(10);
        let mut out = Vec::new();
        a.push_packet(&payload(1, 9, false, &[1, 2]), &mut out);
        a.push_packet(&payload(1, 9, true, &[3]), &mut out);
        assert!(out.is_empty());
        assert_eq!(a.stats.frames_wrong_size, 1);
        assert_eq!(a.stats.last_wrong_size, 3);
    }

    #[test]
    fn splits_iso_packet_into_2040_byte_payloads() {
        let body = vec![0xaa; PAYLOAD_LEN - 12];
        let mut packet = payload(0, 1, false, &body);
        packet.extend(payload(0, 1, true, &[0xbb; 4]));
        let mut a = FrameAssembler::new(PAYLOAD_LEN - 12 + 4);
        let mut out = Vec::new();
        a.push_packet(&packet, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(a.stats.payloads, 2);
    }
}
