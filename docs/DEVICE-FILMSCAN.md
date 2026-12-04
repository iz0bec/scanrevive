# Secondo dispositivo: scanner per diapositive "Irradio Filmscan"

Collegato e analizzato il 3 dicembre 2026 su macOS (Apple Silicon).

## Identità

| Campo | Valore |
|---|---|
| Marchio | Irradio Filmscan (stesso hardware del VEHO Filmscanner e di altri modelli rimarchiati) |
| VID:PID | `05a9:1550` (OmniVision) |
| Stringhe USB | produttore `FW-07.07.25`, prodotto `USB Camera`, nessun seriale |
| Velocità | USB 2.0 High Speed, 500 mA |
| Bridge | **OmniVision OV534** |
| Sensore | **OmniVision OV5621**, 5 MP (2592×1944): SCCB `0x60`, PID `0x56`, VER `0x21`, MID `0x7FA2` |

## Descrittori

Un'unica interfaccia con classe **vendor-specific** (`ff/00/00`), senza UVC:

| alt | endpoint |
|---|---|
| 0 | `0x83` interrupt IN, 4 B (probabilmente pulsanti); `0x81` isocrono IN, 0 B (stream fermo) |
| 1 | `0x83` interrupt IN, 4 B; `0x81` **isocrono IN 3×1020 B/microframe** (circa 24 MB/s) |

## Conseguenze

- macOS e Windows non lo vedono come fotocamera: AVFoundation non lo elenca e
  `nokhwa` non può usarlo.
- Linux lo supporta nel kernel con il driver `gspca_ov534_9`, che lo espone
  come sorgente V4L2.
- Su macOS e Windows serve un **driver in spazio utente** via libusb:
  1. comandi di controllo vendor (richiesta `0x01`, `wIndex` = registro del
     bridge);
  2. accesso al sensore via SCCB tramite i registri del bridge: `0xF1`
     indirizzo, `0xF2` sotto-indirizzo, `0xF3` scrittura, `0xF4` lettura,
     `0xF5` operazione, `0xF6` stato;
  3. sequenza di inizializzazione di bridge e sensore;
  4. stream isocrono sull'alternate setting 1 e ricostruzione dei fotogrammi
     dai pacchetti.
