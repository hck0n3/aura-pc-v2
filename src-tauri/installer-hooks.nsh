; Included by tauri's NSIS template (tauri.windows.conf.json, `installerHooks`).
;
; Explorer keeps the icon it once drew for a path, so an update that changes the picture inside
; aura-app.exe leaves the old one on the desktop and in the Start menu. The shortcuts therefore take
; their icon from a file of their own whose name changes with the picture: a path Explorer has never
; seen has nothing cached. When the icon changes, rename it here and in tauri.windows.conf.json
; (`resources`).
!define AURA_ICON "aura-rings.ico"

Var AuraExe
Var AuraShortcut

; Give `shortcut` the icon file, if it exists and is ours. Uses $0 to $3.
!macro AuraSetIcon shortcut
  ${If} ${FileExists} "${shortcut}"
    !insertmacro IsShortcutTarget "${shortcut}" "$AuraExe"
    Pop $0
    ${If} $0 = 1
      !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
      ${If} $0 P<> 0
        ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
        ${If} $1 P<> 0
          ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
          ${IShellLink::SetIconLocation} $0 '("$INSTDIR\${AURA_ICON}", 0)'
          ${IPersistFile::Save} $1 '("${shortcut}",1)'
          ${IUnknown::Release} $1 ""
          ; SHCNE_UPDATEITEM, SHCNF_PATHW
          System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x5, w "${shortcut}", p 0)'
        ${EndIf}
        ${IUnknown::Release} $0 ""
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

Function AuraSetIcons
  Push $0
  Push $1
  Push $2
  Push $3
  !insertmacro AuraSetIcon "$DESKTOP\$AuraShortcut"
  !insertmacro AuraSetIcon "$SMPROGRAMS\$AuraShortcut"
  !insertmacro AuraSetIcon "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\$AuraShortcut"
  ; SHCNE_ASSOCCHANGED: Explorer redraws every icon, the ones it reads from the exe included.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; Offer Aura in Windows' "Open with" and "Default apps" for the music it plays. Written here and not
; through tauri's `fileAssociations`, whose NSIS macro also makes the app the default of every
; extension nobody chose one for: which app opens a song is the listener's to say.
; The list is AUDIO_EXT in src/local.rs, in the same order (a test compares them).
!define AURA_APP "Aura Hi-Res"
!define AURA_CLASSES "Software\Classes"

!macro AuraEachFormat action
  !insertmacro ${action} "mp3"
  !insertmacro ${action} "flac"
  !insertmacro ${action} "m4a"
  !insertmacro ${action} "m4b"
  !insertmacro ${action} "aac"
  !insertmacro ${action} "ogg"
  !insertmacro ${action} "oga"
  !insertmacro ${action} "opus"
  !insertmacro ${action} "wav"
  !insertmacro ${action} "wma"
  !insertmacro ${action} "aiff"
  !insertmacro ${action} "aif"
  !insertmacro ${action} "ape"
  !insertmacro ${action} "wv"
  !insertmacro ${action} "mka"
  !insertmacro ${action} "dsf"
  !insertmacro ${action} "dff"
!macroend

; One type per format, so Explorer still tells an MP3 from a FLAC.
!macro AuraOfferFormat ext
  StrCpy $R9 "${AURA_CLASSES}\AuraHiRes.${ext}"
  WriteRegStr SHCTX "$R9" "" "Audio (.${ext})"
  WriteRegStr SHCTX "$R9\DefaultIcon" "" "$INSTDIR\${AURA_ICON},0"
  WriteRegStr SHCTX "$R9\shell\open" "FriendlyAppName" "${AURA_APP}"
  WriteRegStr SHCTX "$R9\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegNone SHCTX "${AURA_CLASSES}\.${ext}\OpenWithProgids" "AuraHiRes.${ext}"
  WriteRegStr SHCTX "${AURA_CLASSES}\Applications\${MAINBINARYNAME}.exe\SupportedTypes" ".${ext}" ""
  WriteRegStr SHCTX "${MANUPRODUCTKEY}\Capabilities\FileAssociations" ".${ext}" "AuraHiRes.${ext}"
!macroend

!macro AuraWithdrawFormat ext
  DeleteRegKey SHCTX "${AURA_CLASSES}\AuraHiRes.${ext}"
  DeleteRegValue SHCTX "${AURA_CLASSES}\.${ext}\OpenWithProgids" "AuraHiRes.${ext}"
  DeleteRegKey /ifempty SHCTX "${AURA_CLASSES}\.${ext}\OpenWithProgids"
  DeleteRegKey /ifempty SHCTX "${AURA_CLASSES}\.${ext}"
!macroend

!macro AuraOffer
  Push $R9
  StrCpy $R9 "${AURA_CLASSES}\Applications\${MAINBINARYNAME}.exe"
  WriteRegStr SHCTX "$R9" "FriendlyAppName" "${AURA_APP}"
  WriteRegStr SHCTX "$R9\DefaultIcon" "" "$INSTDIR\${AURA_ICON},0"
  WriteRegStr SHCTX "$R9\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "${MANUPRODUCTKEY}\Capabilities" "ApplicationName" "${AURA_APP}"
  WriteRegStr SHCTX "${MANUPRODUCTKEY}\Capabilities" "ApplicationDescription" "${AURA_APP}"
  WriteRegStr SHCTX "${MANUPRODUCTKEY}\Capabilities" "ApplicationIcon" "$INSTDIR\${AURA_ICON},0"
  !insertmacro AuraEachFormat AuraOfferFormat
  WriteRegStr SHCTX "Software\RegisteredApplications" "${AURA_APP}" "${MANUPRODUCTKEY}\Capabilities"
  Pop $R9
!macroend

; Only if it is this copy that is registered: another one may have been installed elsewhere since.
!macro NSIS_HOOK_PREUNINSTALL
  Push $R9
  ReadRegStr $R9 SHCTX "${AURA_CLASSES}\Applications\${MAINBINARYNAME}.exe\shell\open\command" ""
  ${If} $UpdateMode <> 1
  ${AndIf} $R9 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
    !insertmacro AuraEachFormat AuraWithdrawFormat
    DeleteRegKey SHCTX "${AURA_CLASSES}\Applications\${MAINBINARYNAME}.exe"
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}\Capabilities"
    DeleteRegValue SHCTX "Software\RegisteredApplications" "${AURA_APP}"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
  Pop $R9
!macroend

; Covers silent and passive installs and in-app updates, which never reach the finish page.
!macro NSIS_HOOK_POSTINSTALL
  StrCpy $AuraExe "$INSTDIR\${MAINBINARYNAME}.exe"
  StrCpy $AuraShortcut "${PRODUCTNAME}.lnk"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${AURA_ICON}$\""
  !insertmacro AuraOffer
  Call AuraSetIcons
!macroend

; The finish page writes the desktop shortcut again, after the hook above, with the exe's icon.
Function .onGUIEnd
  ${If} $AuraExe != ""
    Call AuraSetIcons
  ${EndIf}
FunctionEnd
