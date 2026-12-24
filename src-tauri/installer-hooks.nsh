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

; Covers silent and passive installs and in-app updates, which never reach the finish page.
!macro NSIS_HOOK_POSTINSTALL
  StrCpy $AuraExe "$INSTDIR\${MAINBINARYNAME}.exe"
  StrCpy $AuraShortcut "${PRODUCTNAME}.lnk"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${AURA_ICON}$\""
  Call AuraSetIcons
!macroend

; The finish page writes the desktop shortcut again, after the hook above, with the exe's icon.
Function .onGUIEnd
  ${If} $AuraExe != ""
    Call AuraSetIcons
  ${EndIf}
FunctionEnd
