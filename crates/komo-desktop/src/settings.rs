//! 用户通用设置（AGENTS.md 底线 4：只写用户目录 `<用户目录>/settings.toml`，不写程序所在目录）。
//!
//! 轻量手写键值格式，不引入额外依赖；包含外观主题（银白浅色 / 暗钛深色 / 跟随系统）、
//! 照片观片舱中性衬底明暗、工作区面板开关、界面语言与上次导出选项（和 Web 端的浏览器本地设置一一对应）。

use std::fs;
use std::path::PathBuf;

use gpui_kit::Global;
use komo_core::export_encode::ExportSpace;

use crate::export::ExportFormat;

use crate::sidecar::{user_dir, write_user_file};

/// 设置文件名（位于用户目录下）。
const SETTINGS_FILE: &str = "settings.toml";
/// 上次导出目录记忆文件（位于用户目录下，单行路径）。
const LAST_EXPORT_DIR_FILE: &str = "last_export_dir.txt";

/// 读取上次成功导出所在的目录（若目录已不存在则返回 `None`）。
pub fn load_last_export_dir() -> Option<PathBuf> {
    let path = user_dir()?.join(LAST_EXPORT_DIR_FILE);
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let dir = PathBuf::from(trimmed);
    dir.is_dir().then_some(dir)
}

/// 记住上次导出所选目录（写失败仅记日志）。
pub fn save_last_export_dir(dir: &std::path::Path) {
    let Some(path) = user_dir().map(|u| u.join(LAST_EXPORT_DIR_FILE)) else {
        return;
    };
    if let Err(error) = write_user_file(&path, &dir.to_string_lossy()) {
        log::warn!("保存上次导出目录失败：{error}");
    }
}

/// 应用外观模式（工业机械仪器双主题：默认暗钛深色 Titanium，可切银白浅色 Silver 或跟随系统）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppearanceMode {
    System,
    Light,
    #[default]
    Dark,
}

impl AppearanceMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().trim_matches('"') {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// 照片正后方 100% 不透明中性衬底的明暗选择（始终零饱和度，严防色偏）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StageMatTone {
    /// 旧版兼容项（反序列化旧 `settings.toml` 时保留，渲染映射到深炭灰以保证观片舱恒定深炭隔离）。
    FollowTheme,
    /// 经典暗房 18% 视觉中灰（默认项，约 46% 亮度，最利于准确判断曝光、反差与胶片黑边）。
    #[default]
    NeutralGray,
    /// 暗房深炭（约 9% 亮度，与阳极氧化深炭观片框形成零反光光学观片舱）。
    DarkCharcoal,
    /// 纯粹深黑（约 3% 亮度，沉浸观片）。
    DeepBlack,
}

impl StageMatTone {
    #[cfg(test)]
    pub const ALL: [Self; 4] = [
        Self::FollowTheme,
        Self::NeutralGray,
        Self::DarkCharcoal,
        Self::DeepBlack,
    ];

    /// 在观片舱页头点击衬底快捷按钮时的循环顺序（18% 中灰 → 暗房深炭 → 纯粹深黑）。
    pub fn next(self) -> Self {
        match self {
            Self::NeutralGray => Self::DarkCharcoal,
            Self::DarkCharcoal | Self::FollowTheme => Self::DeepBlack,
            Self::DeepBlack => Self::NeutralGray,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::FollowTheme => "follow_theme",
            Self::NeutralGray => "neutral_gray",
            Self::DarkCharcoal => "dark_charcoal",
            Self::DeepBlack => "deep_black",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().trim_matches('"') {
            "follow_theme" => Some(Self::FollowTheme),
            "neutral_gray" => Some(Self::NeutralGray),
            "dark_charcoal" => Some(Self::DarkCharcoal),
            "deep_black" => Some(Self::DeepBlack),
            _ => None,
        }
    }
}

/// 界面语言（UX-08）：默认跟随系统语言（取不到时按「中、英、韩、俄、德、西、日」顺序回落简体中文），
/// 可随时手动切换至 7 种受支持语言之一（和 Web 端一致）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguagePref {
    #[default]
    System,
    Chinese,
    English,
    Korean,
    Russian,
    German,
    Spanish,
    Japanese,
}

impl LanguagePref {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Chinese => "zh-CN",
            Self::English => "en",
            Self::Korean => "ko",
            Self::Russian => "ru",
            Self::German => "de",
            Self::Spanish => "es",
            Self::Japanese => "ja",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim().trim_matches('"') {
            "system" => Some(Self::System),
            "zh-CN" => Some(Self::Chinese),
            "en" => Some(Self::English),
            "ko" => Some(Self::Korean),
            "ru" => Some(Self::Russian),
            "de" => Some(Self::German),
            "es" => Some(Self::Spanish),
            "ja" => Some(Self::Japanese),
            _ => None,
        }
    }
}

