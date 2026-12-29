; Keep the UI, user profile and application uninstaller per-user. Only the
; embedded helper receives elevation. Verify its result independently of UAC.
!define INDEX_OWNERS "Software\Aier\IndexService\Installations"
Var IndexOwner
Var IndexTicket
!macro AierIndexComponent ACTION
  ReadRegStr $IndexOwner HKCU "${UNINSTKEY}" "IndexOwner"
  !if "${ACTION}" == "install"
    ${If} $IndexOwner == ""
      System::Call 'ole32::CoCreateGuid(g .r0)i.r1'
      StrCmp $1 0 0 index_failed
      StrCpy $IndexOwner $0
      ClearErrors
      WriteRegStr HKCU "${UNINSTKEY}" "IndexOwner" "$IndexOwner"
      IfErrors index_failed
    ${EndIf}
  !else
    StrCmp $IndexOwner "" index_done
    ReadRegStr $0 HKLM "${INDEX_OWNERS}" "$IndexOwner"
    StrCmp $0 "" index_done
  !endif
  ; Accept only a canonical GUID from the per-user registry.
  StrCpy $0 $IndexOwner 36 1
  System::Call 'rpcrt4::UuidFromStringW(w r0,g .r1)i.r2'
  StrCmp $2 0 0 index_failed
  StrCmp $IndexOwner $1 0 index_failed
  System::Call 'ole32::CoCreateGuid(g .r0)i.r1'
  StrCmp $1 0 0 index_failed
  StrCpy $IndexTicket $0
  InitPluginsDir
  ClearErrors
  File "/oname=$PLUGINSDIR\AierIndexServiceSetup.exe" "${INDEX_SETUP}"
  IfErrors index_failed
  !if "${ACTION}" == "install"
    DetailPrint "Installing Aier Index Journal..."
    ExecShellWait "runas" "$PLUGINSDIR\AierIndexServiceSetup.exe" "/S /OWNER=$IndexOwner /TICKET=$IndexTicket" SW_HIDE
    IfErrors index_failed
    ReadRegStr $0 HKLM "${INDEX_OWNERS}" "$IndexOwner"
    StrCmp $0 $IndexTicket 0 index_failed
    ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\AierIndexJournal" "ImagePath"
    StrCmp $0 '"$PROGRAMFILES64\Aier Index Service\aier-index-service.exe"' 0 index_failed
    IfFileExists "$PROGRAMFILES64\Aier Index Service\aier-index-service.exe" index_done
  !else
    ExecShellWait "runas" "$PLUGINSDIR\AierIndexServiceSetup.exe" "/S /REMOVE /OWNER=$IndexOwner /TICKET=$IndexTicket" SW_HIDE
    IfErrors index_failed
    ReadRegStr $0 HKLM "${INDEX_OWNERS}" "$IndexOwner"
    StrCmp $0 "" index_done
  !endif
index_failed:
  MessageBox MB_ICONSTOP "Aier 文件索引服务操作未完成。请确认 Windows 管理员授权并重试。" /SD IDOK
  SetErrorLevel 7
  Quit
index_done:
!macroend
