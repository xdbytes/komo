//! 桌面端矢量与光栅品牌资源：组合 Komo 官方品牌图标（圆头 KOMO 字标，`assets/logo/`）、单色标志、
//! 按需嵌入的摄影/暗房 Lucide 图标，以及 `gpui-kit` 组件库默认图标集（零二进制冗余）。

use std::borrow::Cow;

use gpui_kit::assets::{Assets as ComponentAssets, IconName as LucideIcon, icon_assets};
use gpui_kit::component::Icon;
use gpui_kit::{
    AssetSource, Img, ObjectFit, Result, SharedString, Styled as _, StyledImage as _, img, px,
};

/// KOMO 横排字标，深色字，用在银白主题（来自 `assets/logo/png/komo-lockup-light.png`）。
pub const BRAND_LOCKUP_LIGHT_PATH: &str = "komo/lockup-light.png";
/// KOMO 横排字标，浅色字，用在暗钛主题（来自 `assets/logo/png/komo-lockup-dark.png`）。
pub const BRAND_LOCKUP_DARK_PATH: &str = "komo/lockup-dark.png";
/// Komo 官方品牌图标（KOMO 字标，256 px，适配空状态与关于页，来自 `assets/logo/png/komo-256.png`）。
pub const BRAND_ICON_256_PATH: &str = "komo/icon-256.png";
/// Komo 官方单色标志（KOMO 字标，来自 `assets/logo/mark-mono.svg`）。
pub const BRAND_MARK_PATH: &str = "komo/mark-mono.svg";

const BRAND_LOCKUP_LIGHT_PNG: &[u8] =
    include_bytes!("../../../assets/logo/png/komo-lockup-light.png");
const BRAND_LOCKUP_DARK_PNG: &[u8] =
    include_bytes!("../../../assets/logo/png/komo-lockup-dark.png");
const BRAND_ICON_256_PNG: &[u8] = include_bytes!("../../../assets/logo/png/komo-256.png");
const BRAND_MARK_SVG: &[u8] = include_bytes!("../../../assets/logo/mark-mono.svg");

#[cfg(target_os = "macos")]
const MACOS_APP_ICON_ICNS: &[u8] = include_bytes!("../../../assets/logo/Komo.icns");

// 按需嵌入的摄影与暗房语义图标（全部来自 vendor 中锁定的 Lucide 图标库）。
icon_assets!(
    StudioIcons,
    [
        Aperture,
        Bookmark,
        Check,
        ClipboardPaste,
        Clock,
        Columns2,
        Contrast,
        Crop,
        Download,
        FileImage,
        Film,
        FlipHorizontal2,
        Grid2x2,
        House,
        Image,
        ImagePlus,
        Layers,
        Lock,
        Maximize2,
        PanelBottomClose,
        PanelBottomOpen,
        RectangleHorizontal,
        RectangleVertical,
        RotateCcw,
        RotateCw,
        Share,
        SlidersHorizontal,
        Sparkles,
        SwatchBook,
        ZoomIn,
    ]
);

/// 桌面应用统一资源源：优先返回 Komo 品牌图标与摄影图标，其余回退至 `gpui-kit` 默认组件图标。
#[derive(Clone, Copy, Debug, Default)]
pub struct KomoAssets;

impl AssetSource for KomoAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            BRAND_LOCKUP_LIGHT_PATH => return Ok(Some(Cow::Borrowed(BRAND_LOCKUP_LIGHT_PNG))),
            BRAND_LOCKUP_DARK_PATH => return Ok(Some(Cow::Borrowed(BRAND_LOCKUP_DARK_PNG))),
            BRAND_ICON_256_PATH => return Ok(Some(Cow::Borrowed(BRAND_ICON_256_PNG))),
            BRAND_MARK_PATH => return Ok(Some(Cow::Borrowed(BRAND_MARK_SVG))),
            _ => {}
        }
        if let Some(bytes) = StudioIcons.load(path)? {
            return Ok(Some(bytes));
        }
        ComponentAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = ComponentAssets.list(path)?;
        items.extend(StudioIcons.list(path)?);
        for brand in [
            BRAND_LOCKUP_LIGHT_PATH,
            BRAND_LOCKUP_DARK_PATH,
            BRAND_ICON_256_PATH,
            BRAND_MARK_PATH,
        ] {
            if brand.starts_with(path) {
                items.push(brand.into());
            }
        }
        Ok(items)
    }
}

/// 构造 KOMO 横排字标（适配顶栏与设置页），`height` 是字高，宽度按字标比例算。
pub fn brand_lockup(is_dark: bool, height: f32) -> Img {
    let path = if is_dark {
        BRAND_LOCKUP_DARK_PATH
    } else {
        BRAND_LOCKUP_LIGHT_PATH
    };
    img(path)
        .flex_none()
        .h(px(height))
        .w(px(height * 203.0 / 48.0))
        .object_fit(ObjectFit::Contain)
}

