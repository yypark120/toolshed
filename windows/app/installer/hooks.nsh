; Steps Toolshed adds to the installer Tauri generates (bundle > windows > nsis > installerHooks).

!include "WinVer.nsh"

!macro NSIS_HOOK_PREINSTALL
  ; Built for and tested on Windows 11 only (build 22000 and later).
  ${IfNot} ${AtLeastBuild} 22000
    MessageBox MB_ICONSTOP "Toolshed needs Windows 11." /SD IDOK
    Abort
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; A real uninstall, not the removal of the old version during an update: let the app take
  ; back what it registered outside its folder (link handler, File Explorer menu, Send to,
  ; launch at sign-in, PATH) while its program is still there to do it.
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\Toolshed.exe" --unregister'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; "Delete the application data" was ticked: Toolshed keeps its settings, downloaded models
  ; and its copy of FFmpeg in %APPDATA%\Toolshed, which the generated uninstaller doesn't know.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    RMDir /r "$APPDATA\Toolshed"
  ${EndIf}
!macroend
