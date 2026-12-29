Unicode True
!include "MUI2.nsh"

Name "WinTaskbarMonitor ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\WinTaskbarMonitor"
InstallDirRegKey HKCU "Software\WinTaskbarMonitor" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\win-taskbar-monitor.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

VIProductVersion "${APP_VERSION_4}"
VIFileVersion "${APP_VERSION_4}"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "ProductName" "win-taskbar-monitor"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "FileDescription" "Windows 11 任务栏系统状态栏安装程序"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "CompanyName" "qianxiaer"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=${LANG_SIMPCHINESE} "LegalCopyright" "qianxiaer"

Section "MainSection" SEC01
  SetShellVarContext current

  nsExec::ExecToLog 'taskkill /F /IM win-taskbar-monitor.exe'
  Pop $0
  Sleep 300

  SetOutPath "$INSTDIR"
  File "/oname=win-taskbar-monitor.exe" "${EXE_PATH}"
  Delete "$INSTDIR\win-taskbar-monitor.exe.old"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\WinTaskbarMonitor" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "DisplayName" "Windows 11 任务栏系统状态栏 (WinTaskbarMonitor)"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "Publisher" "qianxiaer"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "DisplayIcon" "$INSTDIR\win-taskbar-monitor.exe"
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\WinTaskbarMonitor"
  CreateShortCut "$SMPROGRAMS\WinTaskbarMonitor\WinTaskbarMonitor.lnk" "$INSTDIR\win-taskbar-monitor.exe"
  CreateShortCut "$SMPROGRAMS\WinTaskbarMonitor\卸载 WinTaskbarMonitor.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

Section "Uninstall"
  SetShellVarContext current

  nsExec::ExecToLog 'taskkill /F /IM win-taskbar-monitor.exe'
  Pop $0
  Sleep 300

  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "WinTaskbarMonitor"

  Delete "$INSTDIR\win-taskbar-monitor.exe"
  Delete "$INSTDIR\win-taskbar-monitor.exe.old"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\WinTaskbarMonitor\WinTaskbarMonitor.lnk"
  Delete "$SMPROGRAMS\WinTaskbarMonitor\卸载 WinTaskbarMonitor.lnk"
  RMDir "$SMPROGRAMS\WinTaskbarMonitor"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinTaskbarMonitor"
  DeleteRegKey HKCU "Software\WinTaskbarMonitor"
SectionEnd
