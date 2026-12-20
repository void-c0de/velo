; Vor dem Entfernen der Dateien: Browser-Anmeldung und Autostart aus der Registry loeschen
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\velo.exe" --unregister'
!macroend
