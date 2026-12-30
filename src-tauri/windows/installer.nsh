; The app had two other names before, each with a folder of its own. The old version goes away here, but its data, the
; icons and the start with Windows stay. An update makes no new icon by itself.
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

!macro TakeOver OLD
  ; Making a shortcut overwrites $0 to $5
  Push $0
  Push $6
  Push $7
  Push $8
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD}" "UninstallString"
  ${If} $0 != ""
    ; It is in quotes
    StrCpy $0 $0 -1 1
    ${GetParent} $0 $6
    ${If} ${FileExists} "$6\uninstall.exe"
      ${If} ${FileExists} "$DESKTOP\${OLD}.lnk"
        CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
      ${EndIf}
      ${If} ${FileExists} "$SMPROGRAMS\${OLD}.lnk"
        CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      ${EndIf}
      ReadRegStr $0 HKCU "${RUN_KEY}" "${OLD}"
      ${If} $0 != ""
        WriteRegStr HKCU "${RUN_KEY}" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --quietly'
      ${EndIf}
      ; An old version that is open keeps its files, and the new one would only bring the old window to the front.
      ; After an update it closes by itself, so it gets five seconds for that
      ReadRegStr $7 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD}" "MainBinaryName"
      ${If} $7 != ""
        ${For} $8 1 10
          nsis_tauri_utils::FindProcessCurrentUser "$7"
          Pop $0
          ${If} $0 <> 0
            ${Break}
          ${EndIf}
          ${If} $UpdateMode <> 1
          ${OrIf} $8 = 10
            nsis_tauri_utils::KillProcessCurrentUser "$7"
            Pop $0
          ${EndIf}
          Sleep 500
        ${Next}
      ${EndIf}
      ; Its AI closes a moment later and holds on to its files until then
      Sleep 1500
      ExecWait '"$6\uninstall.exe" /S _?=$6'
      Delete "$6\uninstall.exe"
      RMDir /r "$6\engine"
      RMDir "$6"
    ${EndIf}
  ${EndIf}
  Pop $8
  Pop $7
  Pop $6
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; What the version for Intel and AMD had, if this one for ARM came over it
  !if "${ARCH}" == "arm64"
    Delete "$INSTDIR\engine\llama\ggml-vulkan.dll"
    Delete "$INSTDIR\engine\llama\ggml-cpu-*.dll"
    Delete "$INSTDIR\engine\voice\ggml*.dll"
    Delete "$INSTDIR\engine\voice\parakeet.dll"
    Delete "$INSTDIR\engine\voice\vcomp140.dll"
  !endif
  !insertmacro TakeOver "Local Search"
  !insertmacro TakeOver "Ardent"
!macroend
