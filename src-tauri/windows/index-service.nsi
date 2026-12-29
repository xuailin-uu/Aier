; Embedded machine component. No user-supplied service name, path or payload.
Unicode true
RequestExecutionLevel admin
SilentInstall silent
Name "Aier 文件索引服务"
OutFile "${OUTPUT}"
!include FileFunc.nsh
!include LogicLib.nsh
!define APPDIR "$PROGRAMFILES64\Aier Index Service"
!define EXE "${APPDIR}\aier-index-service.exe"
!define SERVICE "AierIndexJournal"
!define SERVICEKEY "SYSTEM\CurrentControlSet\Services\${SERVICE}"
!define OWNERS "Software\Aier\IndexService\Installations"
Var Owner
Var Ticket
Var Stage

Section
  SetRegView 64
  SetErrorLevel 1
  ${GetParameters} $0
  ${GetOptions} $0 "/OWNER=" $Owner
  StrLen $1 $Owner
  IntCmp $1 38 0 failed failed
  ${GetOptions} $0 "/TICKET=" $Ticket
  StrLen $1 $Ticket
  IntCmp $1 38 0 failed failed
  ; Serialize installers from different interactive sessions.
  System::Call 'kernel32::CreateMutexW(p 0,i 0,w "Global\AierIndexJournalSetup")p.r1 ?e'
  Pop $2
  StrCmp $1 0 failed
  StrCmp $2 183 failed
  ReadRegStr $3 HKLM "${SERVICEKEY}" "ImagePath"
  ReadRegStr $4 HKLM "${OWNERS}" "$Owner"
  System::Call 'kernel32::GetFileAttributesW(w "${APPDIR}")i.r5'
  StrCmp $5 -1 directory_ok
  IntOp $5 $5 & 0x410
  IntCmp $5 0x10 directory_ok failed failed
directory_ok:
  ClearErrors
  ${GetOptions} $0 "/REMOVE" $1
  IfErrors install
  StrCmp $4 "" done
  ; The last registered per-user installation removes the shared service.
  EnumRegValue $1 HKLM "${OWNERS}" 0
  StrCmp $1 "" failed
  StrCmp $1 "$Owner" 0 forget
  EnumRegValue $1 HKLM "${OWNERS}" 1
  StrCmp $1 "" 0 forget
  StrCmp $3 "" cleanup
  StrCmp $3 '"${EXE}"' 0 failed
  nsExec::ExecToStack '"$SYSDIR\sc.exe" delete ${SERVICE}'
  Pop $1
  Pop $2
  StrCmp $1 0 0 failed
cleanup:
  Delete /REBOOTOK "${EXE}"
  RMDir /REBOOTOK "${APPDIR}"
forget:
  DeleteRegValue HKLM "${OWNERS}" "$Owner"
  DeleteRegKey /ifempty HKLM "${OWNERS}"
  DeleteRegKey /ifempty HKLM "Software\Aier\IndexService"
  Goto done

install:
  ; Never take ownership of a foreign service or an unrecognized folder.
  StrCmp $3 "" fresh
  StrCmp $3 '"${EXE}"' 0 failed
  EnumRegValue $1 HKLM "${OWNERS}" 0
  StrCmp $1 "" failed
  Goto extract
fresh:
  IfFileExists "${APPDIR}\." failed
  ClearErrors
  CreateDirectory "${APPDIR}"
  IfErrors failed
extract:
  ClearErrors
  SetOutPath "${APPDIR}"
  IfErrors failed
  GetTempFileName $Stage "${APPDIR}"
  IfErrors failed
  File "/oname=$Stage" "${BINARY}"
  IfErrors rollback
  ; Updating in place preserves the existing executable on a sharing violation.
  System::Call 'kernel32::MoveFileExW(w "$Stage",w "${EXE}",i 9)i.r1'
  StrCmp $1 0 rollback
  StrCmp $3 "" 0 register_owner
  System::Call 'advapi32::OpenSCManagerW(p 0,p 0,i 3)p.r0'
  StrCmp $0 0 remove_new
  StrCpy $4 '"${EXE}"'
  System::Call 'advapi32::CreateServiceW(p r0,w "${SERVICE}",w "Aier Index Journal",i 0xF01FF,i 16,i 3,i 1,w r4,p 0,p 0,p 0,p 0,p 0)p.r1'
  System::Call 'advapi32::CloseServiceHandle(p r0)'
  StrCmp $1 0 remove_new
  nsExec::ExecToStack '"$SYSDIR\sc.exe" sdset ${SERVICE} "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;LCRP;;;IU)"'
  Pop $2
  Pop $0
  StrCmp $2 0 register_owner
  Goto unregister
register_owner:
  ClearErrors
  WriteRegStr HKLM "${OWNERS}" "$Owner" "$Ticket"
  IfErrors registration_failed
  StrCmp $3 "" 0 done
  System::Call 'advapi32::CloseServiceHandle(p r1)'
  Goto done
registration_failed:
  StrCmp $3 "" 0 failed
unregister:
  System::Call 'advapi32::DeleteService(p r1)'
  System::Call 'advapi32::CloseServiceHandle(p r1)'
remove_new:
  Delete "${EXE}"
rollback:
  Delete "$Stage"
  StrCmp $3 "" 0 failed
  SetOutPath "$TEMP"
  RMDir "${APPDIR}"
failed:
  SetErrorLevel 1
  Quit
done:
  SetErrorLevel 0
SectionEnd
