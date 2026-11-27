; 换代安装钩子：先结束旧版 Electron 进程并静默跑它的卸载器，
; 再让 Tauri 安装器把新文件铺到同一目录（%LOCALAPPDATA%\Programs\Something）。
; 用户数据在 %APPDATA%\Something，卸载器不会删（deleteAppDataOnUninstall=false），换了宿主也不丢。
!macro NSIS_HOOK_PREINSTALL
  nsExec::Exec 'taskkill /F /IM Something.exe'
  StrCpy $0 "$LOCALAPPDATA\Programs\Something\Uninstall Something.exe"
  IfFileExists "$0" 0 something_preinstall_done
  nsExec::Exec '"$0" /S'
  Sleep 2500
  something_preinstall_done:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; 安装完不自动拉起，交给用户从开始菜单或桌面图标打开
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'taskkill /F /IM Something.exe'
!macroend
