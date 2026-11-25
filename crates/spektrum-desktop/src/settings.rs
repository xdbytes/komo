//! 用户通用设置（AGENTS.md 底线 4：只写用户目录 `<用户目录>/settings.toml`，不写程序所在目录）。
//!
//! 轻量手写键值格式，不引入额外依赖；包含外观主题、毛玻璃透明度、照片画布中性衬底明暗与左侧文件栏开关。

use std::fs;
use std::path::PathBuf;

use gpui_kit::Global;

use crate::sidecar::{user_dir, write_user_file};

/// 设置文件名（位于用户目录下）。
const SETTINGS_FILE: &str = "settings.toml";

/// 毛玻璃透明度上限（85%：再高会导致浅/深壁纸上的文字可读性显著下降）。
pub const MAX_GLASS_TRANSPARENCY: f32 = 0.85;
/// 默认毛玻璃透明度（48%：一眼可见高级磨砂通透感，同时文字对比度充裕）。
pub const DEFAULT_GLASS_TRANSPARENCY: f32 = 0.48;

/// 应用外观模式。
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
    /// 跟随当前浅色/深色主题（浅色柔白灰 / 深色深炭）。
    FollowTheme,
    /// 经典暗房 18% 视觉中灰（约 46% 亮度，默认项，最利于准确判断曝光与反差）。
    #[default]
    NeutralGray,
    /// 暗房深炭（约 9% 亮度，突出高光与色彩）。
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

    /// 在画布页头点击衬底快捷按钮时的循环顺序（暗房中灰 → 暗房深炭 → 纯粹深黑 → 跟随主题）。
    pub fn next(self) -> Self {
        match self {
            Self::NeutralGray => Self::DarkCharcoal,
            Self::DarkCharcoal => Self::DeepBlack,
            Self::DeepBlack => Self::FollowTheme,
            Self::FollowTheme => Self::NeutralGray,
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

/// Spektrum 桌面端通用用户设置（作为 GPUI `Global` 供主题与界面读取）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppSettings {
    pub appearance: AppearanceMode,
    /// 毛玻璃透明度（`0.0` = 完全不透明实色，`0.85` = 极致通透磨砂）。
    pub glass_transparency: f32,
    /// 照片正后方的不透明中性衬底明暗（默认暗房中灰）。
    pub stage_mat: StageMatTone,
    /// 左侧胶片工坊栏是否展开。
    pub sidebar_visible: bool,
    /// 右侧参数工坊栏是否展开。
    pub inspector_visible: bool,
    /// 底部照片条（Filmstrip）是否展开。
    pub filmstrip_visible: bool,
    /// 套用预设或粘贴参数时是否一并覆盖负片曝光（默认 `false`，仅应用胶片/印放/效果风格）。
    pub apply_exposure_on_preset: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::default(),
            glass_transparency: DEFAULT_GLASS_TRANSPARENCY,
            stage_mat: StageMatTone::NeutralGray,
            sidebar_visible: true,
            inspector_visible: true,
            filmstrip_visible: true,
            apply_exposure_on_preset: false,
        }
    }
}

impl Global for AppSettings {}

impl AppSettings {
    /// 规范化透明度到允许范围并按 1% 步长取整。
    pub fn clamp_transparency(value: f32) -> f32 {
        if !value.is_finite() {
            return DEFAULT_GLASS_TRANSPARENCY;
        }
        ((value.clamp(0.0, MAX_GLASS_TRANSPARENCY) * 100.0).round() / 100.0)
            .clamp(0.0, MAX_GLASS_TRANSPARENCY)
    }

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
        let transparency = Self::clamp_transparency(self.glass_transparency);
        format!(
            "# Spektrum desktop settings\nappearance = \"{}\"\nglass_transparency = {:.2}\nstage_mat = \"{}\"\nsidebar_visible = {}\ninspector_visible = {}\nfilmstrip_visible = {}\napply_exposure_on_preset = {}\n",
            self.appearance.as_str(),
            transparency,
            self.stage_mat.as_str(),
            self.sidebar_visible,
            self.inspector_visible,
            self.filmstrip_visible,
            self.apply_exposure_on_preset,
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
                "glass_transparency" => {
                    if let Ok(parsed) = value.parse::<f32>() {
                        settings.glass_transparency = Self::clamp_transparency(parsed);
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
                "apply_exposure_on_preset" => match value {
                    "true" => settings.apply_exposure_on_preset = true,
                    "false" => settings.apply_exposure_on_preset = false,
                    _ => {}
                },
                _ => {}
            }
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, AppearanceMode, MAX_GLASS_TRANSPARENCY, StageMatTone};

    #[test]
    fn settings_round_trip_and_clamp() {
        let original = AppSettings {
            appearance: AppearanceMode::Dark,
            glass_transparency: 0.63,
            stage_mat: StageMatTone::NeutralGray,
            sidebar_visible: false,
            inspector_visible: false,
            filmstrip_visible: false,
            apply_exposure_on_preset: true,
        };
        let toml = original.to_toml();
        let parsed = AppSettings::from_toml(&toml);
        assert_eq!(parsed, original);

        // 超界值自动夹紧，非法字段静默忽略。
        let clamped = AppSettings::from_toml(
            "glass_transparency = 2.5\nappearance = \"unknown\"\nstage_mat = \"deep_black\"\n",
        );
        assert_eq!(clamped.glass_transparency, MAX_GLASS_TRANSPARENCY);
        assert_eq!(clamped.appearance, AppearanceMode::Dark);
        assert_eq!(clamped.stage_mat, StageMatTone::DeepBlack);
        assert!(clamped.filmstrip_visible);
        // 旧设置文件没有这一项，默认展开。
        assert!(clamped.inspector_visible);
        assert!(!clamped.apply_exposure_on_preset);
    }
}
