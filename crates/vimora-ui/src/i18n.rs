//! English and Russian interface translations.
//!
//! Uzbek source strings remain stable lookup keys (gettext style), not a selectable language.
//! Each app installs one table of `(source, en, ru)` rows at start-up. Old `uz` settings are
//! accepted for compatibility and displayed in English. Missing rows never expose source text.
//!
//! Context prefixes distinguish meanings, e.g. `tr("unlock|Ochish")` looks up "Unlock".
//! Strings with values use named placeholders filled by [`tf!`](crate::tf).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Lang {
    /// Legacy persisted value. Keep its position and spelling for existing settings.
    #[serde(rename = "uz")]
    Uz,
    #[serde(rename = "en")]
    En,
    #[default]
    #[serde(rename = "ru")]
    Ru,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Ru];

    /// Normalize a legacy language without invalidating saved settings.
    pub const fn supported(self) -> Self {
        match self {
            Lang::Uz => Lang::En,
            other => other,
        }
    }

    /// "en" / "ru", including for legacy settings and installer arguments.
    pub fn code(self) -> &'static str {
        match self {
            Lang::Uz | Lang::En => "en",
            Lang::Ru => "ru",
        }
    }

    /// The language's own name (shown in the picker regardless of the current language).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Uz | Lang::En => "English",
            Lang::Ru => "Русский",
        }
    }

    /// Best guess from the OS locale (`LANG`, `LC_ALL`, …); English otherwise.
    pub fn detect() -> Lang {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        Self::from_locale(&locale)
    }

    fn from_locale(locale: &str) -> Lang {
        if locale.to_ascii_lowercase().starts_with("ru") {
            Lang::Ru
        } else {
            Lang::En
        }
    }
}

/// One translation row: stable source key, English, Russian.
pub type Row = (&'static str, &'static str, &'static str);

static LANG: AtomicU8 = AtomicU8::new(Lang::Ru as u8);
static TABLE: OnceLock<HashMap<&'static str, (&'static str, &'static str)>> = OnceLock::new();

/// Installs the app's translation table (once, at start-up).
pub fn install(rows: &'static [Row]) {
    let _ = TABLE.set(
        rows.iter()
            .map(|(source, en, ru)| (*source, (*en, *ru)))
            .collect(),
    );
}

pub fn set_lang(l: Lang) {
    LANG.store(l.supported() as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        2 => Lang::Ru,
        _ => Lang::En,
    }
}

/// The source key's text in the current supported language.
pub fn tr(source: &'static str) -> &'static str {
    let l = lang();
    match TABLE.get().and_then(|t| t.get(source)) {
        Some((en, ru)) => match l {
            Lang::Ru => ru,
            _ => en,
        },
        None => {
            missing(source);
            match l {
                Lang::Ru => "Перевод недоступен",
                _ => "Translation unavailable",
            }
        }
    }
}

/// Debug aid: `VIMORA_I18N_MISSING=1` prints each untranslated string once.
fn missing(source: &'static str) {
    use std::sync::Mutex;
    static SEEN: OnceLock<Mutex<std::collections::HashSet<&'static str>>> = OnceLock::new();
    if std::env::var_os("VIMORA_I18N_MISSING").is_none() {
        return;
    }
    let seen = SEEN.get_or_init(Default::default);
    if seen.lock().unwrap().insert(source) {
        eprintln!("i18n: missing {source:?}");
    }
}

/// Translated text with named placeholders: `tf!("{n} ta kompyuter", n = count)`.
#[macro_export]
macro_rules! tf {
    ($s:literal $(, $k:ident = $v:expr)* $(,)?) => {{
        #[allow(unused_mut)]
        let mut out = $crate::i18n::tr($s).to_string();
        $( out = out.replace(concat!("{", stringify!($k), "}"), &($v).to_string()); )*
        out
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    static ROWS: &[Row] = &[
        ("{n} ta kompyuter", "{n} computers", "{n} компьютеров"),
        ("unlock|Ochish", "Unlock", "Разблокировать"),
    ];

    #[test]
    fn lookup_and_legacy_fallback_use_supported_languages_only() {
        install(ROWS);
        set_lang(Lang::En);
        assert_eq!(crate::tf!("{n} ta kompyuter", n = 3), "3 computers");
        assert_eq!(tr("yo'q"), "Translation unavailable");
        assert_eq!(tr("unlock|Ochish"), "Unlock");
        set_lang(Lang::Ru);
        assert_eq!(tr("unlock|Ochish"), "Разблокировать");
        assert_eq!(tr("yo'q"), "Перевод недоступен");
        set_lang(Lang::Uz);
        assert_eq!(lang(), Lang::En);
        assert_eq!(tr("unlock|Ochish"), "Unlock");
        assert_eq!(crate::tf!("{n} ta kompyuter", n = 3), "3 computers");
    }

    #[test]
    fn supported_languages_and_locale_defaults() {
        assert_eq!(Lang::ALL, [Lang::En, Lang::Ru]);
        assert_eq!(Lang::default(), Lang::Ru);
        assert_eq!(Lang::Uz.supported(), Lang::En);
        assert_eq!(Lang::Uz.code(), "en");
        assert_eq!(Lang::Uz.native_name(), "English");
        for locale in ["", "C", "uz_UZ.UTF-8", "en_US.UTF-8", "de_DE"] {
            assert_eq!(Lang::from_locale(locale), Lang::En);
        }
        for locale in ["ru", "ru_RU.UTF-8", "RU-ru"] {
            assert_eq!(Lang::from_locale(locale), Lang::Ru);
        }
    }
}
