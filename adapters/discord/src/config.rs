// SPDX-License-Identifier: AGPL-3.0-only
use std::{env, fs, num::NonZeroU64, path::Path};

use serenity::all::GuildId;
use url::Url;

// No implementar Debug. Este objeto contiene las credenciales de la conexión.
pub struct Config {
    pub token: String,
    pub guild: GuildId,
    pub source: Option<Url>,
}

// systemd entrega la credencial descifrada en un directorio privado del servicio.
fn find_token(from_env: String, credentials: Option<&Path>) -> String {
    if !from_env.is_empty() {
        return from_env;
    }
    credentials
        .and_then(|dir| fs::read_to_string(dir.join("discord_token")).ok())
        .map(|token| token.trim_end().to_owned())
        .unwrap_or_default()
}

impl Config {
    pub fn load() -> Result<Self, &'static str> {
        let credentials = env::var_os("CREDENTIALS_DIRECTORY");
        Self::parse(
            find_token(
                env::var("DISCORD_TOKEN").unwrap_or_default(),
                credentials.as_deref().map(Path::new),
            ),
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
        let guild = guild
            .parse::<NonZeroU64>()
            .map(GuildId::from)
            .map_err(|_| "DISCORD_GUILD_ID debe ser un ID numérico positivo.")?;
        if source.is_empty() {
            return Ok(Self {
                token,
                guild,
                source: None,
            });
        }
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
        Ok(Self {
            token,
            guild,
            source: Some(url),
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
    fn token_comes_from_the_environment_or_the_service_credential() {
        let dir = env::temp_dir().join(format!("bot-credencial-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("discord_token"), "archivo\n").unwrap();
        let from_file = find_token(String::new(), Some(&dir));
        let from_env = find_token("entorno".into(), Some(&dir));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(from_file, "archivo");
        assert_eq!(from_env, "entorno");
        assert_eq!(find_token(String::new(), Some(&dir)), "");
        assert_eq!(find_token(String::new(), None), "");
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
