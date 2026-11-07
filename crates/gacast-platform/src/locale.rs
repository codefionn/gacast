//! The language of the operating system, as the system names it.

/// The OS language as the system writes it: `de_DE.UTF-8` from the environment on Linux and other Unix, a
/// BCP 47 tag such as `de-DE` on Windows and macOS. `None` when the system names none or only
/// the C locale. The caller negotiates it against the languages it has.
#[must_use]
pub fn system_locale() -> Option<String> {
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        locale_from(|name| std::env::var(name).ok())
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        sys_locale::get_locale().filter(|tag| !tag.trim().is_empty())
    }
}

/// The first of `LC_ALL`, `LC_MESSAGES` and `LANG` that names a language. An empty value and
/// the C and POSIX locales name none, so the next variable decides.
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
fn locale_from(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| {
            let value = get(name)?;
            let value = value.trim();
            let language = value.split(['.', '@']).next().unwrap_or(value);
            (!language.is_empty()
                && !language.eq_ignore_ascii_case("c")
                && !language.eq_ignore_ascii_case("posix"))
            .then(|| value.to_owned())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn lc_all_beats_lc_messages_beats_lang() {
        let pairs = [("LANG", "fr_FR.UTF-8"), ("LC_MESSAGES", "de_DE.UTF-8")];
        assert_eq!(locale_from(env(&pairs)).as_deref(), Some("de_DE.UTF-8"));
        let pairs = [("LC_ALL", "en_GB.UTF-8"), ("LC_MESSAGES", "de_DE.UTF-8")];
        assert_eq!(locale_from(env(&pairs)).as_deref(), Some("en_GB.UTF-8"));
    }

    #[test]
    fn the_c_locale_and_empty_values_name_no_language() {
        assert_eq!(locale_from(env(&[("LANG", "C")])), None);
        assert_eq!(locale_from(env(&[("LC_ALL", "POSIX")])), None);
        assert_eq!(
            locale_from(env(&[("LC_ALL", ""), ("LANG", "C.UTF-8")])),
            None
        );
        // A C value does not hide the next variable.
        let pairs = [("LC_ALL", "C"), ("LANG", "de_DE.UTF-8")];
        assert_eq!(locale_from(env(&pairs)).as_deref(), Some("de_DE.UTF-8"));
        assert_eq!(locale_from(env(&[])), None);
    }
}
