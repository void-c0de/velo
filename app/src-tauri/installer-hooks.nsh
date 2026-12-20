; Alte Firefox-Dateien wegraeumen. Haelt sie ein Programm offen, bleiben sie bis zum naechsten Mal
; liegen: Die neue Datei hat einen eigenen Namen und stoesst nicht an sie.
!macro NSIS_HOOK_PREINSTALL
  Delete "$INSTDIR\erweiterung\velo*.xpi"
!macroend

; Vor dem Entfernen der Dateien: Browser-Anmeldung und Autostart aus der Registry loeschen
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\velo.exe" --unregister'
  Delete "$INSTDIR\erweiterung\velo*.xpi"
!macroend
