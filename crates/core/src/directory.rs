// SPDX-License-Identifier: AGPL-3.0-only
//! Guía de una comunidad. Los canales y roles son números opacos: el adaptador decide cuáles
//! puede ver cada persona.

pub const MAX_CHANNELS: usize = 25;
pub const MAX_ROLES: usize = 15;
pub const MAX_RESOURCES: usize = 15;
pub const MAX_LANGUAGES: usize = 25;
/// Largos en unidades UTF-16.
pub const MAX_RULES: usize = 800;
pub const MAX_NOTE: usize = 80;
pub const MAX_NAME: usize = 40;
pub const MAX_LINK: usize = 300;
/// Idioma de respaldo.
pub const DEFAULT_LANGUAGE: &str = "es";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub note: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Resource {
    pub name: String,
    pub link: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Directory {
    /// Vacío si no se cargó.
    pub rules: String,
    pub rules_channel: Option<u64>,
    pub channels: Vec<Entry>,
    pub team: Vec<Entry>,
    pub resources: Vec<Resource>,
    /// Idioma y texto de orientación.
    pub languages: Vec<(String, String)>,
}

/// No queda lugar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Full;

fn put<T>(
    list: &mut Vec<T>,
    item: T,
    max: usize,
    same: impl Fn(&T, &T) -> bool,
) -> Result<(), Full> {
    if let Some(old) = list.iter_mut().find(|old| same(old, &item)) {
        *old = item;
        return Ok(());
    }
    if list.len() >= max {
        return Err(Full);
    }
    list.push(item);
    Ok(())
}

fn fits(text: &str, max: usize) -> bool {
    text.encode_utf16().count() <= max
}

impl Directory {
    /// Agrega un canal o reemplaza su descripción.
    pub fn put_channel(&mut self, entry: Entry) -> Result<(), Full> {
        put(&mut self.channels, entry, MAX_CHANNELS, |a, b| a.id == b.id)
    }

    pub fn put_role(&mut self, entry: Entry) -> Result<(), Full> {
        put(&mut self.team, entry, MAX_ROLES, |a, b| a.id == b.id)
    }

    pub fn put_resource(&mut self, resource: Resource) -> Result<(), Full> {
        put(&mut self.resources, resource, MAX_RESOURCES, |a, b| {
            a.name.to_lowercase() == b.name.to_lowercase()
        })
    }

    pub fn put_language(&mut self, language: &str, text: String) -> Result<(), Full> {
        let entry = (language.to_owned(), text);
        put(&mut self.languages, entry, MAX_LANGUAGES, |a, b| a.0 == b.0)
    }

    /// Orientación para un idioma como `pt-BR`. Prueba el código completo, después la lengua y
    /// por último el respaldo.
    pub fn orientation(&self, locale: &str) -> Option<&str> {
        let language = locale.split('-').next().unwrap_or_default();
        [locale, language, DEFAULT_LANGUAGE]
            .into_iter()
            .find_map(|wanted| {
                let found = self.languages.iter().find(|(key, _)| key == wanted);
                found.map(|(_, text)| text.as_str())
            })
    }

    /// Lo que se puede leer de un archivo.
    pub fn is_valid(&self) -> bool {
        fn unique<T, K: Ord>(list: &[T], max: usize, key: impl Fn(&T) -> K) -> bool {
            let mut keys: Vec<_> = list.iter().map(key).collect();
            keys.sort_unstable();
            list.len() <= max && keys.windows(2).all(|pair| pair[0] != pair[1])
        }
        let note = |entry: &Entry| entry.id != 0 && fits(&entry.note, MAX_NOTE);
        let resource = |item: &Resource| {
            !item.name.is_empty() && fits(&item.name, MAX_NAME) && fits(&item.link, MAX_LINK)
        };
        let language = |(key, text): &(String, String)| {
            !key.is_empty() && key.len() <= 8 && !text.is_empty() && fits(text, MAX_RULES)
        };
        fits(&self.rules, MAX_RULES)
            && self.rules_channel != Some(0)
            && unique(&self.channels, MAX_CHANNELS, |entry| entry.id)
            && unique(&self.team, MAX_ROLES, |entry| entry.id)
            && unique(&self.resources, MAX_RESOURCES, |r| r.name.to_lowercase())
            && unique(&self.languages, MAX_LANGUAGES, |(key, _)| key.clone())
            && self.channels.iter().chain(&self.team).all(note)
            && self.resources.iter().all(resource)
            && self.languages.iter().all(language)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64) -> Entry {
        Entry {
            id,
            note: format!("nota {id}"),
        }
    }

    #[test]
    fn each_language_falls_back_to_spanish() {
        let mut directory = Directory::default();
        assert_eq!(directory.orientation("en-US"), None);
        for (key, text) in [("en", "hello"), ("pt-BR", "olá"), ("zh-CN", "你好")] {
            directory.put_language(key, text.into()).unwrap();
        }
        assert_eq!(directory.orientation("fr"), None);
        directory.put_language("es", "hola".into()).unwrap();
        for (locale, text) in [
            ("en-US", "hello"),
            ("en-GB", "hello"),
            ("pt-BR", "olá"),
            ("zh-TW", "hola"),
            ("zh-CN", "你好"),
            ("es-419", "hola"),
            ("fr", "hola"),
            ("", "hola"),
        ] {
            assert_eq!(directory.orientation(locale), Some(text), "{locale}");
        }
    }

    #[test]
    fn entries_are_replaced_and_the_limit_only_stops_new_ones() {
        let mut directory = Directory::default();
        for id in 1..=MAX_CHANNELS as u64 {
            directory.put_channel(entry(id)).unwrap();
        }
        assert_eq!(directory.put_channel(entry(999)), Err(Full));
        let changed = Entry {
            id: 3,
            note: "otra".into(),
        };
        assert_eq!(directory.put_channel(changed.clone()), Ok(()));
        assert_eq!(directory.channels[2], changed);
        let resource = |name: &str| Resource {
            name: name.into(),
            link: "https://a.example".into(),
        };
        directory.put_resource(resource("Wiki")).unwrap();
        directory.put_resource(resource("WIKI")).unwrap();
        assert_eq!(directory.resources.len(), 1);
        assert!(directory.is_valid());
    }

    #[test]
    fn a_file_beyond_the_limits_is_not_valid() {
        let long = |max: usize| "🎂".repeat(max / 2 + 1);
        for break_it in [
            (|d, _| d.rules = "ñ".repeat(MAX_RULES + 1)) as fn(&mut Directory, String),
            |d, _| d.rules_channel = Some(0),
            |d, _| d.channels = vec![entry(1), entry(1)],
            |d, _| d.team = vec![entry(0)],
            |d, long| d.team = vec![Entry { id: 1, note: long }],
            |d, _| d.channels = (1..=26).map(entry).collect(),
            |d, _| d.languages = vec![("es".into(), String::new())],
            |d, _| d.resources = vec![Resource::default()],
        ] {
            let mut directory = Directory::default();
            assert!(directory.is_valid());
            break_it(&mut directory, long(MAX_NOTE));
            assert!(!directory.is_valid(), "{directory:?}");
        }
    }
}