fn export_format_str(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Jpeg8 => "jpeg8",
        ExportFormat::Tiff16 => "tiff16",
    }
}

fn parse_export_format(text: &str) -> Option<ExportFormat> {
    match text.trim().trim_matches('"') {
        "jpeg8" => Some(ExportFormat::Jpeg8),
        "tiff16" => Some(ExportFormat::Tiff16),
        _ => None,
    }
}

fn export_space_str(space: ExportSpace) -> &'static str {
    match space {
        ExportSpace::Srgb => "srgb",
        ExportSpace::DisplayP3 => "display_p3",
        ExportSpace::AdobeRgb => "adobe_rgb",
    }
}

fn parse_export_space(text: &str) -> Option<ExportSpace> {
    match text.trim().trim_matches('"') {
        "srgb" => Some(ExportSpace::Srgb),
        "display_p3" => Some(ExportSpace::DisplayP3),
        "adobe_rgb" => Some(ExportSpace::AdobeRgb),
        _ => None,
    }
}

/// Komo 桌面端通用用户设置（作为 GPUI `Global` 供主题与界面读取）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub appearance: AppearanceMode,
    /// 照片正后方的不透明中性衬底明暗（默认暗房深炭）。
    pub stage_mat: StageMatTone,
    /// 左侧胶片工坊栏是否展开。
    pub sidebar_visible: bool,
    /// 右侧参数工坊栏是否展开。
    pub inspector_visible: bool,
    /// 底部照片条（Filmstrip）是否展开。
    pub filmstrip_visible: bool,
    /// 界面语言。
    pub language: LanguagePref,
    /// 上次在导出对话框里选的格式（下次打开沿用）。
    pub export_format: ExportFormat,
    /// 上次在导出对话框里选的色彩空间（JPEG 不支持 Adobe RGB，读入时回退 Display P3）。
    pub export_space: ExportSpace,
    /// 上次在导出对话框里选的 JPEG 质量（50–100，默认 95）。
    pub export_quality: u8,
    /// 底部照片条是否合并同目录同名 RAW+JPG（默认开启，优先展示 RAW）。
    pub dedup_raw_jpg: bool,
    /// 底部照片条是否按修改时间排序（默认 `false`，按文件名自然序）。
    pub filmstrip_sort_by_time: bool,
    /// 启动时是否在后台自动检查更新（PRV-01：默认开启，可随时关闭，关闭后零联网）。
    pub auto_check_updates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::default(),
            stage_mat: StageMatTone::NeutralGray,
            sidebar_visible: true,
            inspector_visible: true,
            filmstrip_visible: true,
            language: LanguagePref::default(),
            export_format: ExportFormat::Jpeg8,
            export_space: ExportSpace::Srgb,
            export_quality: komo_photo::JPEG_QUALITY,
            dedup_raw_jpg: true,
            filmstrip_sort_by_time: false,
            auto_check_updates: true,
        }
    }
}

impl Global for AppSettings {}

impl AppSettings {
    /// 设置文件的完整路径（位于用户目录；取不到用户目录时为 `None`）。
    pub fn file_path() -> Option<PathBuf> {
        user_dir().map(|dir| dir.join(SETTINGS_FILE))
    }

