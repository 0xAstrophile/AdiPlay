; AdiPlay-Native installer (NSIS, per-user) — tanpa WebView2, satu EXE
Unicode True
RequestExecutionLevel user
Name "AdiPlay-Native"
OutFile "AdiPlay-Native-Setup.exe"
InstallDir "$LOCALAPPDATA\AdiPlay-Native"
Icon "assets\icon.ico"
UninstallIcon "assets\icon.ico"
Section "Install"
  SetOutPath "$INSTDIR"
  File "target\x86_64-pc-windows-msvc\release\AdiPlay-Native.exe"
  CreateShortcut "$DESKTOP\AdiPlay-Native.lnk" "$INSTDIR\AdiPlay-Native.exe" "" "$INSTDIR\AdiPlay-Native.exe" 0
  CreateDirectory "$SMPROGRAMS\AdiPlay-Native"
  CreateShortcut "$SMPROGRAMS\AdiPlay-Native\AdiPlay-Native.lnk" "$INSTDIR\AdiPlay-Native.exe" "" "$INSTDIR\AdiPlay-Native.exe" 0
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiPlay-Native" "DisplayName" "AdiPlay-Native"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiPlay-Native" "UninstallString" "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiPlay-Native" "DisplayIcon" "$INSTDIR\AdiPlay-Native.exe,0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiPlay-Native" "DisplayVersion" "3.2.0-native"
SectionEnd
Section "Uninstall"
  Delete "$INSTDIR\AdiPlay-Native.exe"
  Delete "$INSTDIR\Uninstall.exe"
  Delete "$DESKTOP\AdiPlay-Native.lnk"
  Delete "$SMPROGRAMS\AdiPlay-Native\AdiPlay-Native.lnk"
  RMDir "$SMPROGRAMS\AdiPlay-Native"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiPlay-Native"
SectionEnd
