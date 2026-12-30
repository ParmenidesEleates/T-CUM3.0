// SPDX-License-Identifier: AGPL-3.0-only
use std::{env, fs, net::SocketAddr, num::NonZeroU64, path::Path};

use serenity::{all::GuildId, interactions_endpoint::Verifier};
use url::Url;

// No implementar Debug. Este objeto contiene las credenciales de la conexión.
pub struct Config {
    pub token: String,
    pub guild: GuildId,
    pub source: Option<Url>,
}

// systemd entrega las credenciales descifradas en un directorio privado del servicio.
fn find_secret(from_env: String, name: &str, credentials: Option<&Path>) -> String {
    if !from_env.is_empty() {
        return from_env;
    }
    credentials
        .and_then(|dir| fs::read_to_string(dir.join(name)).ok())
        .map(|secret| secret.trim_end().to_owned())
        .unwrap_or_default()
}

fn load_secret(variable: &str, name: &str) -> String {
    let credentials = env::var_os("CREDENTIALS_DIRECTORY");
    find_secret(
        env::var(variable).unwrap_or_default(),
        name,
        credentials.as_deref().map(Path::new),
    )
}

fn load_token() -> String {
    load_secret("DISCORD_TOKEN", "discord_token")
}

/// Clave de las fechas de cumpleaños. Soporte deriva una clave independiente.
pub fn data_key() -> Result<[u8; 32], &'static str> {
    optional_data_key()?.ok_or("Falta la clave de datos.")
}

pub fn optional_data_key() -> Result<Option<[u8; 32]>, &'static str> {
    match load_secret("BOT_DATA_KEY", "data_key").as_str() {
        "" => Ok(None),
        key => parse_hex(key)
            .map(Some)
            .ok_or("La clave de datos para cumpleaños y soporte no es válida."),
    }
}

fn parse_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
}

fn parse_guild(guild: &str) -> Result<GuildId, &'static str> {
    guild
        .parse::<NonZeroU64>()
        .map(GuildId::from)
        .map_err(|_| "DISCORD_GUILD_ID debe ser un ID numérico positivo.")
}

fn parse_source(source: &str) -> Result<Url, &'static str> {
    const BAD_URL: &str = "BOT_SOURCE_URL debe apuntar por HTTPS al código de esta versión, sin credenciales ni parámetros.";
    let url = Url::parse(source).map_err(|_| BAD_URL)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.as_str().len() > 1024
        || source.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(BAD_URL);
    }
    Ok(url)
}

/// Configuración del modo HTTP. No contiene secretos.
pub struct HttpConfig {
    pub verifier: Verifier,
    pub guild: GuildId,
    pub source: Url,
    pub listen: SocketAddr,
}

impl HttpConfig {
    pub fn is_selected() -> bool {
        env::var_os("DISCORD_PUBLIC_KEY").is_some_and(|key| !key.is_empty())
    }

    pub fn load() -> Result<Self, &'static str> {
        Self::parse(
            &load_token(),
            &env::var("DISCORD_PUBLIC_KEY").unwrap_or_default(),
            &env::var("DISCORD_GUILD_ID").unwrap_or_default(),
            &env::var("BOT_SOURCE_URL").unwrap_or_default(),
            &env::var("BOT_LISTEN").unwrap_or_default(),
        )
    }

    fn parse(
        token: &str,
        key: &str,
        guild: &str,
        source: &str,
        listen: &str,
    ) -> Result<Self, &'static str> {
        if !token.is_empty() {
            return Err(
                "El modo HTTP no usa el token. Quitá DISCORD_TOKEN y la credencial de este equipo.",
            );
        }
        const BAD_KEY: &str = "DISCORD_PUBLIC_KEY debe ser la clave pública de la aplicación, de 64 dígitos hexadecimales.";
        let bytes = parse_hex(key).ok_or(BAD_KEY)?;
        let listen = if listen.is_empty() {
            "127.0.0.1:8787"
        } else {
            listen
        };
        Ok(Self {
            verifier: Verifier::try_new(bytes).map_err(|_| BAD_KEY)?,
            guild: parse_guild(guild)?,
            source: parse_source(source)?,
            listen: listen.parse().map_err(
                |_| "BOT_LISTEN debe ser una dirección y un puerto, como 127.0.0.1:8787.",
            )?,
        })
    }
}

