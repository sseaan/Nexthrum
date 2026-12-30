; Nexthrum NSIS installer (current-user install, compatible with Tauri NSIS layout).
;
; Required defines passed by scripts/package_windows.py:
;   APP_VERSION   e.g. 2.0.1
;   APP_VERSION4  e.g. 2.0.1.0 (VIProductVersion)
;   SOURCE_EXE    absolute path to target/release/nexthrum.exe
;   OUTFILE       absolute path to the installer .exe
;   ICON_PATH     absolute path to apps/desktop/assets/icon.ico

Unicode true
RequestExecutionLevel user

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !error "APP_VERSION must be defined"
!endif
!ifndef APP_VERSION4
  !error "APP_VERSION4 must be defined"
!endif
!ifndef SOURCE_EXE
  !error "SOURCE_EXE must be defined"
!endif
!ifndef OUTFILE
  !error "OUTFILE must be defined"
!endif
!ifndef ICON_PATH
  !error "ICON_PATH must be defined"
!endif

!define APP_NAME "Nexthrum"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Nexthrum"

Name "${APP_NAME}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${APP_NAME}"
InstallDirRegKey HKCU "Software\Nexthrum" "InstallDir"
Icon "${ICON_PATH}"
UninstallIcon "${ICON_PATH}"
BrandingText "${APP_NAME}"

VIProductVersion "${APP_VERSION4}"
VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1033 "FileDescription" "${APP_NAME} installer"
VIAddVersionKey /LANG=1033 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "CompanyName" "Nexthrum"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright © 2026 Sean. Licensed under AGPL-3.0."

!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\Nexthrum.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchAppFromFinish

Var IsPassive
Var IsUpdate
Var IsRestart
Var AppLaunched
Var WaitAttempts
Var UnWaitAttempts

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPassivePage
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPassivePage
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPassivePage
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

Function SkipPassivePage
  ${If} $IsPassive == "1"
    Abort
  ${EndIf}
FunctionEnd

Function .onInit
  StrCpy $IsPassive ""
  StrCpy $IsUpdate ""
  StrCpy $IsRestart ""
  StrCpy $AppLaunched ""
  StrCpy $WaitAttempts 0

  ${GetParameters} $R0
  ${GetOptions} $R0 "/P" $R1
  ${IfNot} ${Errors}
    StrCpy $IsPassive "1"
  ${EndIf}
  ${GetOptions} $R0 "/UPDATE" $R1
  ${IfNot} ${Errors}
    StrCpy $IsUpdate "1"
  ${EndIf}
  ${GetOptions} $R0 "/R" $R1
  ${IfNot} ${Errors}
    StrCpy $IsRestart "1"
  ${EndIf}

  ${If} $IsPassive == "1"
    SetAutoClose true
  ${EndIf}

  ${If} $IsUpdate == "1"
    IfFileExists "$INSTDIR\Nexthrum.exe" update_dir_ready
    ReadRegStr $R2 HKCU "${UNINSTALL_KEY}" "InstallLocation"
    StrCpy $R3 $R2 1 -1
    ${If} $R3 == "\"
      StrCpy $R2 $R2 -1
    ${EndIf}
    ${If} $R2 != ""
      IfFileExists "$R2\Nexthrum.exe" 0 update_dir_default
      StrCpy $INSTDIR $R2
      Goto update_dir_ready
    ${EndIf}
update_dir_default:
    StrCpy $INSTDIR "$LOCALAPPDATA\${APP_NAME}"
update_dir_ready:
  ${EndIf}
FunctionEnd

Function WaitForWritableApp
  StrCpy $WaitAttempts 0
wait_loop:
  IfFileExists "$INSTDIR\Nexthrum.exe" 0 wait_unlocked
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\Nexthrum.exe", i 0x40000000, i 0, p 0, i 3, i 0x80, p 0) p .r0'
  StrCmp $0 "-1" wait_locked wait_close_handle
wait_close_handle:
  System::Call 'kernel32::CloseHandle(p $0)'
  Goto wait_unlocked
wait_locked:
  IntOp $WaitAttempts $WaitAttempts + 1
  IntCmp $WaitAttempts 20 wait_ask wait_delay wait_ask
