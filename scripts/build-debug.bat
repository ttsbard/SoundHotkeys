@echo off
SETLOCAL
CD /D "%~dp0\.."
where pwsh >nul 2>nul
if %ERRORLEVEL% EQU 0 (
    pwsh -NoProfile -ExecutionPolicy Bypass -File "scripts\build.ps1" -Mode debug
) else (
    "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "scripts\build.ps1" -Mode debug
)
ENDLOCAL & EXIT /B %ERRORLEVEL%
