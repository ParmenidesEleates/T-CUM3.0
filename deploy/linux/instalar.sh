#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Instala T-CUM3.0 como servicio de systemd. El token nunca se pasa como argumento.
set -euo pipefail
umask 077

readonly bin=/usr/local/bin/bot-discord
readonly unit=/etc/systemd/system/t-cum3.service
readonly env_file=/etc/t-cum3.env
readonly cred=/etc/credstore.encrypted/t-cum3.discord_token
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

fail() { echo "$1" >&2; exit 1; }

# Ejecuta un modo del bot sin privilegios y con la credencial cifrada.
run_bot() {
    systemd-run --quiet --wait --pipe --collect \
        -p DynamicUser=yes -p LimitCORE=0 -p "EnvironmentFile=$env_file" \
        -p "LoadCredentialEncrypted=discord_token:$cred" \
        "$bin" "$1" </dev/null
}

start=yes
case "${1:-}" in
    --desinstalar)
        [[ $EUID -eq 0 ]] || fail 'Ejecutá el instalador con sudo.'
        systemctl disable --now t-cum3.service 2>/dev/null || true
        rm -f -- "$unit" "$env_file" "$cred" "$bin"
        systemctl daemon-reload
        echo 'T-CUM3.0 y su credencial se eliminaron de este equipo.'
        exit 0 ;;
    --sin-iniciar) start=no; shift ;;
esac
[[ $# -le 1 ]] || fail 'Uso: instalar.sh [--sin-iniciar] [ejecutable] | --desinstalar'
source_bin=${1:-$here/bot-discord}

[[ $EUID -eq 0 ]] || fail 'Ejecutá el instalador con sudo.'
command -v systemctl >/dev/null || fail 'Este sistema no usa systemd. Consultá docs/linux.md.'
version=$(systemctl --version | awk 'NR == 1 { print int($2) }')
[[ $version -ge 250 ]] || fail "Se necesita systemd 250 o posterior. Este equipo tiene $version."
[[ -f $source_bin ]] || fail "No se encontró el ejecutable en $source_bin."

read -rp 'ID del servidor de Discord: ' guild
[[ $guild =~ ^[1-9][0-9]{0,19}$ ]] || fail 'Revisá el ID del servidor.'
read -rp 'URL HTTPS de las fuentes de esta versión (vacía para prueba privada): ' source_url
[[ -z $source_url || $source_url =~ ^https://[A-Za-z0-9._~/%+-]+$ ]] || fail 'Revisá la URL de las fuentes.'
read -rsp 'Token del bot (no se muestra): ' token
echo
[[ $token =~ ^[[:graph:]]+$ ]] || fail 'Falta el token o contiene espacios.'

install -Dm755 -- "$source_bin" "$bin"
install -Dm644 -- "$here/t-cum3.service" "$unit"
printf 'DISCORD_GUILD_ID=%s\nBOT_SOURCE_URL=%s\n' "$guild" "$source_url" >"$env_file"
install -dm700 -- "$(dirname -- "$cred")"
printf '%s' "$token" | systemd-creds encrypt --name=discord_token - "$cred"
unset token
systemctl daemon-reload

run_bot check
if [[ $start == no ]]; then
    echo 'Instalado sin iniciar. Para activarlo ejecutá sudo systemctl enable --now t-cum3.'
    exit 0
fi
run_bot register || fail 'Registro fallido. Revisá el token y volvé a ejecutar el instalador.'
systemctl enable t-cum3.service
systemctl restart t-cum3.service
echo 'Servicio iniciado. Consultá su estado con systemctl status t-cum3.'
