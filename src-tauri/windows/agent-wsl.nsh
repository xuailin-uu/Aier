; WSL tools are checked by the Agent on demand. Installing the Windows app
; must not start a distribution as root or install its packages.
Var ToolboxInstallError
Var ToolboxPriorPath

!macro NSIS_HOOK_PREINSTALL
  DetailPrint "DeveloperToolbox checks its WSL tools when an Agent operation needs them."
!macroend

!macro DefineToolboxAssertStopped PREFIX
Function ${PREFIX}ToolboxAssertStopped
  nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
  Pop $0
  StrCmp $0 0 0 stopped
  MessageBox MB_ICONSTOP "Exit DeveloperToolbox from its tray menu, then run setup again." /SD IDOK
  SetErrorLevel 6
  Quit
stopped:
FunctionEnd
!macroend

!macro DefineToolboxInstallerSafety
Function ToolboxReadPreviousInstallPath
  ; Tauri records this concrete location in the current user's uninstall record.
  ReadRegStr $ToolboxPriorPath HKCU "${UNINSTKEY}" "InstallLocation"
  StrCmp $ToolboxPriorPath "" previous_legacy
  Push $R8
  StrCpy $R8 "$ToolboxPriorPath" 1
  StrCmp $R8 '$\"' 0 previous_ready
  StrCpy $ToolboxPriorPath "$ToolboxPriorPath" -1 1
previous_ready:
  Pop $R8
  Return
previous_legacy:
  ReadRegStr $ToolboxPriorPath HKCU "${MANUPRODUCTKEY}" ""
FunctionEnd

Function ToolboxValidateDirectory
  StrCpy $ToolboxInstallError ""
  StrCpy $0 "$INSTDIR" 2
  StrCmp $0 "\\" invalid
  ; NSIS GetFullPathName fails when the user selects a folder that does not exist.
  System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR",i ${NSIS_MAX_STRLEN},w .r0,p 0)i.r2'
  StrCmp $2 0 invalid
  IntCmp $2 ${NSIS_MAX_STRLEN} invalid 0 invalid
  ${GetRoot} "$0" $1
  StrCmp $1 "" invalid
  StrCpy $1 "$1\"
  StrCmp $0 $1 invalid
  System::Call 'kernel32::GetDriveTypeW(w r1)i.r2'
  IntCmp $2 3 +2 invalid invalid
  Call ToolboxReadPreviousInstallPath
  StrCmp $ToolboxPriorPath "" check_new
  System::Call 'kernel32::GetFullPathNameW(w "$ToolboxPriorPath",i ${NSIS_MAX_STRLEN},w .r2,p 0)i.r3'
  StrCmp $3 0 invalid
  IntCmp $3 ${NSIS_MAX_STRLEN} invalid 0 invalid
  StrCmp $0 $2 check_tree
  StrCpy $ToolboxInstallError "Use the previous installation location to repair or update DeveloperToolbox."
  Return

check_new:
  StrCmp $UpdateMode 1 invalid
  IfFileExists "$0\${MAINBINARYNAME}.exe" invalid
  IfFileExists "$0\uninstall.exe" invalid
  IfFileExists "$0\tools-desktop-agent-ts" invalid

check_tree:
  ; Protect Windows and user data even when setup can write there.
  StrLen $2 "$WINDIR"
  StrCpy $3 "$0" $2
  StrCmp $3 "$WINDIR" invalid
  StrLen $2 "$APPDATA"
  StrCpy $3 "$0" $2
  StrCmp $3 "$APPDATA" invalid
  StrLen $2 "$LOCALAPPDATA\${BUNDLEID}"
  StrCpy $3 "$0" $2
  StrCmp $3 "$LOCALAPPDATA\${BUNDLEID}" invalid

  StrCpy $2 "$0"
inspect_ancestor:
  System::Call 'kernel32::GetFileAttributesW(w r2)i.r3'
  IntCmp $3 -1 next_ancestor
  IntOp $4 $3 & 0x410
  IntCmp $4 0x10 next_ancestor invalid invalid
next_ancestor:
  StrCmp $2 $1 resources
  ${GetParent} "$2" $3
  StrCmp $3 "$2" resources
  StrCmp $3 "" resources
  StrCpy $2 "$3"
  Goto inspect_ancestor

resources:
  ; Validate nested directories that setup will open under an existing install.
  StrCpy $2 "$0\tools-desktop-agent-ts"
  Call ToolboxValidateResourceDirectory
  StrCmp $ToolboxInstallError "" 0 finished
  StrCpy $2 "$0\tools-desktop-agent-ts\skills-cli"
  Call ToolboxValidateResourceDirectory
  StrCmp $ToolboxInstallError "" 0 finished
  StrCpy $2 "$0\tools-desktop-agent-ts\skills-cli\bin"
  Call ToolboxValidateResourceDirectory
  StrCmp $ToolboxInstallError "" 0 finished
  StrCpy $2 "$0\licenses"
  Call ToolboxValidateResourceDirectory
  StrCmp $ToolboxInstallError "" 0 finished
  ; Available bytes divided by 1024 can be compared with Tauri's KiB estimate.
  System::Call 'kernel32::GetDiskFreeSpaceExW(w r1,*l .r3,p 0,p 0)i.r4'
  StrCmp $4 0 invalid
  System::Int64Op $3 / 1024
  Pop $3
  System::Int64Op $3 < ${ESTIMATEDSIZE}
  Pop $3
  StrCmp $3 0 store_path
  StrCpy $ToolboxInstallError "There is not enough free space on the installation drive."
  Return
store_path:
  StrCpy $INSTDIR "$0"
  Return

invalid:
  StrCpy $ToolboxInstallError "Choose a valid folder on a local fixed drive. Existing program files and redirected folders are protected."
finished:
FunctionEnd

Function ToolboxValidateResourceDirectory
  System::Call 'kernel32::GetFileAttributesW(w r2)i.r3'
  IntCmp $3 -1 resource_done
  IntOp $4 $3 & 0x410
  IntCmp $4 0x10 resource_done
  StrCpy $ToolboxInstallError "An existing resource path is redirected or is not a directory."
resource_done:
FunctionEnd

Function ToolboxDirectoryPre
  Call ToolboxReadPreviousInstallPath
  StrCmp $ToolboxPriorPath "" +3
    StrCpy $INSTDIR "$ToolboxPriorPath"
    Abort
  Call SkipIfPassive
FunctionEnd

Function ToolboxDirectoryLeave
  Call ToolboxValidateDirectory
  StrCmp $ToolboxInstallError "" +3
    MessageBox MB_ICONSTOP "$ToolboxInstallError"
    Abort
FunctionEnd

Function ToolboxCheckInstall
  Call ToolboxValidateDirectory
  StrCmp $ToolboxInstallError "" check_version
  MessageBox MB_ICONSTOP "$ToolboxInstallError" /SD IDOK
  SetErrorLevel 4
  Quit
check_version:
  ReadRegStr $0 HKCU "${UNINSTKEY}" "DisplayVersion"
  StrCmp $0 "" done
  nsis_tauri_utils::SemverCompare "${VERSION}" "$0"
  Pop $1
  StrCmp $1 "-1" 0 done
  MessageBox MB_ICONSTOP "A newer DeveloperToolbox version is already installed." /SD IDOK
  SetErrorLevel 5
  Quit
done:
FunctionEnd

!insertmacro DefineToolboxAssertStopped ""
!insertmacro DefineToolboxAssertStopped "un."
!macroend
