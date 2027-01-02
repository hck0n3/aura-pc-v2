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

; Aura used to be installed for one user, in AppData, and is now installed for the whole computer, in
; Program Files. What the old copy left with each user is taken over here: its files, its entry in the
; installed apps, its shortcuts and its place in "Open with". Left alone, it would stay as a second
; Aura, opened by the same icons as before. The library, the session and the licence are elsewhere and
; are not touched, and the login entry is repointed by the app when it starts.
;
; Every user signed in, and not HKCU: when the password asked for is that of another account, HKCU is
; that account's.
Var AuraIndex
Var AuraUser
Var AuraOld
Var AuraLink
Var AuraHadDesktop
Var AuraHadMenu

!macro AuraUserFolder name
  ReadRegStr $AuraLink HKU "$AuraUser\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders" "${name}"
!macroend

; $0 = 1 when $AuraLink is a shortcut to the old copy.
!macro AuraOpensOld
  StrCpy $0 0
  ${If} ${FileExists} "$AuraLink"
    !insertmacro IsShortcutTarget "$AuraLink" "$AuraOld\${MAINBINARYNAME}.exe"
    Pop $0
  ${EndIf}
!macroend

!macro AuraForgetFormat ext
  DeleteRegKey HKU "$AuraUser\${AURA_CLASSES}\AuraHiRes.${ext}"
  DeleteRegValue HKU "$AuraUser\${AURA_CLASSES}\.${ext}\OpenWithProgids" "AuraHiRes.${ext}"
  DeleteRegKey /ifempty HKU "$AuraUser\${AURA_CLASSES}\.${ext}\OpenWithProgids"
  DeleteRegKey /ifempty HKU "$AuraUser\${AURA_CLASSES}\.${ext}"
!macroend

!macro AuraTakeOver
  StrCpy $AuraIndex 0
  ${Do}
    EnumRegKey $AuraUser HKU "" $AuraIndex
    ${If} $AuraUser == ""
      ${ExitDo}
    ${EndIf}
    IntOp $AuraIndex $AuraIndex + 1

    ReadRegStr $AuraOld HKU "$AuraUser\${MANUPRODUCTKEY}" ""
    ${If} $AuraOld != ""
    ${AndIf} $AuraOld != $INSTDIR
      !insertmacro AuraUserFolder "Desktop"
      StrCpy $AuraLink "$AuraLink\${PRODUCTNAME}.lnk"
      !insertmacro AuraOpensOld
      ${If} $0 = 1
        Delete "$AuraLink"
        StrCpy $AuraHadDesktop 1
      ${EndIf}
      !insertmacro AuraUserFolder "Programs"
      StrCpy $AuraLink "$AuraLink\${PRODUCTNAME}.lnk"
      !insertmacro AuraOpensOld
      ${If} $0 = 1
        Delete "$AuraLink"
        StrCpy $AuraHadMenu 1
      ${EndIf}
      !insertmacro AuraUserFolder "AppData"
      StrCpy $AuraLink "$AuraLink\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\${PRODUCTNAME}.lnk"
      !insertmacro AuraOpensOld
      ${If} $0 = 1
        !insertmacro SetShortcutTarget "$AuraLink" "$INSTDIR\${MAINBINARYNAME}.exe"
      ${EndIf}
      !insertmacro AuraDeleteCopy "$AuraOld"
    ${EndIf}
    ${If} $AuraOld != ""
      DeleteRegKey HKU "$AuraUser\${UNINSTKEY}"
      !insertmacro AuraEachFormat AuraForgetFormat
      DeleteRegKey HKU "$AuraUser\${AURA_CLASSES}\Applications\${MAINBINARYNAME}.exe"
      DeleteRegKey HKU "$AuraUser\${MANUPRODUCTKEY}\Capabilities"
      DeleteRegValue HKU "$AuraUser\Software\RegisteredApplications" "${AURA_APP}"
      DeleteRegValue HKU "$AuraUser\${MANUPRODUCTKEY}" ""
    ${EndIf}

    !insertmacro AuraUserFolder "AppData"
    ${If} $AuraLink != ""
      StrCpy $AuraLink "$AuraLink\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\${PRODUCTNAME}.lnk"
      !insertmacro AuraSetIcon "$AuraLink"
    ${EndIf}
  ${Loop}

  ; An in-app update makes no shortcuts of its own, so that one the user deleted stays deleted.
  ${If} $AuraHadDesktop = 1
  ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
  ${EndIf}
  ${If} $AuraHadMenu = 1
  ${AndIfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  ${EndIf}
!macroend

; Covers silent and passive installs and in-app updates, which never reach the finish page.
!macro NSIS_HOOK_POSTINSTALL
  StrCpy $AuraExe "$INSTDIR\${MAINBINARYNAME}.exe"
  StrCpy $AuraShortcut "${PRODUCTNAME}.lnk"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${AURA_ICON}$\""
  !insertmacro AuraTakeOver
  !insertmacro AuraOffer
  Call AuraSetIcons
!macroend

; The finish page writes the desktop shortcut again, after the hook above, with the exe's icon.
Function .onGUIEnd
  ${If} $AuraExe != ""
    Call AuraSetIcons
  ${EndIf}
FunctionEnd