- `nusb` 0.2 non supporta i trasferimenti isocroni: serve `rusb`/libusb
  (supporta l'isocrono su macOS, Windows con WinUSB e Linux).
- Su Windows serve associare WinUSB al dispositivo (installer con driver
  INF/WinUSB, oppure Zadig in sviluppo).

## Stato del driver (`crates/scan-backend-filmscan`)

Funziona su macOS senza driver di sistema:

- inizializzazione del bridge e del sensore in circa 2,7 s; ID sensore `0x5621`;
- stream isocrono a 3060 B per microframe, 8 trasferimenti da 32 pacchetti;
- **circa 2 fps a 2592×1680**, Bayer BGGR 8 bit. Nei test nessun payload
  scartato e tutti i fotogrammi della dimensione esatta (4 354 560 byte);
- demosaicing bilineare (piena risoluzione) o 2×2 (anteprima 1296×840);
- risoluzione equivalente di circa 1829 dpi su un fotogramma 35 mm.

Strumenti:

```sh
cargo run -p scan-backend-filmscan --example filmtest -- out.png   # diagnostica + .raw
cargo run -p scan-cli -- capture --device diapositive -o film.png
```

Il primo test è stato fatto su un negativo a colori: l'immagine grezza è
invertita e con la maschera arancione. Invertendola e allargando i livelli
canale per canale si ottiene un positivo corretto.

## Elaborazione (`crates/scan-image`)

Ordine fisso: ritaglio → tipo di pellicola → orientamento → ritaglio fisso
→ miglioramenti → risoluzione → nitidezza. È applicata sia all'anteprima
live sia allo scatto.

| Impostazione | Valori | Note |
|---|---|---|
| Pellicola | Diapositiva, Negativo colore, Negativo B/N | Negativo colore: inversione e livelli per canale ai percentili 0,5%–99,5%, che neutralizzano la maschera arancione. Diapositiva: livelli sulla luminanza, colori originali invariati |
| Inquadratura | rotazione a passi di 90°, specchiatura, ritaglio automatico | Il ritaglio trova la finestra chiara più ampia tra le zone scure del telaietto (profili di righe e colonne) |
| Risoluzione | massima (circa 1829 dpi) oppure 1200, 900, 600, 300 dpi | Ricampionamento Lanczos dall'acquisizione piena: il sensore ha una sola modalità nota |
| Migliora | interruttore con valori automatici, più cursori | Vedi sotto |

### Miglioramenti (`scan_image::enhance`)

L'interruttore **Migliora l'immagine** accende valori automatici adatti
all'originale (`Enhance::auto`); i cursori li regolano e l'effetto si vede
subito nell'anteprima dal vivo. "Applica a questa foto" li applica a una foto
già acquisita (annullabile con ⌘Z).

| Regolazione | Come funziona |
|---|---|
| Colore automatico | Ogni canale tra i suoi percentili 0,3%–99,7%, con guadagno limitato (non stravolge tramonti e luce calda) |
| Luci e ombre automatiche | Nero e bianco dalla luminanza, mezzitoni verso un valore medio; stessa curva sui tre canali |
| Esposizione, contrasto, saturazione | ±1 stop; curva a S; miscela con la luminanza |
| Rumore e grana | Guided filter: leggero sulla luminanza (bordi conservati), più deciso sul colore |
| Polvere e graffi | Chiusura/apertura morfologica: spariscono solo le macchie più piccole della finestra e più contrastate della soglia. Scure sulle diapositive, chiare sui negativi |
| Nitidezza | Maschera di contrasto sulla luminanza, con soglia per non accentuare la grana; dopo il ricampionamento |

Tutti i filtri costano O(pixel) qualunque sia il raggio e lavorano in
parallelo (rayon); i raggi si adattano alla dimensione dell'immagine.
Misurato: 0,10 s su un fotogramma da 2,7 MP, 0,14 s su una pagina da 5,8 MP.
Preset automatico per la pellicola: polvere 35%, rumore 40%, nitidezza 30%
(+12% di saturazione sulle diapositive); sui documenti niente polvere.

Valori predefiniti per lo scanner di pellicola: negativo colore, 90°,
ritaglio attivo, risoluzione massima. L'app ricorda le impostazioni per tipo
di dispositivo.

CLI:

```sh
scan capture --device diapositive --film color --rotate 90 --crop --dpi 1200 --migliora -o foto.jpg
```

## Scatto e salvataggio

- **Scatto istantaneo**: con l'anteprima attiva, lo scatto prende il
  fotogramma successivo a piena risoluzione dalla sessione già aperta, senza
  reinizializzare il sensore. Misurato: **0,7 s** dalla pressione del tasto
  alla foto elaborata, contro circa 9 s dello scatto a freddo. Lo scatto a
  freddo resta il ripiego quando l'anteprima non è attiva.
- **Salva foto**: un file per foto in TIFF (LZW + predittore, senza
  perdita), JPEG (qualità 95) o PNG, con i dpi nei metadati (TIFF
  XResolution, JFIF density, PNG pHYs). Nomi `Pellicola_AAAA-MM-GG_hh-mm_001.tif`,
  senza mai sovrascrivere file esistenti.

- **Ritaglio fisso (Live)**: "Ritaglio fisso" sopra l'anteprima apre un
  riquadro; il ritaglio viene ricordato e applicato a ogni scatto (dopo
  orientamento e ritaglio automatico) finché non lo si rimuove.
- **Ritaglio di una foto**: selezionata una foto, la barra sopra l'immagine
  offre ruota, Ritaglia (tasto R; proporzioni libere, 3:2, 4:3, 1:1, A4),
  annulla (⌘Z, fino a 5 passi) ed elimina.
- **Scanner per le app di macOS**: con l'app aperta e lo scanner collegato,
  Acquisizione Immagine e Anteprima (File → Importa da scanner) vedono
  "Scanner diapositive (ScanRevive)". Vedi
  [INSTALLAZIONE.md](INSTALLAZIONE.md#scanner-per-le-app-di-sistema).

## Da fare

- **Miglioramento con IA** (prossimo passo): super-risoluzione, restauro e
  pulizia delle foto con modelli di IA, **solo in locale** (scelta
  dell'utente: le foto non lasciano il computer).
- Polvere: puntini piccoli e poco contrastati su fondi chiari restano con il
  preset automatico; filamenti sottili e poco contrastati non vengono tolti.

- Ritaglio: riconoscere anche lo spazio tra fotogrammi dei negativi, che è
  base chiara e non telaietto scuro (oggi a volte resta una striscia sottile).
- Media di più fotogrammi per ridurre il rumore.
- Controllo dell'esposizione (`set_brightness`) dall'interfaccia.
- Pulsanti del dispositivo (endpoint interrupt `0x83`).
- Scanner per le app di sistema anche ad app chiusa (servizio in
  background) e su Windows/Linux (annuncio Bonjour/Avahi).
- Windows: provare su un PC reale l'installatore che associa WinUSB
  (vedi [INSTALLAZIONE.md](INSTALLAZIONE.md)).

## Licenza

Il protocollo e le sequenze di inizializzazione vengono da `ov534_9.c`
(GPL-2.0-or-later, © Jean-Francois Moine, Antonio Ospite, Jim Paris). Il
progetto è quindi **GPL-3.0-or-later** (vedi `LICENSE`).

## Verificato

- Apertura, claim dell'interfaccia e trasferimenti di controllo da macOS,
  senza driver.
- Lettura dei registri del bridge e dell'ID del sensore via SCCB.
