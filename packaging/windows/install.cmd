@echo off
rem KeyCloak for OBS Studio: double-click this to install the plugin from this folder. Drag the folder of a portable
rem OBS Studio onto it to install into that one. What it does is in install-portable.ps1.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-portable.ps1" %*
set result=%errorlevel%
echo.
pause
exit /b %result%
