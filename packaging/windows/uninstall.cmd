@echo off
rem KeyCloak for OBS Studio: double-click this to remove the plugin again. Drag the folder of a portable OBS Studio
rem onto it to remove it from that one. What it does is in install-portable.ps1.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-portable.ps1" -Uninstall %*
set result=%errorlevel%
echo.
pause
exit /b %result%
