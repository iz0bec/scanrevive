# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
# Questo file fa parte di ScanRevive.
# Installa (o rimuove) l'associazione WinUSB per lo scanner di diapositive.
# Lo esegue il programma di installazione dell'app, con privilegi di amministratore.
#
# Windows accetta solo pacchetti driver firmati. Il driver vero (winusb.sys) è
# di Microsoft; il nostro pacchetto contiene solo l'INF. Come fa Zadig/libwdi:
#   1. si crea un certificato autofirmato valido solo su questo PC;
#   2. si firma il catalogo dell'INF;
#   3. si rende attendibile il certificato (Root + TrustedPublisher);
#   4. si cancella la chiave privata, così nessuno può firmare altro con esso;
#   5. si installa il pacchetto con pnputil.
param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'
$Marker  = 'USB\VID_05A9&PID_1550'
$Subject = 'CN=ScanRevive - driver WinUSB locale'

function Remove-OurDrivers {
    Get-ChildItem "$env:windir\INF\oem*.inf" | Where-Object {
        (Select-String -Path $_.FullName -SimpleMatch $Marker -Quiet) -and
        (Select-String -Path $_.FullName -SimpleMatch 'ScanRevive' -Quiet)
    } | ForEach-Object {
        Write-Output "Rimozione del pacchetto $($_.Name)"
        & pnputil.exe /delete-driver $_.Name /uninstall /force | Out-Null
    }
    foreach ($store in 'Root', 'TrustedPublisher') {
        Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -eq $Subject | Remove-Item
    }
}

if ($Uninstall) {
    Remove-OurDrivers
    exit 0
}

# Pacchetto in una cartella temporanea: il catalogo deve coprire solo l'INF.
$work = Join-Path $env:TEMP ("scanrevive-driver-" + [guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null
try {
    Copy-Item (Join-Path $PSScriptRoot 'filmscan-winusb.inf') $work
    $inf = Join-Path $work 'filmscan-winusb.inf'
    $cat = Join-Path $work 'filmscan-winusb.cat'

    # Una reinstallazione sostituisce la precedente.
    Remove-OurDrivers

    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $Subject `
        -CertStoreLocation 'Cert:\LocalMachine\My' -KeyExportPolicy NonExportable `
        -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(30)
    try {
        New-FileCatalog -Path $inf -CatalogFilePath $cat -CatalogVersion 2.0 | Out-Null
        $sig = Set-AuthenticodeSignature -FilePath $cat -Certificate $cert -HashAlgorithm SHA256
        if ($sig.Status -ne 'Valid' -and $sig.Status -ne 'UnknownError') {
            throw "firma del catalogo non riuscita: $($sig.StatusMessage)"
        }
        $cer = Join-Path $work 'cert.cer'
        Export-Certificate -Cert $cert -FilePath $cer | Out-Null
        foreach ($store in 'Root', 'TrustedPublisher') {
            Import-Certificate -FilePath $cer -CertStoreLocation "Cert:\LocalMachine\$store" | Out-Null
        }
    } finally {
        # La chiave privata non serve più: resta solo il certificato pubblico.
        Remove-Item "Cert:\LocalMachine\My\$($cert.Thumbprint)" -DeleteKey -ErrorAction SilentlyContinue
    }

    & pnputil.exe /add-driver $inf /install
    $code = $LASTEXITCODE
    # 0 = installato; 259 = nessun dispositivo collegato da aggiornare (va bene:
    # Windows userà il pacchetto quando lo scanner verrà collegato);
    # 3010 = serve un riavvio.
    if ($code -in 0, 259, 3010) {
        Write-Output "Driver WinUSB per lo scanner installato (pnputil: $code)"
        exit 0
    }
    throw "pnputil ha restituito $code"
} catch {
    Write-Error $_
    exit 1
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
