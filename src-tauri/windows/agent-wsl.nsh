; The Agent installer requires a default Debian/Ubuntu WSL distribution.
!include "x64.nsh"

!macro NSIS_HOOK_PREINSTALL
  Push $0
  ${DisableX64FSRedirection}
  nsExec::ExecToLog /TIMEOUT=180000 '"$SYSDIR\wsl.exe" --user root --cd / --exec /bin/sh -c "if test -x /bin/bash && test -x /usr/bin/python3 && test -x /usr/bin/node && test -x /usr/bin/bwrap; then exit 0; fi; export DEBIAN_FRONTEND=noninteractive; /usr/bin/apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 update && /usr/bin/apt-get -o Acquire::Retries=1 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 install --yes --no-upgrade --no-install-recommends bash python3 nodejs bubblewrap && test -x /bin/bash && test -x /usr/bin/python3 && test -x /usr/bin/node && test -x /usr/bin/bwrap"'
  Pop $0
  ${EnableX64FSRedirection}
  StrCmp $0 "0" agent_wsl_ready
  DetailPrint "Agent WSL 工具准备失败，状态 $0"
  SetErrorLevel 1
  Abort "Agent 需要默认 Debian 或 Ubuntu WSL 发行版中的 Bash、Python、Node.js 和 bubblewrap。安装程序未能准备这些依赖。"
agent_wsl_ready:
  Pop $0
!macroend
