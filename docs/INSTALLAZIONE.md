# Installazione e driver

L'app parla con lo scanner di diapositive (Irradio Filmscan, `05a9:1550`)
tramite il proprio driver in spazio utente (libusb). Non c'è un driver del
kernel da installare: serve solo che il sistema operativo **conceda all'app
l'accesso diretto** al dispositivo USB. Gli installatori se ne occupano.

La document camera è UVC standard e non richiede nulla su nessun sistema.

| Sistema | Pacchetto | Cosa fa l'installatore per lo scanner |
|---|---|---|
| macOS (Apple Silicon e Intel) | `.dmg` universale | Niente: macOS consente già l'accesso libusb ai dispositivi vendor-specific. |
| Windows 10/11 (x64) | `ScanRevive_x.y.z_x64-setup.exe` (NSIS) | Associa il driver **WinUSB** di Microsoft allo scanner (`drivers/windows/`). |
| Linux | `.deb`, `.rpm` | Installa la regola **udev** `60-scanrevive.rules` e la ricarica. |
| Linux | `.AppImage` | Niente (non può scrivere in `/etc`): regola udev da copiare a mano. |

## macOS

Apri il `.dmg` e trascina **ScanRevive** in Applicazioni. L'app è firmata in modo
*ad hoc* (non con un certificato Apple Developer), quindi al primo avvio
macOS la blocca: tasto destro sull'app → **Apri** → **Apri**. Alla prima
anteprima macOS chiede il permesso per la fotocamera (document camera).

Il permesso vale solo se l'app è firmata con l'autorizzazione
`com.apple.security.device.camera` (file `app/src-tauri/Entitlements.plist`).
Senza, l'app avviata da Applicazioni non vede le fotocamere, mentre
l'eseguibile avviato dal Terminale sì, perché eredita il permesso del
Terminale. Se la richiesta non compare o l'accesso è stato negato:
Impostazioni di Sistema → Privacy e sicurezza → Fotocamera, oppure
`tccutil reset Camera dev.scanrevive.app` e riavviare l'app. Ogni nuova
compilazione con firma *ad hoc* può far chiedere di nuovo il permesso.

## Windows

Il programma di installazione chiede i privilegi di amministratore (installa
per tutti gli utenti) e, dopo aver copiato l'app, esegue
`drivers\install-driver.ps1`. Lo script:

1. crea un certificato autofirmato valido **solo su quel PC**;
2. firma il catalogo dell'INF (`filmscan-winusb.inf`, che contiene solo
   l'associazione a `winusb.sys`, firmato Microsoft);
3. rende attendibile il certificato e **cancella la chiave privata**, così
   nessuno può usarlo per firmare altro;
4. installa il pacchetto con `pnputil`.

È lo stesso metodo di Zadig/libwdi. Se lo scanner non è collegato durante
l'installazione va bene lo stesso: Windows userà il pacchetto al primo
collegamento. La disinstallazione dell'app rimuove pacchetto e certificato.

Se il passaggio fallisce l'installatore lo segnala e l'app funziona comunque
con le document camera. Ripiego manuale: [Zadig](https://zadig.akeo.ie),
scegliere il dispositivo `05A9:1550` e il driver **WinUSB**.

> Stato: script e hook sono scritti ma **non ancora provati su Windows**
> reale. Da verificare alla prima compilazione Windows.

## Linux

Con `.deb` / `.rpm` la regola udev viene installata in
`/usr/lib/udev/rules.d/` e lo scanner diventa accessibile all'utente seduto
alla postazione (`uaccess`), senza sudo. Se era già collegato, basta
ricollegarlo. Il driver del kernel `gspca_ov534_9`, se presente, viene
staccato automaticamente dall'app quando apre lo scanner.

Con l'AppImage:

```sh
sudo cp 60-scanrevive.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Il `.deb` dipende da `tesseract-ocr` (OCR dei documenti); su macOS e Windows
Tesseract va installato a parte (Homebrew, installatore UB-Mannheim).

## Scanner per le app di sistema

Su macOS, mentre l'app è aperta e lo scanner di diapositive è collegato,
l'app lo presenta al sistema come scanner **AirScan (eSCL)**: Acquisizione
Immagine, Anteprima (File → Importa da scanner) e le altre app che usano gli
scanner di macOS lo vedono come "Scanner diapositive (ScanRevive)".

- Non serve né un driver né la firma Apple: è il meccanismo con cui macOS
  trova gli scanner di rete.
- Il server ascolta solo su `127.0.0.1` e l'annuncio Bonjour è solo locale
  (`kDNSServiceInterfaceIndexLocalOnly`): altri computer non lo vedono.
- Le scansioni usano lo scatto istantaneo e il tipo di pellicola,
  l'orientamento e i colori impostati nell'app. All'app di sistema arriva
  il **fotogramma intero**: anteprima, selezione e "Rileva elementi
  separati" li fa lei. Acquisizione Immagine salva in **Immagini** per
  impostazione predefinita.
- Codice: `crates/scan-escl` (server e annuncio), `app/src-tauri/src/escl.rs`.
  Per vedere le richieste: `SCAN_ESCL_DEBUG=1`.

Da fare: funzionamento ad app chiusa (servizio in background) e annuncio su
Windows e Linux.

## Compilare

| Destinazione | Dove | Comando (in `app/`) |
|---|---|---|
| macOS universale | Mac | `npm run tauri build -- --target universal-apple-darwin` |
| Windows | PC Windows o GitHub Actions | `npm run tauri build` |
| Linux | Linux o GitHub Actions | `npm run tauri build` |

Il workflow `.github/workflows/build.yml` compila tutte e tre le piattaforme
su GitHub (avvio manuale o tag `v*`) e allega gli installatori.

I file dei driver stanno in `app/src-tauri/drivers/`; la configurazione per
piattaforma in `tauri.{macos,windows,linux}.conf.json`.