impl Config {
    pub fn load() -> Result<Self, &'static str> {
        Self::parse(
            load_token(),
            &env::var("DISCORD_GUILD_ID").unwrap_or_default(),
            &env::var("BOT_SOURCE_URL").unwrap_or_default(),
        )
    }

    fn parse(token: String, guild: &str, source: &str) -> Result<Self, &'static str> {
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(
                "Falta DISCORD_TOKEN o la credencial discord_token, o contiene caracteres inválidos.",
            );
        }
        Ok(Self {
            token,
            guild: parse_guild(guild)?,
            source: match source {
                "" => None,
                source => Some(parse_source(source)?),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = "https://example.org/releases/1/source.zip";

    #[test]
    fn accepts_public_source_and_nonzero_id() {
        let cfg = Config::parse("test".into(), "42", SOURCE).unwrap();
        assert_eq!(cfg.guild.get(), 42);
        assert_eq!(cfg.source.unwrap().as_str(), SOURCE);
    }

    #[test]
    fn http_mode_needs_a_public_key_and_rejects_a_token() {
        let key = "67c6bd767ca099e79efac9fcce4d2022a63bf7dea780e7f3d813f694c1597089";
        let cfg = HttpConfig::parse("", key, "42", SOURCE, "").unwrap();
        assert_eq!(cfg.listen.to_string(), "127.0.0.1:8787");
        let error = HttpConfig::parse("secreto", key, "42", SOURCE, "").err();
        assert!(error.is_some_and(|text| text.contains("no usa el token")));
        for (key, guild, source, listen) in [
            ("", "42", SOURCE, ""),
            (&key[1..], "42", SOURCE, ""),
            (&key.replace("67", "+7"), "42", SOURCE, ""),
            (key, "0", SOURCE, ""),
            (key, "42", "", ""),
            (key, "42", SOURCE, "8787"),
        ] {
            assert!(HttpConfig::parse("", key, guild, source, listen).is_err());
        }
    }

    #[test]
    fn token_comes_from_the_environment_or_the_service_credential() {
        let dir = crate::fake::TestDir::new("credencial");
        fs::write(dir.join("discord_token"), "archivo\n").unwrap();
        let from_file = find_secret(String::new(), "discord_token", Some(&dir));
        let from_env = find_secret("entorno".into(), "discord_token", Some(&dir));
        fs::remove_file(dir.join("discord_token")).unwrap();
        assert_eq!(from_file, "archivo");
        assert_eq!(from_env, "entorno");
        assert_eq!(find_secret(String::new(), "discord_token", Some(&dir)), "");
        assert_eq!(find_secret(String::new(), "discord_token", None), "");
    }

    #[test]
    fn blank_url_selects_private_mode() {
        assert!(
            Config::parse("test".into(), "42", "")
                .unwrap()
                .source
                .is_none()
        );
    }

    #[test]
    fn rejects_missing_and_invalid_credentials_without_echoing_secrets() {
        for token in ["", "test token", "test\n"] {
            let Err(error) = Config::parse(token.into(), "42", SOURCE) else {
                panic!()
            };
            assert!(!error.contains("test"));
        }
        for id in ["", "-1", "0", "abc", "18446744073709551616"] {
            assert!(Config::parse("test".into(), id, SOURCE).is_err());
        }
    }

    #[test]
    fn source_must_be_suitable_for_sharing() {
        for source in [
            "file:///etc/file",
            "http://example.org",
            "https://name:secret@example.org",
            "https://example.org?key=secret",
            "https://example.org/#secret",
            "https://example.org/\n@everyone",
        ] {
            assert!(Config::parse("test".into(), "42", source).is_err());
        }
    }
}
