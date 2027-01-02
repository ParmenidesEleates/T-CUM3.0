# SPDX-License-Identifier: AGPL-3.0-only
# Windows PowerShell 5.1. Las credenciales nunca se pasan como argumentos.
param([switch]$Reconfigurar, [switch]$SoloComprobar, [switch]$Automatico,
    [switch]$ActivarInicio, [switch]$DesactivarInicio, [switch]$MostrarFuente)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este lanzador requiere Windows.' }
$root = Split-Path -Parent $PSScriptRoot
$bot = Join-Path $root 'target\release\bot-discord.exe'
$local = Join-Path $root '.local'
$file = Join-Path $local 'discord.credential.xml'
$keyFile = Join-Path $local 'datos.credential.xml'
$shortcut = Join-Path ([Environment]::GetFolderPath('Startup')) 'T-CUM3.0.lnk'
if ($DesactivarInicio -and -not $MostrarFuente) {
    if (Test-Path -LiteralPath $shortcut) { Remove-Item -LiteralPath $shortcut }
    Write-Host 'El bot ya no arranca al iniciar sesion en Windows.'
    exit 0
}
if (-not (Test-Path -LiteralPath $bot -PathType Leaf)) {
    throw 'Primero ejecuta cargo build --release --locked -p bot-discord en la carpeta del proyecto.'
}

# Los ejecutables anteriores a --version se identifican por su SHA-256 local.
# Nunca deducir la version instalada de los archivos del checkout.
$hash = (Get-FileHash -LiteralPath $bot -Algorithm SHA256).Hash
$legacy = Join-Path $root "target\release\fuentes\$hash.version"
if (Test-Path -LiteralPath $legacy -PathType Leaf) {
    $version = (Get-Content -LiteralPath $legacy -Raw -Encoding Ascii).Trim()
    if ($version -notin '0.3.0', '0.4.0') { throw 'Version anterior desconocida.' }
} else {
    $version = & $bot --version
    if ($LASTEXITCODE -ne 0 -or $version -isnot [string] -or $version -notmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') {
        throw 'No se reconoce una version oficial. Consulta docs/discord.md o usa prueba.cmd en privado.'
    }
}
$source = "https://github.com/ParmenidesEleates/T-CUM3.0/releases/download/v$version/T-CUM3.0-$version-sources.zip"
if ($MostrarFuente) {
    Write-Output $source
    exit 0
}

function Assert-BotUnchanged {
    if ((Get-FileHash -LiteralPath $bot -Algorithm SHA256).Hash -ne $hash) {
        throw 'El ejecutable cambio. Abri iniciar.cmd para registrar los comandos de la nueva version.'
    }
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

$env:BOT_SOURCE_URL = $source
$env:BOT_DATA_DIR = $local
# Este lanzador siempre usa Gateway. No hereda claves de otra instancia HTTP o de systemd.
$env:DISCORD_PUBLIC_KEY = $null
$env:CREDENTIALS_DIRECTORY = $null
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

# Clave de los datos privados. Se crea una sola vez.
$env:BOT_DATA_KEY = $null
if (-not $SoloComprobar -and $version -ne '0.3.0') {
    if (Test-Path -LiteralPath $keyFile -PathType Leaf) {
        try {
            $env:BOT_DATA_KEY = (Import-Clixml -LiteralPath $keyFile).GetNetworkCredential().Password
            if ($env:BOT_DATA_KEY -notmatch '\A[0-9a-fA-F]{64}\z') { throw 'Clave invalida.' }
        } catch {
            $env:BOT_DATA_KEY = $null
            Write-Warning 'No se pudo abrir la clave de los datos privados. Recupera .local\datos.credential.xml. Continuo sin cumpleanos, soporte, accesos ni historial.'
        }
    } elseif ((Test-Path -LiteralPath $local -PathType Container) -and
        (Get-ChildItem -LiteralPath $local -File -Force |
            Where-Object { $_.Name -match '\A(cumples|soporte|accesos|historial|revisiones|sanciones|contencion|ingreso|comunidad|atencion)-.*\.bin\z' } |
            Select-Object -First 1)) {
        Write-Warning 'Ya hay datos cifrados. Recupera .local\datos.credential.xml para habilitar los cumpleanos, el soporte, los accesos y el historial. No se creo otra clave.'
    } else {
        $bytes = New-Object byte[] 32
        $random = [System.Security.Cryptography.RandomNumberGenerator]::Create()
        $random.GetBytes($bytes)
        $random.Dispose()
        $env:BOT_DATA_KEY = -join ($bytes | ForEach-Object { $_.ToString('x2') })
        [void][System.IO.Directory]::CreateDirectory($local)
        [PSCredential]::new('datos', (ConvertTo-SecureString $env:BOT_DATA_KEY -AsPlainText -Force)) |
            Export-Clixml -LiteralPath $keyFile -NoClobber
    }
}

try {
    Assert-BotUnchanged
    $env:DISCORD_GUILD_ID = $credential.UserName
    $env:DISCORD_TOKEN = $credential.GetNetworkCredential().Password
    & $bot check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    if ($SoloComprobar) { exit 0 }
    if ($Automatico) {
        # La red puede tardar en estar lista. Un cierre normal no se reintenta.
        $wait = 5
        while ($true) {
            Assert-BotUnchanged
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
    Assert-BotUnchanged
    & $bot register
    if ($LASTEXITCODE -ne 0) { throw 'Registro fallido. Para cambiar la credencial usa iniciar.cmd -Reconfigurar.' }
    if ($save) {
        [void][System.IO.Directory]::CreateDirectory($local)
        $credential | Export-Clixml -LiteralPath $file
    }
    Assert-BotUnchanged
    & $bot run
    exit $LASTEXITCODE
} finally {
    $env:DISCORD_TOKEN = $null
    $env:BOT_DATA_KEY = $null
    $credential.Password.Dispose()
}
