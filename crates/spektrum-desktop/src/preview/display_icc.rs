//! 显示器色彩配置检测（COL-01，D-36 第 8 条）。
//!
//! - macOS：固定使用 Display P3，主窗口图层同标 Display P3，由系统 ColorSync 转换到实际显示器；
//! - Windows：读取主显示器默认 ICC 配置文件（`GetICMProfileW`），解析 Matrix-TRC 交引擎显示编码；
//! - Linux：尝试读取 X11 根窗口 `_ICC_PROFILE` 原子（经运行时 `dlopen("libX11.so.6")`，不增加构建期 C 依赖）；
//! - 读不到配置或遇到不支持的纯 LUT（BToA/cLUT）配置时退回 sRGB 并记录提示原因。

use spektrum_core::display_encode::{DisplayProfile, DisplaySpace, DisplayTarget};

/// 解析后的预览显示目标与可选退回提示。
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedDisplayTarget {
    pub target: DisplayTarget,
    /// 若读到显示器 ICC 但因不支持（如纯 cLUT）退回 sRGB，记录细节供日志与界面提示。
    pub fallback_notice: Option<String>,
}

/// 将从系统读取到的显示器 ICC 字节解析为 [`DisplayTarget`]；不支持或为空时退回 sRGB。
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn resolve_icc_bytes(icc_bytes: Option<&[u8]>) -> ResolvedDisplayTarget {
    let Some(bytes) = icc_bytes else {
        return ResolvedDisplayTarget {
            target: DisplayTarget::Preset(DisplaySpace::Srgb),
            fallback_notice: None,
        };
    };
    match DisplayProfile::from_icc(bytes) {
        Ok(profile) => ResolvedDisplayTarget {
            target: DisplayTarget::Icc(Box::new(profile)),
            fallback_notice: None,
        },
        Err(error) => ResolvedDisplayTarget {
            target: DisplayTarget::Preset(DisplaySpace::Srgb),
            fallback_notice: Some(error.to_string()),
        },
    }
}

/// 检测当前平台的预览显示目标。
pub fn detect_display_target() -> ResolvedDisplayTarget {
    #[cfg(target_os = "macos")]
    {
        ResolvedDisplayTarget {
            target: DisplayTarget::Preset(DisplaySpace::DisplayP3),
            fallback_notice: None,
        }
    }

    #[cfg(target_os = "windows")]
    {
        let bytes = read_windows_monitor_icc();
        resolve_icc_bytes(bytes.as_deref())
    }

    #[cfg(target_os = "linux")]
    {
        let bytes = read_linux_monitor_icc();
        resolve_icc_bytes(bytes.as_deref())
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        ResolvedDisplayTarget {
            target: DisplayTarget::Preset(DisplaySpace::Srgb),
            fallback_notice: None,
        }
    }
}

