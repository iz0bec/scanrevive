// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Server eSCL ("AirScan") locale.
//!
//! macOS (Acquisizione Immagine, Anteprima, Stampanti e Scanner) riconosce da
//! solo gli scanner eSCL annunciati via Bonjour come `_uscan._tcp`. Questo
//! crate espone uno scanner dell'app in quel modo, senza driver di sistema né
//! firma Apple: il server ascolta solo su 127.0.0.1 e l'annuncio è solo locale,
//! quindi lo scanner non è visibile né usabile da altri computer.
//!
//! Protocollo: Mopria eSCL 2.x — `ScannerCapabilities`, `ScannerStatus`,
//! `POST ScanJobs`, `GET ScanJobs/{id}/NextDocument`, `DELETE ScanJobs/{id}`.

mod dnssd;
mod xml;

use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use image::DynamicImage;
pub use scan_core::ColorMode;
pub use scan_image::export::ImageFormat;
use tiny_http::{Header, Method, Request, Response};

/// Descrizione dello scanner esposto. Letta a ogni richiesta, quindi può
/// cambiare (per esempio l'area cambia con la rotazione impostata nell'app).
#[derive(Debug, Clone)]
pub struct ScannerInfo {
    /// Nome mostrato da macOS.
    pub name: String,
    pub make_and_model: String,
    pub manufacturer: String,
    /// Identificatore stabile (formato UUID).
    pub uuid: String,
    /// Dimensioni dell'immagine finale, in pollici (larghezza, altezza).
    pub area_inches: (f64, f64),
    /// Risoluzioni offerte, in dpi.
    pub resolutions: Vec<u32>,
}

/// Chi esegue davvero la scansione: l'app.
pub trait ScanProvider: Send + Sync + 'static {
    fn info(&self) -> ScannerInfo;
    /// Restituisce l'immagine dell'intera area dichiarata in `info()`, già
    /// elaborata (pellicola, orientamento), e i suoi dpi. Le proporzioni
    /// devono essere quelle dell'area. Regione e risoluzione le applica il server.
    fn scan(&self, color: ColorMode) -> Result<(DynamicImage, u32), String>;
}

/// Regione da acquisire, normalizzata (0..1) rispetto all'area dello scanner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobRequest {
    pub dpi: u32,
    /// Dimensioni richieste in pollici (larghezza, altezza): l'immagine
    /// consegnata misura esattamente queste × dpi.
    pub size_inches: (f64, f64),
    pub color: ColorMode,
    pub region: Option<Region>,
    pub format: ImageFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobState {
    Pending,
    Processing,
    Completed,
    Canceled,
    Aborted,
}

struct Job {
    id: String,
    created: Instant,
    state: JobState,
    req: JobRequest,
}

struct Shared {
    provider: Arc<dyn ScanProvider>,
    jobs: Mutex<Vec<Job>>,
    /// Una scansione alla volta.
    scanning: Mutex<()>,
}

/// Server attivo. Smette di rispondere e ritira l'annuncio quando viene distrutto.
pub struct EsclServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    _registration: Option<dnssd::Registration>,
    port: u16,
}

impl EsclServer {
    /// Avvia il server e lo annuncia a macOS.
    pub fn start(provider: Arc<dyn ScanProvider>) -> io::Result<Self> {
        Self::start_inner(provider, true)
    }

    /// Solo il server HTTP, senza annuncio (per i test).
    pub fn start_unannounced(provider: Arc<dyn ScanProvider>) -> io::Result<Self> {
        Self::start_inner(provider, false)
    }

