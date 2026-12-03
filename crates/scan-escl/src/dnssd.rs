// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Annuncio Bonjour (DNS-SD) del servizio `_uscan._tcp`.
//!
//! Su macOS si usa l'API di sistema (`dns_sd.h`, in libSystem), registrando
//! il servizio **solo in locale** (`kDNSServiceInterfaceIndexLocalOnly`):
//! le app del Mac lo vedono, la rete no.

use std::io;

/// Registrazione attiva finché il valore esiste.
pub struct Registration {
    #[cfg(target_os = "macos")]
    sd_ref: mac::DNSServiceRef,
}

// Il riferimento è usato solo per deallocarlo, da un thread alla volta.
unsafe impl Send for Registration {}
unsafe impl Sync for Registration {}

/// Record TXT nel formato DNS: stringhe "chiave=valore" precedute dalla lunghezza.
pub fn txt_record(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in pairs {
        let entry = format!("{k}={v}");
        let bytes = &entry.as_bytes()[..entry.len().min(255)];
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void};

    pub type DNSServiceRef = *mut c_void;
    pub const LOCAL_ONLY: u32 = u32::MAX; // kDNSServiceInterfaceIndexLocalOnly ((uint32_t)-1)

    unsafe extern "C" {
        pub fn DNSServiceRegister(
            sd_ref: *mut DNSServiceRef,
            flags: u32,
            interface_index: u32,
            name: *const c_char,
            regtype: *const c_char,
            domain: *const c_char,
            host: *const c_char,
            port_be: u16,
            txt_len: u16,
            txt_record: *const c_void,
            callback: *const c_void,
            context: *mut c_void,
        ) -> i32;
        pub fn DNSServiceRefDeallocate(sd_ref: DNSServiceRef);
    }
}

impl Registration {
    #[cfg(target_os = "macos")]
    pub fn register(name: &str, service_type: &str, port: u16, txt: &[u8]) -> io::Result<Self> {
        use std::ffi::CString;
        let name = CString::new(name).map_err(io::Error::other)?;
        let regtype = CString::new(service_type).map_err(io::Error::other)?;
        let mut sd_ref: mac::DNSServiceRef = std::ptr::null_mut();
        // Callback nullo ammesso: non servono notifiche asincrone.
        let rc = unsafe {
            mac::DNSServiceRegister(
                &mut sd_ref,
                0,
                mac::LOCAL_ONLY,
                name.as_ptr(),
                regtype.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                port.to_be(),
                txt.len() as u16,
                txt.as_ptr().cast(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return Err(io::Error::other(format!("DNSServiceRegister: errore {rc}")));
        }
        Ok(Self { sd_ref })
    }

    #[cfg(not(target_os = "macos"))]
    pub fn register(_name: &str, _service_type: &str, _port: u16, _txt: &[u8]) -> io::Result<Self> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "annuncio Bonjour non ancora implementato su questo sistema"))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            mac::DNSServiceRefDeallocate(self.sd_ref)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn txt_is_length_prefixed() {
        assert_eq!(super::txt_record(&[("rs", "eSCL"), ("a", "")]), b"\x07rs=eSCL\x02a=".to_vec());
    }
}
