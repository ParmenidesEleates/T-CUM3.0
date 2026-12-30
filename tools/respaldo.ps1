# SPDX-License-Identifier: AGPL-3.0-only
# Windows PowerShell 5.1. Copias sin conexion. Consulta docs/almacenamiento.md.
[CmdletBinding(PositionalBinding = $false)]
param(
    [Parameter(Position = 0)][string]$Accion,
    [string]$Servidor,
    [string]$Origen,
    [string]$Destino,
    [string]$ClaveXml
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este script requiere Windows.' }

# El hijo no comparte la ubicacion de PowerShell. Darle siempre rutas absolutas.
function Resolve-LocalPath([string]$Path, [string]$Name) {
    if ([string]::IsNullOrWhiteSpace($Path)) { throw "Falta -$Name." }
    $provider = $drive = $null
    $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath(
        $Path, [ref]$provider, [ref]$drive)
    if ($provider.Name -ne 'FileSystem') { throw "-$Name debe ser una ruta de archivos." }
    $full
}

# PowerShell 5.1 no protege bien las comillas ni la barra final al llamar a un ejecutable.
function ConvertTo-NativeArgument([string]$Value) {
    '"' + (($Value -replace '(\\*)"', '$1$1\"') -replace '(\\+)\z', '$1$1') + '"'
}

$id = [uint64]0
if ($Servidor -notmatch '\A[1-9][0-9]{0,19}\z' -or -not [uint64]::TryParse($Servidor, [ref]$id)) {
    throw 'Revisa -Servidor. Debe ser el ID numerico del servidor.'
}
$command = switch ($Accion) {
    'crear' { 'create' }
    'verificar' { 'verify' }
    'restaurar' { 'restore' }
    default { throw 'Elegi una accion: crear, verificar o restaurar.' }
}
$arguments = @('backup', $command, $Servidor, (Resolve-LocalPath $Origen 'Origen'))
if ($command -ne 'verify') {
    $arguments += Resolve-LocalPath $Destino 'Destino'
} elseif ($PSBoundParameters.ContainsKey('Destino')) {
    throw 'La accion verificar no usa -Destino.'
}

$bot = Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\bot-discord.exe'
if (-not (Test-Path -LiteralPath $bot -PathType Leaf)) {
    throw 'Primero ejecuta cargo build --release --locked -p bot-discord en la carpeta del proyecto.'
}

$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = $bot
$start.Arguments = ($arguments | ForEach-Object { ConvertTo-NativeArgument $_ }) -join ' '
$start.UseShellExecute = $false
# Entorno minimo. No entregar tokens, claves ni carpetas de la sesion del usuario.
$start.EnvironmentVariables.Clear()
$start.EnvironmentVariables['SystemRoot'] = $env:SystemRoot

if ($PSBoundParameters.ContainsKey('ClaveXml')) {
    $credential = $null
    try {
        $credential = Import-Clixml -LiteralPath (Resolve-LocalPath $ClaveXml 'ClaveXml')
        if ($credential -isnot [PSCredential]) { throw 'Formato incorrecto.' }
        $key = $credential.GetNetworkCredential().Password
        if ($key -notmatch '\A[0-9a-fA-F]{64}\z') { throw 'Clave invalida.' }
        $start.EnvironmentVariables['BOT_DATA_KEY'] = $key
    } catch {
        # El error original puede citar el contenido del archivo.
        throw 'No se pudo abrir la clave de datos. Usa el XML original con el mismo usuario de Windows.'
    } finally {
        $key = $null
        if ($credential -is [PSCredential]) { $credential.Password.Dispose() }
    }
}

try {
    $process = [System.Diagnostics.Process]::Start($start)
} catch {
    throw 'No se pudo ejecutar bot-discord.exe. Volve a compilarlo.'
} finally {
    $start.EnvironmentVariables.Clear()
}
$process.WaitForExit()
exit $process.ExitCode