/// 构造 KOMO 应用图标（适配空状态与关于页）。
pub fn brand_icon_large() -> Img {
    img(BRAND_ICON_256_PATH).object_fit(ObjectFit::Contain)
}

/// 从按需嵌入的摄影 Lucide 图标构造 `Icon`。
pub fn studio_icon(name: LucideIcon) -> Icon {
    Icon::new(name)
}

/// 设置桌面应用运行期图标（macOS 下将 `assets/logo/Komo.icns` 注入 `NSApplication`，
/// 无论通过 `cargo run` 还是 `.app` 包启动，Dock 与 `⌘Tab` 均显示官方图标）。
pub fn install_app_icon() {
    #[cfg(target_os = "macos")]
    macos_set_dock_icon(MACOS_APP_ICON_ICNS);
}

#[cfg(target_os = "macos")]
fn macos_set_dock_icon(icns_bytes: &[u8]) {
    use std::ffi::{c_char, c_void};

    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    // Apple Silicon 上必须按精确函数指针类型转换后再调用 `objc_msgSend`。
    unsafe {
        let msg_0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let msg_1: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const c_void);
        let msg_1_void: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const c_void);
        let msg_void: unsafe extern "C" fn(*mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const c_void);
        let msg_data: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            usize,
        ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const c_void);

        let ns_data_cls = objc_getClass(c"NSData".as_ptr());
        let ns_image_cls = objc_getClass(c"NSImage".as_ptr());
        let ns_app_cls = objc_getClass(c"NSApplication".as_ptr());
        if ns_data_cls.is_null() || ns_image_cls.is_null() || ns_app_cls.is_null() {
            return;
        }

        let sel_data = sel_registerName(c"dataWithBytes:length:".as_ptr());
        let sel_alloc = sel_registerName(c"alloc".as_ptr());
        let sel_init_data = sel_registerName(c"initWithData:".as_ptr());
        let sel_shared_app = sel_registerName(c"sharedApplication".as_ptr());
        let sel_set_icon = sel_registerName(c"setApplicationIconImage:".as_ptr());
        let sel_release = sel_registerName(c"release".as_ptr());

        let data = msg_data(
            ns_data_cls,
            sel_data,
            icns_bytes.as_ptr().cast::<c_void>(),
            icns_bytes.len(),
        );
        if data.is_null() {
            return;
        }
        let image_alloc = msg_0(ns_image_cls, sel_alloc);
        let image = msg_1(image_alloc, sel_init_data, data);
        if image.is_null() {
            return;
        }
        let app = msg_0(ns_app_cls, sel_shared_app);
        if !app.is_null() {
            msg_1_void(app, sel_set_icon, image);
        }
        msg_void(image, sel_release);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource as _;
    use gpui_kit::assets::IconName as LucideIcon;
    use gpui_kit::component::IconName;
    use gpui_kit::component::IconNamed as _;

    use super::{
        BRAND_ICON_256_PATH, BRAND_LOCKUP_DARK_PATH, BRAND_LOCKUP_LIGHT_PATH, BRAND_MARK_PATH,
        KomoAssets,
    };

    #[test]
    fn loads_brand_marks_studio_icons_and_component_icons() {
        let assets = KomoAssets;
        assert!(assets.load(BRAND_LOCKUP_LIGHT_PATH).unwrap().is_some());
        assert!(assets.load(BRAND_LOCKUP_DARK_PATH).unwrap().is_some());
        assert!(assets.load(BRAND_ICON_256_PATH).unwrap().is_some());
        assert!(assets.load(BRAND_MARK_PATH).unwrap().is_some());
        assert!(assets.load(&LucideIcon::Film.path()).unwrap().is_some());
        assert!(assets.load(&LucideIcon::Sparkles.path()).unwrap().is_some());
        assert!(assets.load(&IconName::FolderOpen.path()).unwrap().is_some());
        assert!(assets.load(&LucideIcon::Lock.path()).unwrap().is_some());
    }

    /// 源码里引用的每个 Lucide 图标都必须登记在 `icon_assets!(StudioIcons, …)` 里，
    /// 否则运行时会报 `could not find asset at path "icons/…svg"`、图标空白。
    #[test]
    fn every_used_lucide_icon_is_embedded() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let own = std::fs::read_to_string(src_dir.join("assets.rs")).unwrap();
        let list_start = own.find("icon_assets!(").unwrap();
        let list_end = list_start + own[list_start..].find(");").unwrap();
        let embedded: std::collections::BTreeSet<&str> = own[list_start..list_end]
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();

        let mut missing = std::collections::BTreeSet::new();
        let mut stack = vec![src_dir];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (index, _) in text.match_indices("LucideIcon::") {
                    let name: String = text[index + "LucideIcon::".len()..]
                        .chars()
                        .take_while(char::is_ascii_alphanumeric)
                        .collect();
                    if !name.is_empty() && !embedded.contains(name.as_str()) {
                        missing.insert(name);
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "这些 Lucide 图标被引用但没加进 StudioIcons：{missing:?}"
        );
    }
}
