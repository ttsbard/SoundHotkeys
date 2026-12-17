@echo off
SETLOCAL
CD /D "%~dp0\.."
where pwsh >nul 2>nul
if %ERRORLEVEL% EQU 0 (
    pwsh -NoProfile -ExecutionPolicy Bypass -File "scripts\build.ps1" -Mode release
) else (
    "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "scripts\build.ps1" -Mode release
)
ENDLOCAL & EXIT /B %ERRORLEVEL%