wait_delay:
  Sleep 250
  Goto wait_loop
wait_ask:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$INSTDIR\Nexthrum.exe is in use. Close Nexthrum and choose Retry, or Cancel to stop." /SD IDCANCEL IDRETRY wait_retry
  Abort "Installation cancelled: Nexthrum.exe is still in use."
wait_retry:
  StrCpy $WaitAttempts 0
  Goto wait_loop
wait_unlocked:
  Return
FunctionEnd

Function .onInstSuccess
  ${If} $IsRestart == "1"
    ${If} $AppLaunched != "1"
      IfFileExists "$INSTDIR\Nexthrum.exe" 0 instsuccess_done
      Exec '"$INSTDIR\Nexthrum.exe"'
      StrCpy $AppLaunched "1"
    ${EndIf}
  ${EndIf}
instsuccess_done:
FunctionEnd

Function LaunchAppFromFinish
  ${If} $AppLaunched == "1"
    Return
  ${EndIf}
  IfFileExists "$INSTDIR\Nexthrum.exe" 0 launch_finish_done
  Exec '"$INSTDIR\Nexthrum.exe"'
  StrCpy $AppLaunched "1"
launch_finish_done:
FunctionEnd

Section "${APP_NAME}" SecMain
  SectionIn RO
  SetShellVarContext current

  Call WaitForWritableApp

  SetOutPath "$INSTDIR"
install_copy_retry:
  ClearErrors
  File "/oname=Nexthrum.exe" "${SOURCE_EXE}"
  IfErrors 0 install_copy_done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Could not replace $INSTDIR\Nexthrum.exe. Close Nexthrum and choose Retry, or Cancel to stop." /SD IDCANCEL IDRETRY install_copy_retry
  Abort "Installation cancelled: Nexthrum.exe could not be replaced."
install_copy_done:
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\Nexthrum.exe"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\Nexthrum.exe"

  WriteRegStr HKCU "Software\Nexthrum" "InstallDir" "$INSTDIR"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\Nexthrum.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Function un.WaitForWritableApp
  StrCpy $UnWaitAttempts 0
un_wait_loop:
  IfFileExists "$INSTDIR\Nexthrum.exe" 0 un_wait_unlocked
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\Nexthrum.exe", i 0x40000000, i 0, p 0, i 3, i 0x80, p 0) p .r0'
  StrCmp $0 "-1" un_wait_locked un_wait_close_handle
un_wait_close_handle:
  System::Call 'kernel32::CloseHandle(p $0)'
  Goto un_wait_unlocked
un_wait_locked:
  IntOp $UnWaitAttempts $UnWaitAttempts + 1
  IntCmp $UnWaitAttempts 20 un_wait_ask un_wait_delay un_wait_ask
un_wait_delay:
  Sleep 250
  Goto un_wait_loop
un_wait_ask:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$INSTDIR\Nexthrum.exe is in use. Close Nexthrum and choose Retry, or Cancel to stop." /SD IDCANCEL IDRETRY un_wait_retry
  Abort "Uninstall cancelled: Nexthrum.exe is still in use."
un_wait_retry:
  StrCpy $UnWaitAttempts 0
  Goto un_wait_loop
un_wait_unlocked:
  Return
FunctionEnd

Section "Uninstall"
  SetShellVarContext current

  Call un.WaitForWritableApp

  IfFileExists "$INSTDIR\Nexthrum.exe" 0 un_delete_app_done
un_delete_app_retry:
  ClearErrors
  Delete "$INSTDIR\Nexthrum.exe"
  IfErrors 0 un_delete_app_done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Could not remove $INSTDIR\Nexthrum.exe. Close Nexthrum and choose Retry, or Cancel to stop." /SD IDCANCEL IDRETRY un_delete_app_retry
  Abort "Uninstall cancelled: Nexthrum.exe could not be removed."
un_delete_app_done:
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"
  ; Legacy Tauri NSIS installed a single shortcut with this name.
  Delete "$SMPROGRAMS\${APP_NAME}.lnk"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\Nexthrum"

  ; User data in %APPDATA%\Nexthrum and Credential Manager entries are kept.
SectionEnd
