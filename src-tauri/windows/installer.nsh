; Before it was called Ardent, the app had another name and a folder of its own.
; Its uninstaller leaves the data alone.
!macro NSIS_HOOK_POSTINSTALL
  IfFileExists "$LOCALAPPDATA\Local Search\uninstall.exe" 0 no_old_version
    ExecWait '"$LOCALAPPDATA\Local Search\uninstall.exe" /S _?=$LOCALAPPDATA\Local Search'
    Delete "$LOCALAPPDATA\Local Search\uninstall.exe"
    RMDir "$LOCALAPPDATA\Local Search"
  no_old_version:
!macroend
