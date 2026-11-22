//! 界面语言（UX-08）：跟随系统语言，系统是中文时用中文，其他情况用英文。
//!
//! 界面文字放在 `locales/app.yml`（rust-i18n 的 YAML，写法和 gpui-kit 自己的语言文件相同），
//! 代码里用 `rust_i18n::t!` 取。语言是 rust-i18n 的全局设置，gpui-kit 组件自带的文字
//! （例如输入框的菜单）也跟着一起换。

/// 中文界面的语言代码。
pub const CHINESE: &str = "zh-CN";
/// 英文界面的语言代码。
pub const ENGLISH: &str = "en";

/// 按系统语言选界面语言。在打开任何窗口之前调用一次。
pub fn init() {
    let system = sys_locale::get_locale();
    let locale = pick(system.as_deref());
    rust_i18n::set_locale(locale);
    log::info!("系统语言 {system:?}，界面语言 {locale}");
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