    fn start_inner(provider: Arc<dyn ScanProvider>, announce: bool) -> io::Result<Self> {
        let server = tiny_http::Server::http("127.0.0.1:0").map_err(io::Error::other)?;
        let port = server.server_addr().to_ip().map(|a| a.port()).ok_or_else(|| io::Error::other("porta"))?;
        let info = provider.info();
        let registration = if announce {
            let formats = "image/jpeg,image/png";
            let txt = dnssd::txt_record(&[
                ("txtvers", "1"),
                ("ty", &info.make_and_model),
                ("rs", "eSCL"),
                ("uuid", &info.uuid),
                ("pdl", formats),
                ("cs", "color,grayscale"),
                ("is", "platen"),
                ("duplex", "F"),
                ("vers", "2.63"),
                ("representation", ""),
                ("note", ""),
            ]);
            Some(dnssd::Registration::register(&info.name, "_uscan._tcp", port, &txt)?)
        } else {
            None
        };

        let shared = Arc::new(Shared { provider, jobs: Mutex::new(Vec::new()), scanning: Mutex::new(()) });
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new().name("escl".into()).spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                match server.recv_timeout(Duration::from_millis(300)) {
                    Ok(Some(req)) => {
                        let sh = shared.clone();
                        std::thread::spawn(move || handle(&sh, req));
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        })?;
        Ok(Self { stop, thread: Some(thread), _registration: registration, port })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for EsclServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// UUID stabile (formato 8-4-4-4-12) derivato da un testo, per esempio l'id del dispositivo.
pub fn stable_uuid(seed: &str) -> String {
    // FNV-1a a 128 bit ottenuto da due hash a 64 bit con semi diversi.
    let h = |init: u64| {
        seed.bytes().fold(init, |acc, b| (acc ^ b as u64).wrapping_mul(0x0100_0000_01b3))
    };
    let (a, b) = (h(0xcbf2_9ce4_8422_2325), h(0x6c62_272e_07bb_0142));
    let hex = format!("{a:016x}{b:016x}");
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn new_job_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    stable_uuid(&format!("{t}-{}", N.fetch_add(1, Ordering::Relaxed)))
}

// ───────────────────────────── HTTP ─────────────────────────────

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("intestazione valida")
}

fn xml_response(body: String) -> Response<io::Cursor<Vec<u8>>> {
    Response::from_data(body.into_bytes()).with_header(header("Content-Type", "text/xml; charset=utf-8"))
}

fn status_only(code: u16) -> Response<io::Cursor<Vec<u8>>> {
    Response::from_data(Vec::new()).with_status_code(code)
}

fn handle(sh: &Shared, mut req: Request) {
    let path = req.url().split('?').next().unwrap_or("").trim_end_matches('/').to_string();
    let method = req.method().clone();
    let resp = match (&method, path.as_str()) {
        (Method::Get, "/eSCL/ScannerCapabilities") => xml_response(xml::capabilities(&sh.provider.info())),
        (Method::Get, "/eSCL/ScannerStatus") => {
            let scanning = sh.scanning.try_lock().is_err();
            xml_response(xml::status(scanning, &job_infos(sh)))
        }
        (Method::Post, "/eSCL/ScanJobs") => {
            let mut body = String::new();
            let _ = req.as_reader().take(1 << 20).read_to_string(&mut body);
            let info = sh.provider.info();
            let job_req = xml::parse_scan_settings(&body, info.area_inches);
            if std::env::var_os("SCAN_ESCL_DEBUG").is_some() {
                eprintln!("[escl] ScanSettings: {body}");
            }
            eprintln!("[escl] lavoro: {job_req:?}");
            let id = new_job_id();
            let host = req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Host"))
                .map(|h| h.value.to_string())
                .unwrap_or_else(|| "localhost".into());
            {
                let mut jobs = sh.jobs.lock().unwrap();
                jobs.push(Job { id: id.clone(), created: Instant::now(), state: JobState::Pending, req: job_req });
                let excess = jobs.len().saturating_sub(10);
                jobs.drain(..excess);
            }
            status_only(201).with_header(header("Location", &format!("http://{host}/eSCL/ScanJobs/{id}")))
        }
        (Method::Get, p) if p.starts_with("/eSCL/ScanJobs/") && p.ends_with("/NextDocument") => {
            let id = p.trim_start_matches("/eSCL/ScanJobs/").trim_end_matches("/NextDocument");
            next_document(sh, id)
        }
        (Method::Delete, p) if p.starts_with("/eSCL/ScanJobs/") => {
            let id = p.trim_start_matches("/eSCL/ScanJobs/");
            let mut jobs = sh.jobs.lock().unwrap();
            match jobs.iter_mut().find(|j| j.id == id) {
                Some(j) => {
                    if j.state != JobState::Completed {
                        j.state = JobState::Canceled;
                    }
                    status_only(200)
                }
                None => status_only(404),
            }
        }
        _ => status_only(404),
    };
    let _ = req.respond(resp);
}

fn next_document(sh: &Shared, id: &str) -> Response<io::Cursor<Vec<u8>>> {
    let job_req = {
        let mut jobs = sh.jobs.lock().unwrap();
        let Some(job) = jobs.iter_mut().find(|j| j.id == id) else { return status_only(404) };
        // Una pagina per lavoro: alla seconda richiesta il lavoro è finito.
        if job.state != JobState::Pending {
            return status_only(404);
        }
        job.state = JobState::Processing;
        job.req.clone()
    };
    let _guard = sh.scanning.lock().unwrap();
    let result = sh.provider.scan(job_req.color).and_then(|(img, _dpi)| render(img, &job_req));
    let mut jobs = sh.jobs.lock().unwrap();
    let job = jobs.iter_mut().find(|j| j.id == id);
    match result {
        Ok(bytes) => {
            if let Some(j) = job {
                j.state = JobState::Completed;
            }
            Response::from_data(bytes).with_header(header("Content-Type", job_req.format.mime()))
        }
        Err(e) => {
            eprintln!("[escl] scansione fallita: {e}");
            if let Some(j) = job {
                j.state = JobState::Aborted;
            }
            status_only(500)
        }
    }
}

/// Regione, risoluzione e formato richiesti. Il risultato ha esattamente i
/// pixel attesi dal client (regione × dpi): macOS li dà per scontati.
fn render(img: DynamicImage, req: &JobRequest) -> Result<Vec<u8>, String> {
    let img = match req.region {
        Some(r) => scan_image::crop_normalized(&img, r.x, r.y, r.w, r.h),
        None => img,
    };
    let dpi = req.dpi.max(1);
    let want = (
        ((req.size_inches.0 * dpi as f64).round() as u32).max(1),
        ((req.size_inches.1 * dpi as f64).round() as u32).max(1),
    );
    let img = if (img.width(), img.height()) == want {
        img
    } else {
        img.resize_exact(want.0, want.1, image::imageops::FilterType::Lanczos3)
    };
    let img = match req.color {
        ColorMode::Color => img,
        _ => DynamicImage::ImageLuma8(img.to_luma8()),
    };
    scan_image::export::encode(&img, dpi, req.format).map_err(|e| e.to_string())
}

fn job_infos(sh: &Shared) -> Vec<xml::JobInfo> {
    sh.jobs
        .lock()
        .unwrap()
        .iter()
        .map(|j| xml::JobInfo {
            id: j.id.clone(),
            age_secs: j.created.elapsed().as_secs(),
            state: match j.state {
                JobState::Pending | JobState::Processing => "Processing",
                JobState::Completed => "Completed",
                JobState::Canceled => "Canceled",
                JobState::Aborted => "Aborted",
            },
            reason: match j.state {
                JobState::Pending | JobState::Processing => "JobScanning",
                JobState::Completed => "JobCompletedSuccessfully",
                JobState::Canceled => "JobCanceledByUser",
                JobState::Aborted => "AbortedBySystem",
            },
            completed: (j.state == JobState::Completed) as u32,
            to_transfer: matches!(j.state, JobState::Pending | JobState::Processing) as u32,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;

    struct Fake;
    impl ScanProvider for Fake {
        fn info(&self) -> ScannerInfo {
            ScannerInfo {
                name: "Prova".into(),
                make_and_model: "Prova eSCL".into(),
                manufacturer: "Prova".into(),
                uuid: stable_uuid("prova"),
                area_inches: (2.0, 1.0),
                resolutions: vec![300, 600],
            }
        }
        fn scan(&self, _: ColorMode) -> Result<(DynamicImage, u32), String> {
            Ok((DynamicImage::ImageRgb8(image::RgbImage::new(1200, 600)), 600))
        }
    }

    /// Richiesta HTTP minima: restituisce (codice, intestazioni, corpo).
    fn http(port: u16, method: &str, path: &str, body: &str) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut r = BufReader::new(s);
        let mut status = String::new();
        r.read_line(&mut status).unwrap();
        let code = status.split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut headers = String::new();
        loop {
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            if l.trim().is_empty() {
                break;
            }
            headers.push_str(&l);
        }
        let mut data = Vec::new();
        r.read_to_end(&mut data).unwrap();
        (code, headers, data)
    }

    #[test]
    fn full_scan_job() {
        let srv = EsclServer::start_unannounced(Arc::new(Fake)).unwrap();
        let port = srv.port();
        let (code, _, caps) = http(port, "GET", "/eSCL/ScannerCapabilities", "");
        assert_eq!(code, 200);
        let caps = String::from_utf8(caps).unwrap();
        assert!(caps.contains("<scan:MaxWidth>600</scan:MaxWidth>"), "{caps}");

        // metà sinistra dell'area, a 300 dpi, in grigio
        let settings = r#"<?xml version="1.0"?><scan:ScanSettings xmlns:scan="x" xmlns:pwg="y">
            <pwg:ScanRegions><pwg:ScanRegion><pwg:ContentRegionUnits>escl:ThreeHundredthsOfInches</pwg:ContentRegionUnits>
            <pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset><pwg:Width>300</pwg:Width><pwg:Height>300</pwg:Height>
            </pwg:ScanRegion></pwg:ScanRegions><scan:ColorMode>Grayscale8</scan:ColorMode>
            <scan:XResolution>300</scan:XResolution><scan:YResolution>300</scan:YResolution>
            <pwg:DocumentFormat>image/png</pwg:DocumentFormat></scan:ScanSettings>"#;
        let (code, headers, _) = http(port, "POST", "/eSCL/ScanJobs", settings);
        assert_eq!(code, 201);
        let location = headers.lines().find(|l| l.to_lowercase().starts_with("location:")).unwrap();
        let job_path = location.split_once(&format!(":{port}")).unwrap().1.trim().to_string();

        let (code, _, data) = http(port, "GET", &format!("{job_path}/NextDocument"), "");
        assert_eq!(code, 200);
        let img = image::load_from_memory(&data).unwrap();
        // 600 px a 600 dpi = 1 pollice → 300 px a 300 dpi
        assert_eq!((img.width(), img.height()), (300, 300));
        assert!(matches!(img, DynamicImage::ImageLuma8(_)));

        let (code, _, _) = http(port, "GET", &format!("{job_path}/NextDocument"), "");
        assert_eq!(code, 404, "una sola pagina per lavoro");
        let (_, _, status) = http(port, "GET", "/eSCL/ScannerStatus", "");
        assert!(String::from_utf8(status).unwrap().contains("JobCompletedSuccessfully"));
    }

    #[test]
    fn uuid_format() {
        let u = stable_uuid("usb:05a9:1550");
        assert_eq!(u.len(), 36);
        assert_eq!(u, stable_uuid("usb:05a9:1550"));
        assert_ne!(u, stable_uuid("altro"));
    }
}
