//! Which language the app speaks: the one chosen in Settings, else the desktop's language
//! (LANGUAGE, LC_ALL, LC_MESSAGES, LANG, as gettext reads them), else English.

use anl_core::i18n::Lang;

pub fn resolve(chosen: Option<Lang>) -> Lang {
    chosen.or_else(|| from_env(|k| std::env::var(k).ok())).unwrap_or(Lang::En)
}

fn from_env(get: impl Fn(&str) -> Option<String>) -> Option<Lang> {
    // LANGUAGE is a list ("tr:en") of wishes; the first one the app speaks wins.
    if let Some(list) = get("LANGUAGE").filter(|v| !v.is_empty()) {
        if let Some(l) = list.split(':').find_map(Lang::from_locale) {
            return Some(l);
        }
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| get(k).filter(|v| !v.is_empty()))
        .and_then(|v| Lang::from_locale(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn desktop_language_is_used() {
        assert_eq!(from_env(env(&[("LANG", "tr_TR.UTF-8")])), Some(Lang::Tr));
        assert_eq!(from_env(env(&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "fr_FR.UTF-8")])), Some(Lang::Fr));
        assert_eq!(from_env(env(&[("LANGUAGE", "de:es"), ("LANG", "tr_TR.UTF-8")])), Some(Lang::Es));
        assert_eq!(from_env(env(&[("LANG", "C.UTF-8")])), None);
        assert_eq!(resolve(Some(Lang::Fr)), Lang::Fr);
    }
}
