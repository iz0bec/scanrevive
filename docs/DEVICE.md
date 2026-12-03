# Dispositivo di riferimento: "Doccamera"

Rilevato il 3 dicembre 2026 su un MacBook Pro Apple Silicon (macOS), tramite un hub USB 2.0.

## Identità

| Campo | Valore |
|---|---|
| Nome USB | `Doccamera` (produttore non dichiarato) |
| VID:PID | `2b19:0200` |
| Seriale | `JY0CD0054181` |
| Velocità | USB 2.0 High Speed |
| Classe | `ef/02/01`: dispositivo composito |

Interfacce:

| # | Classe | Significato |
|---|---|---|
| 0 | `0e/01` | UVC Video Control |
| 1 | `0e/02` | UVC Video Streaming |
| 2 | `01/01` | Audio Control |
| 3 | `01/02` | Audio Streaming: microfono "Fic" |

**Conclusione:** è una **document camera UVC** standard e non uno scanner
TWAIN/WIA/eSCL. Funziona senza driver su macOS, Windows e Linux, perché il
sistema la vede come una normale fotocamera.

## Modalità video (AVFoundation, macOS)

| Risoluzione | fps |
|---|---|
| 800×600 | 30 / 8 |
| 1280×960 | 5 |
| 1600×1200 | 30 / 5 |
| 1920×1080 | 30 |
| 2048×1536 | 10 / 5 |
| 2592×1944 | 10 / 5 |
| 3264×2448 | 10 / 2 |
| **4320×3240** (14 MP, 4:3) | 10 |

Formati pixel offerti: `uyvy422`, `nv12`, `0rgb`, `bgr0`.

## Comportamento osservato

- **Avvio a freddo.** I primi fotogrammi dopo l'apertura dello stream sono
  scuri o non ancora esposti: con ffmpeg sono serviti circa 3 s, con il
  backend dell'app circa 1 s. Prima di scattare, il backend attende che la
  luminanza media resti stabile per 3 fotogrammi consecutivi
  (`WarmupPolicy`).
- Ha una lampada LED integrata. Il riflesso compare nell'inquadratura quando
  la carta non copre il piano.
- Con ffmpeg lo stream a 4320×3240 si è bloccato. Con il backend dell'app
  (`nokhwa`, AVFoundation) invece funziona: **10 fps a 4320×3240** (YUYV) ed
  esposizione stabile dopo circa 1 s. Uno scatto completo, compresa
  l'apertura dello stream, richiede **circa 1,6 s**.
- 4320×3240 in YUYV a 10 fps supera la banda di USB 2.0: la camera
  probabilmente trasmette MJPEG oppure interpola. Va verificata la
  risoluzione reale del sensore.
- A 4320×3240 un foglio A4 che riempie l'inquadratura vale circa 370 dpi
  equivalenti: sufficiente per l'OCR.

## Qualità OCR (prima prova)

Su uno scatto con foglio capovolto e inclinato, senza post-elaborazione,
Tesseract ha riconosciuto 9 parole. Ruotando a mano l'immagine di 154°
(senza ritaglio né correzione prospettica) ne ha riconosciute 274, con testo
italiano corretto per la maggior parte. Il raddrizzamento automatico è quindi
il passo decisivo.

## Comandi utili

```sh
cargo run -p scan-cli -- list
cargo run -p scan-cli -- capture -o pagina.png --ocr
cargo run -p scan-probe
ffmpeg -f avfoundation -list_devices true -i ""
ffmpeg -f avfoundation -framerate 30 -video_size 1920x1080 -i "Doccamera" -t 4 -vf fps=1 f_%02d.jpg
```
