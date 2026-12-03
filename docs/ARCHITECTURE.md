# Architettura

App desktop in Rust per acquisire documenti da scanner, migliorarli e renderli
ricercabili con OCR. Piattaforme: Windows 10/11, Linux (x86_64/arm64), macOS
(Apple Silicon e Intel, universal binary).

## Il problema centrale: parlare con lo scanner

Non esiste un'API di scansione unica tra i sistemi operativi. La soluzione è un
trait unico (`scan_core::ScannerBackend`) con un'implementazione per ciascun
sottosistema; l'app interroga tutti i backend disponibili e mostra un elenco
unificato.

> **Dispositivo di riferimento:** document camera UVC `2b19:0200` (vedi
> [DEVICE.md](DEVICE.md)). Il primo backend da realizzare è quindi quello
> **Camera**. Gli altri restano previsti per gli scanner tradizionali.

| Backend | Piattaforma | Come | Crate Rust | Priorità |
|---|---|---|---|---|
| **Camera (UVC)** | tutte | AVFoundation (macOS), Media Foundation (Windows), V4L2 (Linux) | `nokhwa` oppure binding nativi (`objc2-av-foundation`, `windows`, `v4l`) | **Massima**: è il nostro dispositivo |
| **eSCL / AirScan** | tutte | HTTP + XML su rete, o su USB tramite IPP-over-USB | `reqwest`/`quick-xml`; per USB `nusb` | Alta: driverless, la maggior parte degli scanner e multifunzione recenti lo supporta |
| **ImageCaptureCore** | macOS | framework Apple, usa i driver ICA installati | `objc2-image-capture-core` | Alta su macOS |
| **WIA 2.0** | Windows | COM, driver WIA del produttore | `windows` | Alta su Windows |
| **SANE** | Linux (anche macOS via Homebrew) | `libsane`, centinaia di modelli supportati | FFI su `libsane` | Alta su Linux |
| **TWAIN** | Windows/macOS | DSM + driver TWAIN del produttore | FFI | Bassa: solo se il modello ha solo driver TWAIN (es. scanner documentali professionali con ADF avanzato) |
| **USB diretto** | tutte | protocollo proprietario reimplementato | `nusb` | Solo come ultima risorsa, se il protocollo è documentato o già reverse-engineered in SANE |

Quale backend serve per **il nostro** dispositivo lo stabilisce `scan-probe`
più la checklist in [DEVICE_CHECKLIST.md](DEVICE_CHECKLIST.md).

Regole comuni a tutti i backend:

