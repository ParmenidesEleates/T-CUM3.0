#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Instala T-CUM3.0 como servicio de systemd. El token nunca se pasa como argumento.
# Con --http el equipo no recibe el token.
set -euo pipefail
umask 077

readonly bin=/usr/local/bin/bot-discord
readonly unit=/etc/systemd/system/t-cum3.service
readonly mode_file=$unit.d/modo.conf
readonly env_file=/etc/t-cum3.env
# Carpeta del servicio. systemd la crea y le da acceso solo al bot.
readonly state=t-cum3
readonly cred=/etc/credstore.encrypted/t-cum3.discord_token
# Cifra los datos privados. Se conserva al actualizar.
readonly data_key=/etc/credstore.encrypted/t-cum3.data_key
readonly usage='Uso: instalar.sh [--http] [--sin-iniciar] [ejecutable] | --desinstalar'
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

fail() { echo "$1" >&2; exit 1; }

# Ejecuta un modo del bot sin privilegios y, si corresponde, con la credencial cifrada.
run_bot() {
    local credential=()
    if [[ $mode == run ]]; then
        credential=(-p "LoadCredentialEncrypted=discord_token:$cred"
            -p "LoadCredentialEncrypted=data_key:$data_key")
    fi
    systemd-run --quiet --wait --pipe --collect \
        -p DynamicUser=yes -p LimitCORE=0 -p "EnvironmentFile=$env_file" \
        "${credential[@]}" "$bin" "$1" </dev/null
}

uninstall() {
    systemctl disable --now t-cum3.service 2>/dev/null || true
    rm -f -- "$unit" "$mode_file" "$env_file" "$cred" "$data_key" "$bin"
    rm -rf -- "/var/lib/private/$state" "/var/lib/$state"
    if [[ -d $unit.d ]]; then rmdir --ignore-fail-on-non-empty -- "$unit.d"; fi
    systemctl daemon-reload
}

start=yes
mode=run
while [[ ${1:-} == --* ]]; do
    case "$1" in
    --desinstalar)
        [[ $EUID -eq 0 ]] || fail 'Ejecutá el instalador con sudo.'
        uninstall
        echo 'T-CUM3.0, su credencial y sus ajustes se eliminaron de este equipo.'
        exit 0 ;;
    --http) mode=serve ;;
    --sin-iniciar) start=no ;;
    *) fail "$usage" ;;
    esac
    shift
done
[[ $# -le 1 ]] || fail "$usage"
source_bin=${1:-$here/bot-discord}

[[ $EUID -eq 0 ]] || fail 'Ejecutá el instalador con sudo.'
command -v systemctl >/dev/null || fail 'Este sistema no usa systemd. Consultá docs/linux.md.'
version=$(systemctl --version | awk 'NR == 1 { print int($2) }')
[[ $version -ge 250 ]] || fail "Se necesita systemd 250 o posterior. Este equipo tiene $version."
[[ -f $source_bin ]] || fail "No se encontró el ejecutable en $source_bin."

# Nunca generar una clave nueva para archivos que necesitan la anterior.
if [[ $mode == run && ! -e $data_key ]]; then
    for data in "/var/lib/private/$state"/{cumples,soporte,accesos,historial,revisiones,sanciones,contencion,ingreso,comunidad,atencion}-*.bin; do
        [[ ! -f $data ]] || fail "Hay datos cifrados. Restaurá la clave original en $data_key antes de actualizar."
    done
fi

read -rp 'ID del servidor de Discord: ' guild
[[ $guild =~ ^[1-9][0-9]{0,19}$ ]] || fail 'Revisá el ID del servidor.'
if [[ $mode == serve ]]; then
    read -rp 'URL HTTPS de las fuentes de esta versión: ' source_url
    [[ -n $source_url ]] || fail 'El modo HTTP necesita la URL de las fuentes.'
    read -rp 'Clave pública de la aplicación: ' public_key
    [[ $public_key =~ ^[0-9a-fA-F]{64}$ ]] || fail 'Revisá la clave pública. No pegues el token.'
else
    read -rp 'URL HTTPS de las fuentes de esta versión (vacía para prueba privada): ' source_url
    read -rsp 'Token del bot (no se muestra): ' token
    echo
    [[ $token =~ ^[[:graph:]]+$ ]] || fail 'Falta el token o contiene espacios.'
fi
[[ -z $source_url || $source_url =~ ^https://[A-Za-z0-9._~/%+-]+$ ]] || fail 'Revisá la URL de las fuentes.'

install -Dm755 -- "$source_bin" "$bin"
install -Dm644 -- "$here/t-cum3.service" "$unit"
install -dm755 -- "$unit.d"
printf 'BOT_MODE=%s\nDISCORD_GUILD_ID=%s\nBOT_SOURCE_URL=%s\n' "$mode" "$guild" "$source_url" >"$env_file"
if [[ $mode == serve ]]; then
    printf 'DISCORD_PUBLIC_KEY=%s\n' "$public_key" >>"$env_file"
    # Una instalación anterior pudo guardar el token y los cumpleaños. Este modo no los usa.
    systemctl stop t-cum3.service 2>/dev/null || true
    rm -f -- "$cred" "/var/lib/private/$state"/cumples-*
    # El servicio HTTP no recibe la clave. Si hay casos, debe seguir siendo posible recuperarlos.
    if compgen -G "/var/lib/private/$state/soporte-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/accesos-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/revisiones-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/contencion-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/ingreso-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/comunidad-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/atencion-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/sanciones-*.bin" >/dev/null ||
        compgen -G "/var/lib/private/$state/historial-*.bin" >/dev/null; then
        echo 'Se conservaron los datos privados y la clave cifrada. El modo HTTP no gestiona su vencimiento.' >&2
    else
        rm -f -- "$data_key"
    fi
    # El proceso solo se comunica con el proxy local.
    printf '[Service]\nIPAddressDeny=any\nIPAddressAllow=localhost\n' >"$mode_file"
else
    install -dm700 -- "$(dirname -- "$cred")"
    printf '%s' "$token" | systemd-creds encrypt --name=discord_token - "$cred"
    unset token
    if [[ ! -e $data_key ]]; then
        od -An -N32 -tx1 /dev/urandom | tr -d ' \n' | systemd-creds encrypt --name=data_key - "$data_key"
    elif ! systemd-creds decrypt --name=data_key "$data_key" - >/dev/null; then
        fail "No se pudo abrir la clave en $data_key. Si la borrás, los datos cifrados se pierden."
    fi
    printf '[Service]\nLoadCredentialEncrypted=discord_token:%s\nLoadCredentialEncrypted=data_key:%s\nStateDirectory=%s\nStateDirectoryMode=0700\n' \
        "$cred" "$data_key" "$state" >"$mode_file"
fi
chmod 644 -- "$mode_file"
systemctl daemon-reload

run_bot check
if [[ $start == no ]]; then
    echo 'Instalado sin iniciar. Para activarlo ejecutá sudo systemctl enable --now t-cum3.'
    exit 0
fi
if [[ $mode == run ]]; then
    run_bot register || fail 'Registro fallido. Revisá el token y volvé a ejecutar el instalador.'
fi
systemctl enable t-cum3.service
systemctl restart t-cum3.service
echo 'Servicio iniciado. Consultá su estado con systemctl status t-cum3.'
