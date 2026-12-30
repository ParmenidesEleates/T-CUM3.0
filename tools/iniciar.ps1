# SPDX-License-Identifier: AGPL-3.0-only
# Windows PowerShell 5.1. Las credenciales nunca se pasan como argumentos.
param([switch]$Reconfigurar, [switch]$SoloComprobar, [switch]$Automatico,
    [switch]$ActivarInicio, [switch]$DesactivarInicio)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este lanzador requiere Windows.' }
$root = Split-Path -Parent $PSScriptRoot
$bot = Join-Path $root 'target\release\bot-discord.exe'
$local = Join-Path $root '.local'
$file = Join-Path $local 'discord.credential.xml'
$keyFile = Join-Path $local 'datos.credential.xml'
$shortcut = Join-Path ([Environment]::GetFolderPath('Startup')) 'T-CUM3.0.lnk'
if ($DesactivarInicio) {
    if (Test-Path -LiteralPath $shortcut) { Remove-Item -LiteralPath $shortcut }
    Write-Host 'El bot ya no arranca al iniciar sesion en Windows.'
    exit 0
}
if (-not (Test-Path -LiteralPath $bot -PathType Leaf)) {
    throw 'Primero ejecuta cargo build --release --locked -p bot-discord en la carpeta del proyecto.'
}
if (($Automatico -or $ActivarInicio) -and -not (Test-Path -LiteralPath $file -PathType Leaf)) {
    throw 'Primero guarda la credencial con iniciar.cmd -Reconfigurar.'
}
if ($ActivarInicio) {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = Join-Path $root 'iniciar.cmd'
    $link.Arguments = '-Automatico'
    $link.WorkingDirectory = $root
    $link.WindowStyle = 7 # Minimizada, para poder detener el bot con Ctrl+C.
    $link.Save()
    Write-Host 'El bot arrancara al iniciar sesion en Windows. Para quitarlo usa iniciar.cmd -DesactivarInicio.'
    exit 0
}
if (-not $SoloComprobar -and (Get-Process -Name bot-discord -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq $bot })) {
    throw 'Ya hay una instancia activa. Detenela con Ctrl+C antes de iniciar otra.'
}

$env:BOT_SOURCE_URL = 'https://github.com/ParmenidesEleates/T-CUM3.0/releases/download/v0.4.0/T-CUM3.0-0.4.0-sources.zip'
$env:BOT_DATA_DIR = $local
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

# Clave que cifra los cumpleanos. Se crea una sola vez.
if (-not $SoloComprobar) {
    if (Test-Path -LiteralPath $keyFile -PathType Leaf) {
        try {
            $env:BOT_DATA_KEY = (Import-Clixml -LiteralPath $keyFile).GetNetworkCredential().Password
        } catch {
            throw 'No se pudo abrir la clave de los cumpleanos en .local\datos.credential.xml. Si la borras, las fechas guardadas se pierden.'
        }
    } else {
        $bytes = New-Object byte[] 32
        $random = [System.Security.Cryptography.RandomNumberGenerator]::Create()
        $random.GetBytes($bytes)
        $random.Dispose()
        $env:BOT_DATA_KEY = -join ($bytes | ForEach-Object { $_.ToString('x2') })
        [void][System.IO.Directory]::CreateDirectory($local)
        [PSCredential]::new('datos', (ConvertTo-SecureString $env:BOT_DATA_KEY -AsPlainText -Force)) |
            Export-Clixml -LiteralPath $keyFile
    }
}

try {
    $env:DISCORD_GUILD_ID = $credential.UserName
    $env:DISCORD_TOKEN = $credential.GetNetworkCredential().Password
    & $bot check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($SoloComprobar) { exit 0 }
    if ($Automatico) {
        # La red puede tardar en estar lista. Un cierre normal no se reintenta.
        $wait = 5
        while ($true) {
            $started = Get-Date
            & $bot run
            if ($LASTEXITCODE -eq 0) { exit 0 }
            if (((Get-Date) - $started).TotalMinutes -ge 10) { $wait = 5 }
            Write-Host "El bot se detuvo. Nuevo intento en $wait segundos."
            Start-Sleep -Seconds $wait
            $wait = [Math]::Min($wait * 2, 300)
        }
    }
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
    $env:BOT_DATA_KEY = $null
    $credential.Password.Dispose()
}
