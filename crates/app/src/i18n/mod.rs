//! UI strings in French and English: a key → string table per language.
//!
//! Every string the UI shows goes through [`I18n::t`] (or [`I18n::tf`] with `{name}`
//! placeholders). Keys are dotted, e.g. `nav.home`. A missing key shows the key itself, and a
//! test checks that every key used in the sources exists in both tables. What only holds on
//! Windows has another wording for Linux, in the `LINUX` table of each language.
mod en;
mod fr;

use dz_core::settings::Language;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// The language to show for a setting; `System` follows the OS locale (French when it is
    /// French, English otherwise).
    pub fn resolve(setting: Language) -> Self {
        match setting {
            Language::French => Lang::Fr,
            Language::English => Lang::En,
            Language::System => Self::from_locale(sys_locale::get_locale().as_deref()),
        }
    }

    pub fn from_locale(locale: Option<&str>) -> Self {
        match locale {
            Some(l) if l.to_ascii_lowercase().starts_with("fr") => Lang::Fr,
            _ => Lang::En,
        }
    }

    fn strings(self, windows: bool) -> HashMap<&'static str, &'static str> {
        let (strings, linux) = match self {
            Lang::Fr => (fr::STRINGS, fr::LINUX),
            Lang::En => (en::STRINGS, en::LINUX),
        };
        let linux = if windows { &[] } else { linux };
        // The last one stays.
        strings.iter().chain(linux).copied().collect()
    }

    fn table(self) -> &'static HashMap<&'static str, &'static str> {
        static FR: OnceLock<HashMap<&str, &str>> = OnceLock::new();
        static EN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
        match self {
            Lang::Fr => FR.get_or_init(|| self.strings(cfg!(windows))),
            Lang::En => EN.get_or_init(|| self.strings(cfg!(windows))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I18n {
    pub lang: Lang,
}

impl I18n {
    pub fn new(lang: Lang) -> Self {
        Self { lang }
    }

    /// The string for `key`, or the key itself when it is missing.
    pub fn t(&self, key: &'static str) -> &'static str {
        match self.lang.table().get(key) {
            Some(s) => s,
            None => {
                tracing::warn!(key, "missing translation");
                key
            }
        }
    }

    /// The string for `key` with each `{name}` replaced by its value.
    pub fn tf(&self, key: &'static str, args: &[(&str, &str)]) -> String {
        let mut s = self.t(key).to_owned();
        for (name, value) in args {
            s = s.replace(&format!("{{{name}}}"), value);
        }
        s
    }

    /// "3 titres" / "1 titre".
    pub fn count(&self, n: usize, one: &'static str, many: &'static str) -> String {
        let n_str = n.to_string();
        self.tf(if n == 1 { one } else { many }, &[("n", &n_str)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn keys(table: &[(&'static str, &'static str)]) -> BTreeSet<&'static str> {
        table.iter().map(|(k, _)| *k).collect()
    }

    fn placeholders(s: &str) -> BTreeSet<String> {
        s.split('{')
            .skip(1)
            .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_owned()))
            .collect()
    }

    #[test]
    fn tables_have_the_same_keys() {
        let fr = keys(fr::STRINGS);
        let en = keys(en::STRINGS);
        let only_fr: Vec<_> = fr.difference(&en).collect();
        let only_en: Vec<_> = en.difference(&fr).collect();
        assert!(only_fr.is_empty(), "missing in en.rs: {only_fr:?}");
        assert!(only_en.is_empty(), "missing in fr.rs: {only_en:?}");
        assert_eq!(fr.len(), fr::STRINGS.len(), "duplicate key in fr.rs");
        assert_eq!(en.len(), en::STRINGS.len(), "duplicate key in en.rs");
    }

    /// Whatever the system the tests run on.
    #[test]
    fn nothing_says_windows_on_linux() {
        // Of settings that are only shown on Windows.
        let hidden = [
            "settings.audio.exclusive_desc",
            "settings.title_bar_desc",
            "settings.title_bar_unavailable",
        ];
        for lang in [Lang::Fr, Lang::En] {
            for (key, text) in lang.strings(false) {
                let windows = ["Windows", "WASAPI", ".exe"]
                    .iter()
                    .any(|w| text.contains(w));
                assert_eq!(windows, hidden.contains(&key), "{key}: {text}");
            }
        }
        let strings = Lang::Fr.strings(true);
        let start = strings["settings.system.start_with_windows"];
        assert_eq!(start, "Lancer au démarrage de Windows");
    }

    #[test]
    fn the_wording_for_linux_replaces_strings_that_exist() {
        let (fr_all, en_all) = (Lang::Fr.strings(true), Lang::En.strings(true));
        assert_eq!(keys(fr::LINUX), keys(en::LINUX));
        assert_eq!(keys(fr::LINUX).len(), fr::LINUX.len(), "duplicate key");
        for (linux, all) in [(fr::LINUX, fr_all), (en::LINUX, en_all)] {
            for (key, text) in linux {
                assert_eq!(placeholders(text), placeholders(all[key]), "{key}");
            }
        }
    }

    #[test]
    fn placeholders_match_and_nothing_is_empty() {
        let en: HashMap<_, _> = en::STRINGS.iter().copied().collect();
        for (key, fr) in fr::STRINGS {
            let en = en[key];
            assert_eq!(
                placeholders(fr),
                placeholders(en),
                "placeholders differ for {key}"
            );
            assert!(!fr.is_empty() && !en.is_empty(), "empty string for {key}");
        }
    }

    /// Every dotted string literal of the sources is a key of the tables, and every key of the
    /// tables is used: keys also travel through helpers and `if`s, so this looks at literals
    /// rather than at calls of `t`.
    #[test]
    fn used_keys_and_tables_match() {
        let fr = keys(fr::STRINGS);
        let mut used = BTreeSet::new();
        let mut stack = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    if !path.ends_with("i18n") {
                        stack.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    used.extend(key_literals(&text));
                }
            }
        }
        let missing: Vec<_> = used.iter().filter(|k| !fr.contains(k.as_str())).collect();
        let unused: Vec<_> = fr.iter().filter(|k| !used.contains(**k)).collect();
        assert!(
            missing.is_empty(),
            "keys missing from the tables: {missing:#?}"
        );
        assert!(unused.is_empty(), "keys nothing uses: {unused:#?}");
    }

    /// String literals shaped like `group.name`.
    fn key_literals(text: &str) -> Vec<String> {
        let word = |w: &str| {
            !w.is_empty()
                && w.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        };
        text.split('"')
            .filter(|s| {
                s.contains('.')
                    && s.starts_with(|c: char| c.is_ascii_lowercase())
                    && s.split('.').all(word)
            })
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn locale_resolution() {
        assert_eq!(Lang::from_locale(Some("fr-FR")), Lang::Fr);
        assert_eq!(Lang::from_locale(Some("fr_CA")), Lang::Fr);
        assert_eq!(Lang::from_locale(Some("en-US")), Lang::En);
        assert_eq!(Lang::from_locale(None), Lang::En);
        assert_eq!(Lang::resolve(Language::French), Lang::Fr);
    }

    #[test]
    fn formatting() {
        let i = I18n::new(Lang::En);
        assert_eq!(i.count(1, "count.tracks_one", "count.tracks"), "1 track");
        assert_eq!(i.count(3, "count.tracks_one", "count.tracks"), "3 tracks");
    }
}
