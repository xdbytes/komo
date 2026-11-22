//! 语言文件的检查：代码里用到的键中英都有，两种语言的键和占位符一致，写法守规矩。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::{CHINESE, ENGLISH, pick};

#[test]
fn follows_the_system_language() {
    for chinese in ["zh", "zh-CN", "zh-Hans-CN", "zh-Hant-TW", "zh_TW", "ZH-hk"] {
        assert_eq!(pick(Some(chinese)), CHINESE, "{chinese}");
    }
    for other in ["en", "en-US", "ja-JP", "fr", "zu", ""] {
        assert_eq!(pick(Some(other)), ENGLISH, "{other}");
    }
    assert_eq!(pick(None), ENGLISH);
}

/// 一种语言的全部条目：键 → 文字。
fn messages(locale: &str) -> BTreeMap<String, String> {
    crate::_rust_i18n_backend()
        .messages_for_locale(locale)
        .unwrap_or_else(|| panic!("语言文件里没有 {locale}"))
        .into_iter()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

/// 文字里的占位符名（`%{name}` 里的 `name`）。
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split("%{")
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name))
        .collect()
}

#[test]
fn both_languages_have_the_same_keys_and_placeholders() {
    let chinese = messages(CHINESE);
    let english = messages(ENGLISH);
    assert!(!chinese.is_empty());
    assert_eq!(
        chinese.keys().collect::<Vec<_>>(),
        english.keys().collect::<Vec<_>>(),
        "中英的键不一样"
    );
    for (key, zh) in &chinese {
        let en = &english[key];
        assert_eq!(
            placeholders(zh),
            placeholders(en),
            "{key} 的占位符中英不一样"
        );
        for text in [zh, en] {
            assert!(!text.trim().is_empty(), "{key} 是空的");
            assert!(
                !text.contains("..."),
                "{key} 用了三个点，应该用 “…”：{text}"
            );
        }
        assert!(
            !en.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "{key} 的英文里有汉字：{en}"
        );
    }
}

/// 代码里 `t!("…")` 用到的键，从源文件里找出来。
fn keys_used_in_source() -> BTreeSet<String> {
    fn visit(dir: &Path, keys: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, keys);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                for (at, _) in source.match_indices("t!(") {
                    // 只认 `t!(` 本身，不认 `format!(`、`print!(` 这些结尾也是 t 的宏。
                    let previous = source[..at].chars().next_back();
                    if previous.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let rest = source[at + 3..].trim_start();
                    if let Some(rest) = rest.strip_prefix('"')
                        && let Some((key, _)) = rest.split_once('"')
                        && !key.is_empty()
                        && key.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || "_.".contains(c)
                        })
                    {
                        keys.insert(key.to_string());
                    }
                }
            }
        }
    }
    let mut keys = BTreeSet::new();
    visit(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut keys,
    );
    keys
}

#[test]
fn every_key_used_in_code_is_translated() {
    let used = keys_used_in_source();
    assert!(
        used.len() > 10,
        "只找到 {} 个键，扫描源文件的写法可能坏了",
        used.len()
    );
    let backend = crate::_rust_i18n_backend();
    for key in &used {
        for locale in [CHINESE, ENGLISH] {
            assert!(
                backend.translate(locale, key).is_some(),
                "代码用到的 {key} 在语言文件里没有 {locale}"
            );
        }
    }
    // 反过来：语言文件里没人用的条目。
    let unused: Vec<_> = messages(CHINESE)
        .into_keys()
        .filter(|key| !used.contains(key))
        .collect();
    assert!(
        unused.is_empty(),
        "语言文件里有代码没用到的条目：{unused:?}"
    );
}

#[test]
fn placeholders_are_filled() {
    let text = rust_i18n::t!(
        "photo_error.too_large",
        locale = ENGLISH,
        width = 20000,
        height = 10000,
        max = 16384
    );
    assert_eq!(
        text,
        "The photo is 20000×10000, larger than this GPU can handle (16384×16384)."
    );
}
