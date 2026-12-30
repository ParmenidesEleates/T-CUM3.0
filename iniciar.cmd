@echo off
rem SPDX-License-Identifier: AGPL-3.0-only
setlocal
cd /d "%~dp0" || exit /b 1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\iniciar.ps1" %*
if errorlevel 1 (
    pause
    exit /b 1
)
