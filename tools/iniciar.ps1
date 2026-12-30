# SPDX-License-Identifier: AGPL-3.0-only
# Windows PowerShell 5.1. Las credenciales nunca se pasan como argumentos.
param([switch]$Reconfigurar, [switch]$SoloComprobar)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este lanzador requiere Windows.' }
$root = Split-Path -Parent $PSScriptRoot
$bot = Join-Path $root 'target\release\bot-discord.exe'
$local = Join-Path $root '.local'
$file = Join-Path $local 'discord.credential.xml'
if (-not (Test-Path -LiteralPath $bot -PathType Leaf)) {
    throw 'Primero ejecuta cargo build --release --locked -p bot-discord en la carpeta del proyecto.'
}
if (-not $SoloComprobar -and (Get-Process -Name bot-discord -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq $bot })) {
    throw 'Ya hay una instancia activa. Detenela con Ctrl+C antes de iniciar otra.'
}

$env:BOT_SOURCE_URL = 'https://github.com/ParmenidesEleates/T-CUM3.0/releases/download/v0.1.1/T-CUM3.0-0.1.1-sources.zip'
$save = $false
if (-not $Reconfigurar -and (Test-Path -LiteralPath $file -PathType Leaf)) {
    try {
        $credential = Import-Clixml -LiteralPath $file
        if ($credential -isnot [PSCredential]) { throw 'Formato incorrecto.' }
    } catch {
        throw 'No se pudo abrir la credencial. Ejecuta iniciar.cmd -Reconfigurar.'
    }
} else {
    $guild = Read-Host 'ID del servidor de Discord'
    if ($guild -notmatch '^[1-9][0-9]{0,19}$') { throw 'Revisa el ID del servidor.' }
    $secret = Read-Host 'Token del bot' -AsSecureString
    $credential = [PSCredential]::new($guild, $secret)
    if (-not $SoloComprobar) {
        $save = (Read-Host 'Recordar el ID y guardar el token cifrado para este usuario de Windows [s/N]') -eq 's'
    }
}

try {
    $env:DISCORD_GUILD_ID = $credential.UserName
    $env:DISCORD_TOKEN = $credential.GetNetworkCredential().Password
    & $bot check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($SoloComprobar) { exit 0 }
    Write-Host "Modo servidor. Se registraran los comandos en $env:DISCORD_GUILD_ID."
    & $bot register
    if ($LASTEXITCODE -ne 0) { throw 'Registro fallido. Para cambiar la credencial usa iniciar.cmd -Reconfigurar.' }
    if ($save) {
        [void][System.IO.Directory]::CreateDirectory($local)
        $credential | Export-Clixml -LiteralPath $file
    }
    & $bot run
    exit $LASTEXITCODE
} finally {
    $env:DISCORD_TOKEN = $null
    $credential.Password.Dispose()
}