    /// 从用户目录加载设置；文件不存在或内容无效时返回默认值。
    pub fn load() -> Self {
        let Some(path) = Self::file_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::default();
        };
        Self::from_toml(&content)
    }

    /// 原子保存到用户目录（写失败仅记日志，不打断界面操作）。
    pub fn save(&self) {
        let Some(path) = Self::file_path() else {
            return;
        };
        if let Err(error) = write_user_file(&path, &self.to_toml()) {
            log::warn!("保存用户设置 {} 失败：{error}", path.display());
        }
    }

    pub fn to_toml(self) -> String {
        format!(
            "# Komo desktop settings\nappearance = \"{}\"\nstage_mat = \"{}\"\nsidebar_visible = {}\ninspector_visible = {}\nfilmstrip_visible = {}\nlanguage = \"{}\"\nexport_format = \"{}\"\nexport_space = \"{}\"\nexport_quality = {}\ndedup_raw_jpg = {}\nfilmstrip_sort_by_time = {}\nauto_check_updates = {}\n",
            self.appearance.as_str(),
            self.stage_mat.as_str(),
            self.sidebar_visible,
            self.inspector_visible,
            self.filmstrip_visible,
            self.language.as_str(),
            export_format_str(self.export_format),
            export_space_str(self.export_space),
            komo_photo::clamp_jpeg_quality(self.export_quality),
            self.dedup_raw_jpg,
            self.filmstrip_sort_by_time,
            self.auto_check_updates,
        )
    }

    pub fn from_toml(text: &str) -> Self {
        let mut settings = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            match key {
                "appearance" => {
                    if let Some(mode) = AppearanceMode::parse(value) {
                        settings.appearance = mode;
                    }
                }
                "stage_mat" => {
                    if let Some(tone) = StageMatTone::parse(value) {
                        settings.stage_mat = tone;
                    }
                }
                "sidebar_visible" => match value {
                    "true" => settings.sidebar_visible = true,
                    "false" => settings.sidebar_visible = false,
                    _ => {}
                },
                "inspector_visible" => match value {
                    "true" => settings.inspector_visible = true,
                    "false" => settings.inspector_visible = false,
                    _ => {}
                },
                "filmstrip_visible" => match value {
                    "true" => settings.filmstrip_visible = true,
                    "false" => settings.filmstrip_visible = false,
                    _ => {}
                },
                "language" => {
                    if let Some(language) = LanguagePref::parse(value) {
                        settings.language = language;
                    }
                }
                "export_format" => {
                    if let Some(format) = parse_export_format(value) {
                        settings.export_format = format;
                    }
                }
                "export_space" => {
                    if let Some(space) = parse_export_space(value) {
                        settings.export_space = space;
                    }
                }
                "export_quality" => {
                    if let Ok(quality) = value.parse::<u8>() {
                        settings.export_quality = komo_photo::clamp_jpeg_quality(quality);
                    }
                }
                "dedup_raw_jpg" => match value {
                    "true" => settings.dedup_raw_jpg = true,
                    "false" => settings.dedup_raw_jpg = false,
                    _ => {}
                },
                "filmstrip_sort_by_time" => match value {
                    "true" => settings.filmstrip_sort_by_time = true,
                    "false" => settings.filmstrip_sort_by_time = false,
                    _ => {}
                },
                "auto_check_updates" => match value {
                    "true" => settings.auto_check_updates = true,
                    "false" => settings.auto_check_updates = false,
                    _ => {}
                },
                // 旧版 settings.toml 中的 `glass_transparency`、`apply_exposure_on_preset` 等字段静默忽略，确保无缝升级。
                _ => {}
            }
        }
        if !settings.export_format.supports_space(settings.export_space) {
            settings.export_space = ExportSpace::DisplayP3;
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use komo_core::export_encode::ExportSpace;

    use super::{AppSettings, AppearanceMode, LanguagePref, StageMatTone};
    use crate::export::ExportFormat;

    #[test]
    fn settings_round_trip_and_legacy_ignore() {
        let original = AppSettings {
            appearance: AppearanceMode::Light,
            stage_mat: StageMatTone::NeutralGray,
            sidebar_visible: false,
            inspector_visible: false,
            filmstrip_visible: false,
            language: LanguagePref::English,
            export_format: ExportFormat::Tiff16,
            export_space: ExportSpace::AdobeRgb,
            export_quality: 88,
            dedup_raw_jpg: false,
            filmstrip_sort_by_time: true,
            auto_check_updates: false,
        };
        let toml = original.to_toml();
        let parsed = AppSettings::from_toml(&toml);
        assert_eq!(parsed, original);

        // 旧版字段（glass_transparency、apply_exposure_on_preset）与非法值静默忽略，默认回退暗钛深色（Titanium）与跟随系统语言。
        let legacy = AppSettings::from_toml(
            "glass_transparency = 0.48\napply_exposure_on_preset = true\nappearance = \"unknown\"\nstage_mat = \"deep_black\"\n",
        );
        assert_eq!(legacy.appearance, AppearanceMode::Dark);
        assert_eq!(legacy.stage_mat, StageMatTone::DeepBlack);
        assert!(legacy.filmstrip_visible);
        assert!(legacy.inspector_visible);
        assert_eq!(legacy.language, LanguagePref::System);
        assert_eq!(legacy.export_format, ExportFormat::Jpeg8);
        assert_eq!(legacy.export_space, ExportSpace::Srgb);
        assert_eq!(legacy.export_quality, komo_photo::JPEG_QUALITY);
        assert!(legacy.auto_check_updates);

        // JPEG 导出质量超界值按 50..=100 限幅。
        let clamped_lo = AppSettings::from_toml("export_quality = 10\n");
        assert_eq!(clamped_lo.export_quality, komo_photo::JPEG_QUALITY_MIN);
        let clamped_hi = AppSettings::from_toml("export_quality = 150\n");
        assert_eq!(clamped_hi.export_quality, komo_photo::JPEG_QUALITY_MAX);

        // JPEG 不支持 Adobe RGB：读入时回退 Display P3（和 Web 端相同）。
        let jpeg_adobe =
            AppSettings::from_toml("export_format = \"jpeg8\"\nexport_space = \"adobe_rgb\"\n");
        assert_eq!(jpeg_adobe.export_space, ExportSpace::DisplayP3);
    }
}
