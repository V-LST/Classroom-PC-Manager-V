//! Only recognized system messages are translated; user text is left intact.
use vimora_ui::tr;

const MESSAGES: &[(&str, &str)] = &[
    (
        "VIMORA jarayoni to'xtatilgan edi va qayta ishga tushirildi",
        "The student program was stopped and restarted",
    ),
    (
        "Doimiy qulf holati saqlandi",
        "Persistent lock settings saved",
    ),
    (
        "Yuklash qulf siyosati saqlandi",
        "Startup lock policy saved",
    ),
    ("O'qituvchidan ajratildi", "Unpaired from the teacher"),
    (
        "UAC yoqildi — kompyuter qayta yuklangach kuchga kiradi",
        "UAC enabled; restart the computer to apply",
    ),
    (
        "UAC o'chirildi — kompyuter qayta yuklangach kuchga kiradi",
        "UAC disabled; restart the computer to apply",
    ),
    (
        "VIMORA o'chirilmoqda",
        "Student program removal in progress",
    ),
    ("VIMORA yangilanmoqda", "Student program update in progress"),
    ("Yangilanishlar tekshirilmoqda", "Checking for updates"),
    ("Yangilanishlar o'rnatilmoqda", "Installing updates"),
    ("Dasturlar ro'yxati olinmoqda", "Reading application list"),
    ("Dasturlar yangilanmoqda", "Updating applications"),
    ("Dastur o'chirilmoqda", "Removing application"),
    (
        "dasturlar: oq ro'yxat o'chirildi",
        "Application allowlist disabled",
    ),
    (
        "oq ro'yxat faqat Windows'da ishlaydi",
        "Application allowlist is only supported on Windows",
    ),
    (
        "eski o'qituvchi versiyasi: o'qituvchini yangilang",
        "Outdated teacher version: update the teacher program",
    ),
    ("xabar yetkazildi", "Message delivered"),
];

// Match complete, known templates, never replace words in paths or user text.
const PREFIXES: &[(&str, &str)] = &[
    ("ochildi: ", "Opened: {value}"),
    ("Opened: ", "Opened: {value}"),
    ("ishga tushdi: ", "Started: {value}"),
    ("Started: ", "Started: {value}"),
    ("saqlandi: ", "Saved: {value}"),
    ("Saved: ", "Saved: {value}"),
];

pub fn localize(message: String) -> String {
    let message = localize_with(message, tr);
    vimora_ui::system_text::localize(&message, vimora_ui::i18n::lang() == vimora_ui::Lang::Ru)
}

fn localize_with(message: String, translate: impl Fn(&'static str) -> &'static str) -> String {
    for &(legacy, english) in MESSAGES {
        if message == legacy || message == english {
            return translate(english).to_string();
        }
    }
    for &(prefix, key) in PREFIXES {
        if let Some(value) = message.strip_prefix(prefix) {
            return translate(key).replace("{value}", value);
        }
    }
    for (legacy_prefix, legacy_suffix, current, key) in [
        (
            "faqat ",
            " ta dasturga ruxsat",
            "Allowed applications: ",
            "Allowed applications: {n}",
        ),
        (
            "",
            " ta dastur bloklandi",
            "Blocked applications: ",
            "Blocked applications: {n}",
        ),
    ] {
        let count = message.strip_prefix(current).or_else(|| {
            message
                .strip_prefix(legacy_prefix)?
                .strip_suffix(legacy_suffix)
        });
        if let Some(n) = count.filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return translate(key).replace("{n}", n);
        }
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_and_current_messages_match() {
        for &(old, new) in MESSAGES {
            assert_eq!(localize(old.into()), localize(new.into()));
        }
    }
    #[test]
    fn known_messages_have_real_translations_in_both_languages() {
        for russian in [false, true] {
            let translate = |key| {
                let row = crate::i18n_table::ROWS
                    .iter()
                    .find(|row| row.0 == key)
                    .unwrap_or_else(|| panic!("missing system translation: {key}"));
                if russian {
                    row.2
                } else {
                    row.1
                }
            };
            for &(old, current) in MESSAGES {
                assert_eq!(localize_with(old.into(), translate), translate(current));
                assert_eq!(localize_with(current.into(), translate), translate(current));
            }
            for (old, current, key, value) in [
                (
                    "ochildi: https://example.org/o'chir",
                    "Opened: https://example.org/o'chir",
                    "Opened: {value}",
                    "https://example.org/o'chir",
                ),
                (
                    "saqlandi: C:\\Учебные файлы\\x.txt",
                    "Saved: C:\\Учебные файлы\\x.txt",
                    "Saved: {value}",
                    "C:\\Учебные файлы\\x.txt",
                ),
                (
                    "ishga tushdi: example.exe",
                    "Started: example.exe",
                    "Started: {value}",
                    "example.exe",
                ),
                (
                    "faqat 12 ta dasturga ruxsat",
                    "Allowed applications: 12",
                    "Allowed applications: {n}",
                    "12",
                ),
                (
                    "7 ta dastur bloklandi",
                    "Blocked applications: 7",
                    "Blocked applications: {n}",
                    "7",
                ),
            ] {
                let expected = translate(key)
                    .replace("{value}", value)
                    .replace("{n}", value);
                assert_eq!(localize_with(old.into(), translate), expected);
                assert_eq!(localize_with(current.into(), translate), expected);
            }
            for text in [
                "faqat custom ta dasturga ruxsat",
                "C:\\saqlandi: file",
                "Laptop: custom text",
            ] {
                assert_eq!(localize_with(text.into(), translate), text);
            }
        }
    }

    #[test]
    fn unknown_and_user_text_are_not_rewritten() {
        for text in [
            "Laptop: custom text",
            "C:\\Doimiy qulf holati saqlandi",
            "",
            "My question?",
        ] {
            assert_eq!(localize(text.into()), text);
        }
    }
}
