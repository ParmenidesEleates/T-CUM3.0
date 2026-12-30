@echo off
rem SPDX-License-Identifier: AGPL-3.0-only
setlocal
cd /d "%~dp0" || exit /b 1
set "BOT_SOURCE_URL="
set "DISCORD_TOKEN="
set "BOT_DATA_KEY="
set "BOT_DATA_DIR=%CD%\.local"
if not exist "target\release\bot-discord.exe" (
    echo Falta compilar el bot. Consulta docs\discord.md
    pause
    exit /b 1
)
echo Prueba privada. Se registraran los comandos en el servidor elegido.
powershell.exe -NoProfile -Command ^
  "$bot = '.\target\release\bot-discord.exe';" ^
  "$env:DISCORD_GUILD_ID = Read-Host 'ID del servidor';" ^
  "$secret = Read-Host 'Token del bot' -AsSecureString;" ^
  "try {" ^
  "  $env:DISCORD_TOKEN = [System.Net.NetworkCredential]::new('', $secret).Password;" ^
  "  foreach ($mode in 'check','register','run') {" ^
  "    & $bot $mode; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }" ^
  "  }" ^
  "} finally { $secret.Dispose(); $env:DISCORD_TOKEN = $null }"
if errorlevel 1 (
    pause
    exit /b 1
)
