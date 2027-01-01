; Makes the Windows setup. Run it with: cargo dist
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "StrFunc.nsh"
!include "FileFunc.nsh"
!include "WinMessages.nsh"
${Using:StrFunc} UnStrLoc

Name "Throttle"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\Throttle"
InstallDirRegKey HKLM "Software\Throttle" "Folder"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Throttle"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start Throttle"
!define MUI_FINISHPAGE_RUN_FUNCTION StartApp

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Throttle"
VIAddVersionKey "FileDescription" "Throttle setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Throttle"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Throttle needs 64 bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

; The setup runs as administrator. Going through Explorer starts the app as a normal user.
Function StartApp
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\throttle.exe"'
FunctionEnd

; Throttle updates itself with /S /START. Then it opens again at the end, also if something
; went wrong. The old version is still there in that case and tells you about it.
Function StartIfAsked
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/START" $1
  ${IfNot} ${Errors}
  ${AndIf} ${FileExists} "$INSTDIR\throttle.exe"
    Call StartApp
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  Call StartIfAsked
FunctionEnd

Function .onInstFailed
  Call StartIfAsked
FunctionEnd

; A running app can not be replaced. Ask nicely first, so the old GPU settings come back.
; The X of the window only hides it, so tell the icon next to the clock as well.
!macro CloseApp
  FindWindow $0 "ThrottleTray"
  ${If} $0 <> 0
    SendMessage $0 ${WM_CLOSE} 0 0 /TIMEOUT=3000
  ${EndIf}
  nsExec::Exec 'taskkill /IM throttle.exe'
  Pop $0
  Sleep 2500
!macroend

Section "Throttle" Main
  SectionIn RO
  !insertmacro CloseApp
  SetOutPath "$INSTDIR"
  ; The watchdog may need a moment to put the old settings and the fans back.
  ${For} $1 1 50
    ClearErrors
    Delete "$INSTDIR\throttle.exe"
    ${IfNot} ${Errors}
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}
  ClearErrors
  File "/oname=throttle.exe" "${EXE}"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "Throttle is still open. Close it and run the setup again." /SD IDOK
    Abort
  ${EndIf}
  File "/oname=LICENSE.md" "${LICENSE}"
  File "/oname=THIRD_PARTY.txt" "${THIRD}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Throttle.lnk" "$INSTDIR\throttle.exe"
  WriteRegStr HKLM "Software\Throttle" "Folder" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "Throttle"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\throttle.exe"
  WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
SectionEnd

Section /o "Desktop shortcut" Desktop
  CreateShortcut "$DESKTOP\Throttle.lnk" "$INSTDIR\throttle.exe"
SectionEnd

Section "Uninstall"
  !insertmacro CloseApp
  ; The watchdog may still be busy putting the old GPU settings back.
  ${For} $1 1 50
    ClearErrors
    Delete "$INSTDIR\throttle.exe"
    ${IfNot} ${Errors}
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}
  ; Our own power plans. An active plan can not be deleted, so go to Balanced first.
  nsExec::ExecToStack 'powercfg /getactivescheme'
  Pop $0
  Pop $1
  ${UnStrLoc} $0 $1 "7a8c1f52-3b6e-4d0a-9c41-5f2e8b7d1a" ">"
  ${If} $0 != ""
    nsExec::Exec 'powercfg /setactive 381b4222-f694-41f0-9685-ff5bb260df2e'
    Pop $0
  ${EndIf}
  nsExec::Exec 'powercfg /delete 7a8c1f52-3b6e-4d0a-9c41-5f2e8b7d1a01'
  Pop $0
  nsExec::Exec 'powercfg /delete 7a8c1f52-3b6e-4d0a-9c41-5f2e8b7d1a02'
  Pop $0
  Delete "$INSTDIR\LICENSE.md"
  Delete "$INSTDIR\THIRD_PARTY.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Throttle.lnk"
  Delete "$DESKTOP\Throttle.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Throttle"
  DeleteRegKey HKLM "${UNINSTALL}"
  DeleteRegKey HKLM "Software\Throttle"
SectionEnd
