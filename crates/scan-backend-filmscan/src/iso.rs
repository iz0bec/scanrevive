// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Streaming isocrono tramite l'API asincrona di libusb. `rusb` non la
//! espone in forma sicura, quindi qui si usa `rusb::ffi` direttamente e
//! tutto l'unsafe resta confinato in questo modulo.
//!
//! Modello: N trasferimenti da P pacchetti sempre in coda. Le callback girano
//! sul thread che chiama [`IsoStream::next_frame`] (dentro
//! `libusb_handle_events`), quindi non servono thread aggiuntivi.

use std::collections::VecDeque;
use std::os::raw::{c_int, c_uint, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rusb::ffi::{self, constants::*};
use rusb::{GlobalContext, UsbContext};

use crate::frame::{FrameAssembler, Stats};

const NUM_TRANSFERS: usize = 8;
const PACKETS_PER_TRANSFER: usize = 32;

struct Shared {
    assembler: Mutex<FrameAssembler>,
    frames: Mutex<VecDeque<Vec<u8>>>,
    stopping: AtomicBool,
    in_flight: AtomicUsize,
    /// Primo stato di errore fatale visto da una callback (es. dispositivo scollegato).
    fatal: Mutex<Option<c_int>>,
}

pub struct IsoStream {
    ctx: *mut ffi::libusb_context,
    transfers: Vec<*mut ffi::libusb_transfer>,
    _buffers: Vec<Vec<u8>>,
    shared: Box<Shared>,
}

// I puntatori libusb sono usati da un solo thread alla volta (il proprietario).
unsafe impl Send for IsoStream {}

extern "system" fn on_transfer(t: *mut ffi::libusb_transfer) {
    // SAFETY: `user_data` punta a `Shared`, che vive (Box) finché esistono
    // trasferimenti in volo: `IsoStream::drop` attende che siano tutti tornati.
    unsafe {
        let shared = &*((*t).user_data as *const Shared);
        let status = (*t).status;
        if status == LIBUSB_TRANSFER_COMPLETED {
            let mut done = Vec::new();
            {
                let mut asm = shared.assembler.lock().unwrap();
                for i in 0..(*t).num_iso_packets as usize {
                    let d = &*(*t).iso_packet_desc.as_ptr().add(i);
                    if d.status != LIBUSB_TRANSFER_COMPLETED || d.actual_length == 0 {
                        continue;
                    }
                    let buf = ffi::libusb_get_iso_packet_buffer_simple(t, i as c_uint);
                    let data = std::slice::from_raw_parts(buf, d.actual_length as usize);
                    asm.push_packet(data, &mut done);
                }
            }
            if !done.is_empty() {
                let mut q = shared.frames.lock().unwrap();
                q.extend(done);
                // tiene solo i più recenti: chi consuma vuole immagini fresche
                while q.len() > 2 {
                    q.pop_front();
                }
            }
        } else if status != LIBUSB_TRANSFER_CANCELLED {
            shared.fatal.lock().unwrap().get_or_insert(status);
        }

        let resubmit = !shared.stopping.load(Ordering::Acquire)
            && (status == LIBUSB_TRANSFER_COMPLETED || status == LIBUSB_TRANSFER_TIMED_OUT);
        if !(resubmit && ffi::libusb_submit_transfer(t) == 0) {
            shared.in_flight.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl IsoStream {
    /// Avvia lo stream sull'endpoint `ep` di `handle`. L'interfaccia deve essere
    /// già reclamata e l'alternate setting impostato.
    pub fn start(
        handle: &rusb::DeviceHandle<GlobalContext>,
        ep: u8,
        packet_size: usize,
        frame_bytes: usize,
    ) -> rusb::Result<Self> {
        let shared = Box::new(Shared {
            assembler: Mutex::new(FrameAssembler::new(frame_bytes)),
            frames: Mutex::new(VecDeque::new()),
            stopping: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            fatal: Mutex::new(None),
        });
        let mut s = IsoStream {
            ctx: GlobalContext::default().as_raw(),
            transfers: Vec::new(),
            _buffers: Vec::new(),
            shared,
        };
        let user = &*s.shared as *const Shared as *mut c_void;
        for _ in 0..NUM_TRANSFERS {
            let mut buf = vec![0u8; packet_size * PACKETS_PER_TRANSFER];
            // SAFETY: trasferimento allocato da libusb e liberato in `drop`; il
            // buffer è posseduto da `s._buffers` e non viene mai riallocato.
            unsafe {
                let t = ffi::libusb_alloc_transfer(PACKETS_PER_TRANSFER as c_int);
                if t.is_null() {
                    return Err(rusb::Error::NoMem);
                }
                ffi::libusb_fill_iso_transfer(
                    t,
                    handle.as_raw(),
                    ep,
                    buf.as_mut_ptr(),
                    buf.len() as c_int,
                    PACKETS_PER_TRANSFER as c_int,
                    on_transfer,
                    user,
                    1000,
                );
                ffi::libusb_set_iso_packet_lengths(t, packet_size as c_uint);
                s.transfers.push(t);
                s._buffers.push(buf);
                s.shared.in_flight.fetch_add(1, Ordering::AcqRel);
                let rc = ffi::libusb_submit_transfer(t);
                if rc != 0 {
                    s.shared.in_flight.fetch_sub(1, Ordering::AcqRel);
                    return Err(rusb_error(rc));
                }
            }
        }
        Ok(s)
    }

    fn pump(&self, max: Duration) -> rusb::Result<()> {
        let tv = libc::timeval { tv_sec: max.as_secs() as _, tv_usec: max.subsec_micros() as _ };
        // SAFETY: contesto globale di libusb, valido per tutta la vita del processo.
        let rc = unsafe { ffi::libusb_handle_events_timeout_completed(self.ctx, &tv, std::ptr::null_mut()) };
        if rc != 0 && rc != LIBUSB_ERROR_INTERRUPTED {
            return Err(rusb_error(rc));
        }
        Ok(())
    }

    /// Attende il prossimo fotogramma Bayer completo.
    pub fn next_frame(&self, timeout: Duration) -> rusb::Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(f) = self.shared.frames.lock().unwrap().pop_front() {
                return Ok(f);
            }
            if let Some(code) = *self.shared.fatal.lock().unwrap() {
                return Err(if code == LIBUSB_TRANSFER_NO_DEVICE { rusb::Error::NoDevice } else { rusb::Error::Io });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(rusb::Error::Timeout);
            }
            self.pump(left.min(Duration::from_millis(100)))?;
        }
    }

    pub fn stats(&self) -> Stats {
        self.shared.assembler.lock().unwrap().stats
    }
}

impl Drop for IsoStream {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        // SAFETY: si annullano i trasferimenti e si attende il ritorno delle
        // callback prima di liberarli insieme a buffer e `Shared`.
        unsafe {
            for &t in &self.transfers {
                ffi::libusb_cancel_transfer(t);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.shared.in_flight.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
            let _ = self.pump(Duration::from_millis(50));
        }
        if self.shared.in_flight.load(Ordering::Acquire) > 0 {
            // Liberare ora sarebbe un use-after-free: meglio perdere la memoria.
            std::mem::forget(std::mem::take(&mut self._buffers));
            std::mem::forget(std::mem::replace(
                &mut self.shared,
                Box::new(Shared {
                    assembler: Mutex::new(FrameAssembler::new(0)),
                    frames: Mutex::new(VecDeque::new()),
                    stopping: AtomicBool::new(true),
                    in_flight: AtomicUsize::new(0),
                    fatal: Mutex::new(None),
                }),
            ));
            return;
        }
        unsafe {
            for &t in &self.transfers {
                ffi::libusb_free_transfer(t);
            }
        }
    }
}

fn rusb_error(code: c_int) -> rusb::Error {
    match code {
        LIBUSB_ERROR_IO => rusb::Error::Io,
        LIBUSB_ERROR_INVALID_PARAM => rusb::Error::InvalidParam,
        LIBUSB_ERROR_ACCESS => rusb::Error::Access,
        LIBUSB_ERROR_NO_DEVICE => rusb::Error::NoDevice,
        LIBUSB_ERROR_NOT_FOUND => rusb::Error::NotFound,
        LIBUSB_ERROR_BUSY => rusb::Error::Busy,
        LIBUSB_ERROR_TIMEOUT => rusb::Error::Timeout,
        LIBUSB_ERROR_OVERFLOW => rusb::Error::Overflow,
        LIBUSB_ERROR_PIPE => rusb::Error::Pipe,
        LIBUSB_ERROR_NO_MEM => rusb::Error::NoMem,
        LIBUSB_ERROR_NOT_SUPPORTED => rusb::Error::NotSupported,
        _ => rusb::Error::Other,
    }
}
