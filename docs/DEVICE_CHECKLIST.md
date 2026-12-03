# Checklist del dispositivo

Cosa serve per capire come pilotare lo scanner. I punti 1–3 bastano per
partire; gli altri servono a sfruttarne tutte le funzioni.

## 1. Identità

- Marca e **modello esatto** (etichetta sotto/dietro, es. "Canon imageFORMULA DR-C225 II").
- Collegamento: solo USB, oppure anche Wi-Fi/Ethernet?
- È uno scanner puro o una multifunzione (stampante + scanner)?

## 2. Cosa vede il sistema (dispositivo collegato e acceso)

Da questa cartella:

```sh
cargo run -p scan-probe
```

Su macOS, inoltre:

```sh
system_profiler SPUSBDataType          # descrittori USB
```
e aprire l'app **Acquisizione Immagine** (Image Capture): lo scanner compare
nella barra laterale? Riesce ad acquisire?

Su Linux: `lsusb -v` e `scanimage -L` (SANE). Su Windows: compare in
*Impostazioni → Bluetooth e dispositivi → Stampanti e scanner*?

Cosa ci dice il risultato:

| Indizio | Significato | Backend |
|---|---|---|
| interfaccia `07/01/04` (IPP-over-USB) | supporta eSCL/AirScan | eSCL, driverless ovunque |
| visibile in Acquisizione Immagine | driver ICA presente | ImageCaptureCore |
| riconosciuto da `scanimage -L` | supportato da SANE | SANE |
| solo `ff/ff/ff` e nessuno dei precedenti | protocollo proprietario | driver WIA/TWAIN del produttore |

## 3. Driver e software del produttore

- Driver installato su questo Mac? Quale (nome pacchetto/versione)?
- Il produttore offre driver TWAIN, WIA, ICA? (pagina download del modello)

## 4. Funzioni hardware

- Piano (flatbed), ADF, fronte/retro (duplex) in un solo passaggio?
- Formati massimi (A4, Legal, A3), risoluzioni ottiche.
- Pulsanti sul dispositivo ("Scan", "Start") che vorremmo usare per avviare
  l'acquisizione dall'app.
- Funzioni hardware particolari: rilevamento doppia alimentazione,
  separazione lotti, ritaglio/raddrizzamento in hardware.

## 5. Requisiti d'uso (da decidere insieme)

- Volumi tipici: poche pagine o lotti da decine/centinaia?
- Lingue dei documenti da riconoscere (oltre a italiano e inglese?).
- Formati di uscita indispensabili (PDF ricercabile, PDF/A, TIFF, testo).
- Destinazioni: cartella locale, cartella condivisa, email, cloud?
