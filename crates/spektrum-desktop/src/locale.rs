//! 界面语言（UX-08）：没手动选过时跟随系统语言（系统是中文时用中文，其他情况用英文）；
//! 在设置里手动选了简体中文或英文后就固定用所选语言，可随时切换（和 Web 端一致）。
//!
//! 界面文字放在 `locales/app.yml`（rust-i18n 的 YAML，写法和 gpui-kit 自己的语言文件相同），
//! 代码里用 `rust_i18n::t!` 取。语言是 rust-i18n 的全局设置，gpui-kit 组件自带的文字
//! （例如输入框的菜单）也跟着一起换。

/// 中文界面的语言代码。
pub const CHINESE: &str = "zh-CN";
/// 英文界面的语言代码。
pub const ENGLISH: &str = "en";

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
        LanguagePref::Chinese => CHINESE,
        LanguagePref::English => ENGLISH,
        LanguagePref::System => pick(sys_locale::get_locale().as_deref()),
    }
}

/// 系统语言是中文（`zh`、`zh-Hans-CN`、`zh_TW`……）时用中文，其他情况（包括拿不到）用英文。
fn pick(system: Option<&str>) -> &'static str {
    let chinese = system.is_some_and(|locale| {
        let language = locale.split(['-', '_']).next().unwrap_or_default();
        language.eq_ignore_ascii_case("zh")
    });
    if chinese { CHINESE } else { ENGLISH }
}

#[cfg(test)]
mod tests;
