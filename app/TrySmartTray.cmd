@echo off
setlocal EnableExtensions DisableDelayedExpansion
rem Only support a direct, argument-free launch. Never expand batch arguments.
set "CMDCMDLINE="
set "entry=%~f0"
set "name=%~nx0"
setlocal EnableDelayedExpansion
set "line=!CMDCMDLINE!"
set "tail=!line:*/c =!"
if /i "!tail!"=="!line!" exit /b 1
rem Explorer normally wraps the quoted path and one trailing space.
set quoted="!entry!"
set shell="!quoted! "
set wrapped="!quoted!"
if /i "!tail!"=="!shell!" goto run
if /i "!tail!"=="!wrapped!" goto run
if /i "!tail!"=="!quoted!" goto run
if /i "!tail!"=="!entry!" goto run
if /i "!tail!"=="!name!" goto run
if /i "!tail!"==".\!name!" goto run
exit /b 1

:run
endlocal
start "" "%~dp0AdaptiveWM.exe" --smart-tray --trial