- l'acquisizione è bloccante e gira su un thread di lavoro; gli eventi
  (`ScanEvent`) arrivano alla UI via canale, pagina per pagina (fondamentale
  con l'ADF);
- annullamento cooperativo tramite `CancelToken`;
- errori del dispositivo (inceppamento, ADF vuoto, occupato) mappati su
  `ScanError` per messaggi comprensibili all'utente;
- `MockBackend` sempre presente in debug: si sviluppa la UI senza hardware.

## Pipeline del documento

```
Acquisizione ─► Post-elaborazione ─► OCR ─► Esportazione
 (backend)       (crate scan-image)   (scan-ocr)  (scan-export)
```

Con una document camera l'acquisizione è uno **scatto da uno stream video**,
non una scansione a passate. Ne derivano requisiti specifici:

- anteprima live nell'interfaccia (circa 1080p a 30 fps), scatto alla
  risoluzione piena (4320×3240);
- attesa dell'avvio dello stream (fotogrammi neri iniziali) e
  dell'esposizione stabile;
- **scatto automatico**: quando il foglio è fermo nell'inquadratura per circa
  1 s, scatta; con un nuovo foglio, scatta di nuovo. È l'equivalente
  dell'alimentatore automatico (ADF);
- **correzione prospettica**: rileva i 4 angoli del foglio e lo raddrizza a
  rettangolo;
- uniformazione della luce: rimuove ombre e riflesso della lampada e porta lo
  sfondo carta a bianco;
- in futuro: libri aperti, con divisione in due pagine e appiattimento della
  curvatura.

1. **Post-elaborazione** (`image` + `imageproc`): rilevamento bordi e ritaglio
   automatico, raddrizzamento (deskew), rotazione automatica in base
   all'orientamento rilevato dall'OCR, rimozione pagine bianche,
   binarizzazione/miglioramento contrasto per il bianco e nero.
2. **OCR** dietro il trait `OcrEngine`:
   - **Tesseract 5** come motore principale e uguale su ogni piattaforma
     (ottimo su italiano/inglese, produce direttamente PDF con livello testo).
     In sviluppo è invocato come eseguibile; in distribuzione viene incluso nel
     bundle con i soli `.traineddata` necessari (`ita`, `eng`, opz. altri
     scaricabili dall'app).
   - Motori nativi opzionali, spesso più accurati e senza dipendenze:
     **Apple Vision** (macOS) e **Windows.Media.Ocr** (Windows).
3. **Esportazione**: PDF ricercabile multipagina (unione delle pagine con
   `lopdf`), PDF/A per archiviazione, immagini PNG/JPEG/TIFF multipagina, testo
   semplice. Nome file con modello configurabile (data, contatore).

## Struttura del workspace

```
crates/
  scan-core/          tipi e trait comuni                       ✅
  scan-backend-mock/  scanner virtuale per sviluppo e test      ✅
  scan-ocr/           trait OcrEngine + Tesseract               ✅ (base)
  scan-probe/         diagnostica USB per identificare il device ✅
  scan-backend-camera/ document camera UVC (nokhwa)            ✅ scatto singolo
  scan-backend-filmscan/ driver libusb per scanner diapositive OV534/OV5621  ✅
  scan-cli/           comando `scan`: list, capture, ocr         ✅
  scan-escl/          server eSCL locale: scanner visibile alle app di macOS  ✅ (macOS)
  scan-backend-escl/  client eSCL su rete e IPP-USB             da fare
  scan-backend-ica/   macOS ImageCaptureCore                    da fare
  scan-backend-wia/   Windows WIA 2.0                           da fare
  scan-backend-sane/  Linux SANE                                da fare
  scan-image/         ritaglio fotogramma, pellicola, orientamento, dpi  ✅ (deskew documenti: da fare)
  scan-export/        PDF multipagina, PDF/A, TIFF              da fare
app/                  applicazione Tauri 2 + Svelte 5           ✅ prima versione
vendor/               nokhwa-bindings-macos con correzione locale
```

I backend specifici di piattaforma si compilano solo dove servono
(`[target.'cfg(target_os = "...")'.dependencies]`).

## Interfaccia utente

### Tecnologia — proposta: **Tauri 2**

| Opzione | Pro | Contro |
|---|---|---|
| **Tauri 2** (Rust + webview, frontend Svelte/TypeScript) | Aspetto moderno con poco sforzo, ecosistema UI enorme, installer/firma/auto-update per tutte le piattaforme già pronti, binari piccoli (usa la webview di sistema) | Due linguaggi; resa leggermente diversa tra WebKit/WebView2 |
| Slint | Tutto Rust (+ DSL), nativo, leggero | Meno componenti pronti, stile "moderno" da costruire a mano |
| iced / egui | Tutto Rust | Look meno rifinito; egui è immediate-mode, poco adatto a un'app "pulita" per utenti finali |

Tauri 2 è la scelta consigliata: il core resta interamente in Rust (questi
crate), la UI è un sottile strato che invoca comandi Rust (`#[tauri::command]`)
e riceve eventi (`ScanEvent` → anteprima in tempo reale). Frontend: **Svelte 5 +
TypeScript + Tailwind**, icone Lucide.

### Principi UX

- **Un clic per il caso comune**: grande pulsante «Scansiona» con l'ultimo
  profilo usato; le impostazioni avanzate sono a scomparsa.
- **Profili** predefiniti e modificabili: *Documento* (300 dpi, grigio, OCR),
  *Foto* (600 dpi, colore, niente OCR), *Ricevuta*, *Archivio PDF/A*.
- **Anteprima immediata**: le pagine compaiono man mano che escono dall'ADF.
- **Modifica non distruttiva** delle pagine: ruota, ritaglia, riordina con
  trascinamento, elimina, inserisci altre pagine nel documento corrente.
- **OCR in background**: non blocca mai la UI; indicatore per pagina; testo
  selezionabile/copiabile nell'anteprima.
- **Stato del dispositivo sempre visibile**: connesso / occupato / ADF vuoto /
  errore, con messaggi chiari e azione suggerita.
- Tema chiaro/scuro automatico, scorciatoie da tastiera, trascina-e-rilascia
  del PDF risultante su Finder/Esplora risorse, interfaccia in italiano e
  inglese.

### Layout

```
┌──────────────────────────────────────────────────────────────────────┐
│  ◉ Doccamera ▾       ● pronto        Profilo: Documento ▾   ⚙       │  barra superiore
├───────────┬──────────────────────────────────────────┬───────────────┤
│ ┌───────┐ │                                          │ Sorgente      │
│ │  p.1  │ │                                          │ ◯ Piano  ◉ ADF│
│ └───────┘ │            anteprima pagina              │ ☑ Fronte/retro│
│ ┌───────┐ │              selezionata                 │ Risoluzione   │
│ │  p.2  │ │        (zoom, ritaglio, rotazione)       │ [ 300 dpi ▾ ] │
│ └───────┘ │                                          │ Colore        │
│ ┌ ─ ─ ─ ┐ │                                          │ [ Grigio  ▾ ] │
│   + pag.  │                                          │ OCR  ☑ ita+eng│
│ └ ─ ─ ─ ┘ │                                          │ ▸ Avanzate    │
├───────────┴──────────────────────────────────────────┴───────────────┤
│  ⟳ OCR pagina 2/3 ▓▓▓▓▓░░░        [ Scansiona ]   [ Salva PDF ▾ ]    │  barra azioni
└──────────────────────────────────────────────────────────────────────┘
```

Miniature a sinistra (riordinabili), anteprima al centro, pannello
impostazioni a destra (chiudibile), azioni principali sempre in basso a destra.

## Distribuzione

- macOS: `.dmg` universal (aarch64 + x86_64), firmato e notarizzato (serve un
  Apple Developer ID). Permesso d'uso dello scanner dichiarato in `Info.plist`.
- Windows: installer `.msi`/NSIS, firma Authenticode consigliata.
- Linux: AppImage, `.deb`, `.rpm`; SANE come dipendenza di sistema.
- CI GitHub Actions con matrice delle tre piattaforme.

## Piano di lavoro

1. ✅ Basi: workspace, modello di dominio, mock, OCR Tesseract, probe USB.
2. ✅ Identificazione del dispositivo: document camera UVC (vedi [DEVICE.md](DEVICE.md)).
3. ✅ Backend Camera + comando CLI `scan` (scatto a 4320×3240 in circa 1,6 s).
   Rischio: i binding macOS di `nokhwa` 0.10 usano `block` 0.1.6, segnalato
   come incompatibile con future versioni di Rust. Piano B: backend
   AVFoundation diretto con `objc2-av-foundation`.
4. Pipeline: post-elaborazione + PDF ricercabile multipagina.
5. ✅ App Tauri: anteprima live 1600×1200 (4:3, come lo scatto), scatto,
   miniature riordinabili, rotazione, OCR automatico, esportazione di PDF
   ricercabili multipagina. Bug di nokhwa su macOS corretto in `vendor/`:
   con più formati alla stessa risoluzione, AVFoundation sollevava
   NSInvalidArgumentException.
6. Backend per le altre piattaforme, packaging, CI.
