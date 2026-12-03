; SPDX-License-Identifier: GPL-3.0-or-later
; Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
; Questo file fa parte di ScanRevive.
; Hook del programma di installazione NSIS generato da Tauri.
; Dopo la copia dei file associa WinUSB allo scanner di diapositive;
; alla disinstallazione rimuove il pacchetto driver e il certificato locale.

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Installazione del driver per lo scanner di diapositive…"
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\drivers\install-driver.ps1"'
  Pop $0
  StrCmp $0 "0" driver_ok
    MessageBox MB_ICONEXCLAMATION|MB_OK "Il driver dello scanner di diapositive non è stato installato (codice $0).$\r$\n$\r$\nL'app funziona comunque con le document camera. Per lo scanner di diapositive puoi associare WinUSB con Zadig (zadig.akeo.ie)." /SD IDOK
  driver_ok:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "Rimozione del driver dello scanner di diapositive…"
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\drivers\install-driver.ps1" -Uninstall'
  Pop $0
!macroend