#[cfg(target_os = "windows")]
fn read_windows_monitor_icc() -> Option<Vec<u8>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn ReleaseDC(hwnd: *mut std::ffi::c_void, hdc: *mut std::ffi::c_void) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetICMProfileW(
            hdc: *mut std::ffi::c_void,
            buffer_size: *mut u32,
            filename: *mut u16,
        ) -> i32;
    }

    // SAFETY: 传空指针获取主屏设备上下文，两次调用 GetICMProfileW 按 Win32 规范先查长度再读缓冲，
    // 用完立即 ReleaseDC。
    let path: Option<PathBuf> = unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return None;
        }
        let mut len: u32 = 0;
        GetICMProfileW(hdc, &mut len, std::ptr::null_mut());
        let result = if len > 1 {
            let mut buf = vec![0u16; len as usize];
            if GetICMProfileW(hdc, &mut len, buf.as_mut_ptr()) != 0 {
                let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                Some(PathBuf::from(OsString::from_wide(&buf[..nul])))
            } else {
                None
            }
        } else {
            None
        };
        ReleaseDC(std::ptr::null_mut(), hdc);
        result
    };

    let path = path?;
    match std::fs::read(&path) {
        Ok(bytes) => {
            log::info!(
                "Windows 显示器 ICC：{}（{} 字节）",
                path.display(),
                bytes.len()
            );
            Some(bytes)
        }
        Err(error) => {
            log::warn!(
                "读取 Windows 显示器 ICC 失败（{}）：{error}",
                path.display()
            );
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn read_linux_monitor_icc() -> Option<Vec<u8>> {
    if let Ok(path) = std::env::var("SPEKTRUM_DISPLAY_ICC") {
        match std::fs::read(&path) {
            Ok(bytes) => {
                log::info!("使用环境变量指定显示器 ICC：{path}（{} 字节）", bytes.len());
                return Some(bytes);
            }
            Err(error) => {
                log::warn!("读取 SPEKTRUM_DISPLAY_ICC 失败（{path}）：{error}");
            }
        }
    }
    if std::env::var_os("DISPLAY").is_some()
        && let Some(bytes) = read_x11_icc_profile_property()
    {
        log::info!("读取到 Linux X11 _ICC_PROFILE（{} 字节）", bytes.len());
        return Some(bytes);
    }
    None
}

/// 运行时经 `dlopen("libX11.so.6")` 读取根窗口的 `_ICC_PROFILE` 原子，无需构建期链接 libX11。
#[cfg(target_os = "linux")]
fn read_x11_icc_profile_property() -> Option<Vec<u8>> {
    use std::ffi::{CStr, c_char, c_int, c_long, c_uchar, c_ulong, c_void};
    use std::ptr;

    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XDefaultScreenFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type XRootWindowFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_ulong;
    type XInternAtomFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
    type XGetWindowPropertyFn = unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        c_ulong,
        c_long,
        c_long,
        c_int,
        c_ulong,
        *mut c_ulong,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int;
    type XFreeFn = unsafe extern "C" fn(*mut c_void) -> c_int;

    unsafe {
        let lib = libc::dlopen(c"libX11.so.6".as_ptr(), libc::RTLD_LAZY);
        if lib.is_null() {
            return None;
        }
        let load = |name: &CStr| libc::dlsym(lib, name.as_ptr());
        let p_open = load(c"XOpenDisplay");
        let p_close = load(c"XCloseDisplay");
        let p_screen = load(c"XDefaultScreen");
        let p_root = load(c"XRootWindow");
        let p_atom = load(c"XInternAtom");
        let p_prop = load(c"XGetWindowProperty");
        let p_free = load(c"XFree");
        if [p_open, p_close, p_screen, p_root, p_atom, p_prop, p_free]
            .iter()
            .any(|p| p.is_null())
        {
            libc::dlclose(lib);
            return None;
        }
        let x_open: XOpenDisplayFn = std::mem::transmute(p_open);
        let x_close: XCloseDisplayFn = std::mem::transmute(p_close);
        let x_screen: XDefaultScreenFn = std::mem::transmute(p_screen);
        let x_root: XRootWindowFn = std::mem::transmute(p_root);
        let x_atom: XInternAtomFn = std::mem::transmute(p_atom);
        let x_prop: XGetWindowPropertyFn = std::mem::transmute(p_prop);
        let x_free: XFreeFn = std::mem::transmute(p_free);

        let display = x_open(ptr::null());
        if display.is_null() {
            libc::dlclose(lib);
            return None;
        }
        let screen = x_screen(display);
        let root = x_root(display, screen);
        let atom = x_atom(display, c"_ICC_PROFILE".as_ptr(), 1);
        let mut out = None;
        if atom != 0 {
            let mut actual_type: c_ulong = 0;
            let mut actual_format: c_int = 0;
            let mut nitems: c_ulong = 0;
            let mut bytes_after: c_ulong = 0;
            let mut prop: *mut c_uchar = ptr::null_mut();
            // AnyPropertyType = 0，单次最多读 16 MiB（4M 个 32 位字）。
            let status = x_prop(
                display,
                root,
                atom,
                0,
                4 * 1024 * 1024,
                0,
                0,
                &mut actual_type,
                &mut actual_format,
                &mut nitems,
                &mut bytes_after,
                &mut prop,
            );
            if status == 0 && actual_format == 8 && nitems > 0 && !prop.is_null() {
                let slice = std::slice::from_raw_parts(prop, nitems as usize);
                out = Some(slice.to_vec());
            }
            if !prop.is_null() {
                x_free(prop.cast());
            }
        }
        x_close(display);
        libc::dlclose(lib);
        out
    }
}

#[cfg(test)]
mod tests {
    use spektrum_core::display_encode::{DisplaySpace, DisplayTarget};
    use spektrum_core::export_encode::{ExportSpace, icc_profile};

    use super::resolve_icc_bytes;

    #[test]
    fn valid_matrix_trc_icc_resolves_to_custom_profile() {
        let p3_icc = icc_profile(ExportSpace::DisplayP3);
        let resolved = resolve_icc_bytes(Some(&p3_icc));
        assert!(matches!(resolved.target, DisplayTarget::Icc(_)));
        assert!(resolved.fallback_notice.is_none());
    }

    #[test]
    fn missing_icc_uses_srgb_without_warning() {
        let resolved = resolve_icc_bytes(None);
        assert_eq!(resolved.target, DisplayTarget::Preset(DisplaySpace::Srgb));
        assert!(resolved.fallback_notice.is_none());
    }

    #[test]
    fn unsupported_or_lut_only_icc_falls_back_to_srgb_with_notice() {
        // 合法的 ICC 头但缺 rTRC/gTRC/bTRC（模拟纯 cLUT 显示器配置）。
        let mut lut_only = vec![0u8; 132];
        lut_only[0..4].copy_from_slice(&132u32.to_be_bytes());
        lut_only[8] = 4;
        lut_only[12..16].copy_from_slice(b"mntr");
        lut_only[16..20].copy_from_slice(b"RGB ");
        lut_only[20..24].copy_from_slice(b"XYZ ");
        lut_only[36..40].copy_from_slice(b"acsp");
        let resolved = resolve_icc_bytes(Some(&lut_only));
        assert_eq!(resolved.target, DisplayTarget::Preset(DisplaySpace::Srgb));
        assert!(resolved.fallback_notice.is_some());
    }
}
