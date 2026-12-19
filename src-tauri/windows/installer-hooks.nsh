; Installer hooks of SoundHotkeys, wired in as `bundle.windows.nsis.installerHooks`
; (`docs/roadmaps/07-startup-and-window.md`).
;
; The autostart of the application is an entry of the current user, `HKCU\...\Run`, which the
; application itself writes and clears from its settings. The installer touches none of it
; while it installs or updates — the choice the user made, on the entry and on the switch of
; `StartupApproved\Run` with it, stands. Only an uninstall takes the entry away, and only the
; entry of this application: what else the user keeps in `Run` is theirs.
;
; The switch of `StartupApproved\Run` goes with the entry it belongs to: left behind, it
; would keep saying the entry is switched off — a reinstalled application would register its
; entry again and Windows would still show it as disabled. These keys of `HKCU` are not
; redirected for a 32-bit process, so the plain `HKCU` reaches them whatever the width of the
; uninstaller, as the application reaches them from Rust.

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SoundHotkeys"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "SoundHotkeys"
!macroend
