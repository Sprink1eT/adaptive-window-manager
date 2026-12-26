@echo off
setlocal DisableDelayedExpansion
if not "%~1"=="" exit /b 1
start "" "%~dp0AdaptiveWM.exe" --smart-tray
