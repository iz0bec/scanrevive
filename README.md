# ScanRevive

Ridà vita agli scanner vecchi che non hanno più driver né supporto.

App desktop multipiattaforma (Windows, Linux, macOS Apple Silicon/Intel) in
Rust: driver propri in spazio utente (es. scanner per diapositive Irradio
Filmscan), document camera UVC, elaborazione di pellicole e negativi, OCR e
PDF ricercabile. Su macOS lo scanner diventa disponibile anche alle app di
sistema (Acquisizione Immagine, Anteprima).

- Architettura, backend scanner, OCR, UI: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Dispositivo di riferimento (document camera UVC): [docs/DEVICE.md](docs/DEVICE.md)
- Scanner per diapositive Irradio Filmscan (driver USB nostro): [docs/DEVICE-FILMSCAN.md](docs/DEVICE-FILMSCAN.md)
- Checklist per nuovi dispositivi: [docs/DEVICE_CHECKLIST.md](docs/DEVICE_CHECKLIST.md)
- Installatori, driver per sistema e compilazione: [docs/INSTALLAZIONE.md](docs/INSTALLAZIONE.md)

Licenza: **GPL-3.0-or-later** (vedi [LICENSE](LICENSE)). Il driver per lo
scanner di diapositive deriva dal driver Linux `gspca/ov534_9`
(GPL-2.0-or-later).

## Requisiti di sviluppo

- Rust stabile (edition 2024)
- Tesseract 5 con i modelli `ita` e `eng`
  (macOS: `brew install tesseract tesseract-lang`; Debian/Ubuntu:
  `apt install tesseract-ocr tesseract-ocr-ita`; Windows: installer UB-Mannheim)
- Per l'app: Node.js LTS (e su Linux le dipendenze di sistema di Tauri 2)

## Avviare l'app

```sh
cd app
npm install        # solo la prima volta
npm run tauri dev  # apre la finestra; ricompila da solo a ogni modifica
```

Scorciatoie: `Spazio` scansiona, `Esc` torna alla vista live, `⌫` elimina la pagina selezionata.

## Comandi

```sh
cargo build                 # tutto il workspace
cargo test                  # test (OCR saltato se Tesseract manca)
cargo run -p scan-probe     # diagnostica USB: come pilotare lo scanner collegato
cargo run -p scan-cli -- list                          # dispositivi disponibili
cargo run -p scan-cli -- capture -o pagina.png --ocr   # scatto + testo + PDF ricercabile
```

## Pubblicare una versione

1. Aggiornare la versione in `Cargo.toml`, `app/package.json` e
   `app/src-tauri/tauri.conf.json`, poi fare il commit.
2. Creare il tag e pubblicarlo su entrambi i remote:

   ```sh
   git tag -a v0.2.0 -m "ScanRevive 0.2.0"
   git push github main v0.2.0
   git push gitlab main v0.2.0
   ```

Il workflow `.github/workflows/build.yml` compila per macOS, Windows e Linux,
crea la Release su GitHub e la stessa Release sul GitLab, con i file nel
registro dei pacchetti e i checksum in `SHA256SUMS.txt`. Il secret
`GITLAB_TOKEN` (token del progetto GitLab, permesso `api`) scade il
**2027-12-03**: va rinnovato prima.

## Autore

Bartolomeo SANTORO (IZ0BEC) — <sbart64@iz0bec.info>

Copyright (C) 2026 Bartolomeo SANTORO. ScanRevive è software libero:
puoi ridistribuirlo e/o modificarlo secondo i termini della GNU General
Public License, versione 3 o successiva.
