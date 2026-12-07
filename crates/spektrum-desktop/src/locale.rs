//! 界面语言（UX-08）：没手动选过时跟随系统语言（按系统语言匹配 7 种受支持语言，匹配不到时
//! 按「中、英、韩、俄、德、西、日」顺序回落到简体中文）；在设置里手动选定任一语言后即固定使用，
//! 可随时切换（和 Web 端一致）。
//!
//! 界面文字放在 `locales/app.yml`（rust-i18n 的 YAML，写法和 gpui-kit 自己的语言文件相同），
//! 代码里用 `rust_i18n::t!` 取。语言是 rust-i18n 的全局设置，gpui-kit 组件自带的文字
//! （例如输入框的菜单）也跟着一起换。

/// 简体中文界面语言代码。
pub const CHINESE: &str = "zh-CN";
/// 英文界面语言代码。
pub const ENGLISH: &str = "en";
/// 韩语界面语言代码。
pub const KOREAN: &str = "ko";
/// 俄语界面语言代码。
pub const RUSSIAN: &str = "ru";
/// 德语界面语言代码。
pub const GERMAN: &str = "de";
/// 西班牙语界面语言代码。
pub const SPANISH: &str = "es";
/// 日语界面语言代码。
pub const JAPANESE: &str = "ja";

/// 全部受支持的语言代码，严格按「中、英、韩、俄、德、西、日」顺序排列。
#[cfg(test)]
pub const ALL_LOCALES: [&str; 7] = [CHINESE, ENGLISH, KOREAN, RUSSIAN, GERMAN, SPANISH, JAPANESE];

use crate::settings::LanguagePref;

/// 按用户设置定界面语言并生效，返回实际用的语言代码。启动时在打开任何窗口之前调用一次；
/// 设置里切换语言时再调用（调用方负责刷新菜单和窗口）。
pub fn apply(pref: LanguagePref) -> &'static str {
    let locale = resolve(pref);
    rust_i18n::set_locale(locale);
    log::info!("界面语言设置 {pref:?}，实际用 {locale}");
    locale
}

/// 设置对应的实际语言代码（跟随系统时按系统语言挑）。
pub fn resolve(pref: LanguagePref) -> &'static str {
    match pref {
        LanguagePref::System => pick(sys_locale::get_locale().as_deref()),
        LanguagePref::Chinese => CHINESE,
        LanguagePref::English => ENGLISH,
        LanguagePref::Korean => KOREAN,
        LanguagePref::Russian => RUSSIAN,
        LanguagePref::German => GERMAN,
        LanguagePref::Spanish => SPANISH,
        LanguagePref::Japanese => JAPANESE,
    }
}

/// 按系统语言主标签匹配受支持的 7 种语言；取不到或不在支持列表内时按顺序回落到首位 `zh-CN`。
fn pick(system: Option<&str>) -> &'static str {
    let Some(locale) = system else {
        return CHINESE;
    };
    let language = locale.split(['-', '_']).next().unwrap_or_default();
    if language.eq_ignore_ascii_case("zh") {
        CHINESE
    } else if language.eq_ignore_ascii_case("en") {
        ENGLISH
    } else if language.eq_ignore_ascii_case("ko") {
        KOREAN
    } else if language.eq_ignore_ascii_case("ru") {
        RUSSIAN
    } else if language.eq_ignore_ascii_case("de") {
        GERMAN
    } else if language.eq_ignore_ascii_case("es") {
        SPANISH
    } else if language.eq_ignore_ascii_case("ja") {
        JAPANESE
    } else {
        CHINESE
    }
}

/// Spektrum 官网地址（简体中文进根域，其余语言进英文页）。
pub fn website_url() -> &'static str {
    if &*rust_i18n::locale() == CHINESE {
        "https://spektrum.cam/"
    } else {
        "https://spektrum.cam/en/"
    }
}

#[cfg(test)]
mod tests;
