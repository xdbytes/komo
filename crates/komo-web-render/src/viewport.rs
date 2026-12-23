//! 观片舱视口几何（纯计算，不依赖 WebGPU / wasm，可在原生测试里验证）。
//!
//! 倍率 = 屏幕物理像素 / 源图像素；平移 = 照片中心相对画布中心的物理像素偏移（与桌面预览同一套规则）。

use komo_core::pipeline::Size;
use komo_core::schedule::RenderRegion;

/// 倍率不小于它时按原图 1:1 渲染（与桌面预览 `REGION_RENDER_THRESHOLD` 一致）。
pub const REGION_RENDER_THRESHOLD: f64 = 0.95;

/// 视口变换：倍率（屏幕物理像素 / 源图像素）与照片中心相对画布中心的物理像素偏移。
#[derive(Clone, Copy, Debug)]
pub struct ViewTransform {
    pub scale: f64,
    pub pan: (f64, f64),
}

/// 照片在画布上的可见部分：画布坐标 `[x0, y0, x1, y1]` 与对应的源图坐标。
#[derive(Clone, Copy, Debug)]
pub struct VisibleRects {
    pub canvas: [f64; 4],
    pub source: [f64; 4],
    pub photo_left: f64,
    pub photo_top: f64,
}

impl VisibleRects {
    /// 可见部分在画布上的归一化目标矩形 `[x0, y0, 宽, 高]`。
    pub fn dst_rect(&self, canvas_w: u32, canvas_h: u32) -> [f32; 4] {
        let cw = f64::from(canvas_w);
        let ch = f64::from(canvas_h);
        let [x0, y0, x1, y1] = self.canvas;
        [
            (x0 / cw) as f32,
            (y0 / ch) as f32,
            ((x1 - x0) / cw) as f32,
            ((y1 - y0) / ch) as f32,
        ]
    }

    /// 可见部分在整幅源图里的归一化采样窗口 `[u0, v0, 宽, 高]`（纹理盖住整张照片时用）。
    pub fn src_uv(&self, photo: Size) -> [f32; 4] {
        let pw = f64::from(photo.width.max(1));
        let ph = f64::from(photo.height.max(1));
        let [x0, y0, x1, y1] = self.source;
        [
            (x0 / pw) as f32,
            (y0 / ph) as f32,
            ((x1 - x0) / pw) as f32,
            ((y1 - y0) / ph) as f32,
        ]
    }

    /// 盖住可见部分的整像素源图区域。
    pub fn region(&self, photo: Size) -> RenderRegion {
        let [x0, y0, x1, y1] = self.source;
        let ox = (x0.floor() as u32).min(photo.width.saturating_sub(1));
        let oy = (y0.floor() as u32).min(photo.height.saturating_sub(1));
        let ex = (x1.ceil() as u32).clamp(ox + 1, photo.width);
        let ey = (y1.ceil() as u32).clamp(oy + 1, photo.height);
        RenderRegion {
            origin: [ox, oy],
            size: Size::new(ex - ox, ey - oy),
        }
    }
}

/// 要按 1:1 局部渲染的源图区域；倍率不到门槛，或整张照片都看得见时返回 `None`，由调用方渲染整幅
/// （只有整幅帧才统计直方图，与桌面 `one_to_one_view` 一致）。
pub fn partial_region(
    photo: Size,
    canvas_w: u32,
    canvas_h: u32,
    view: ViewTransform,
) -> Option<RenderRegion> {
    if view.scale < REGION_RENDER_THRESHOLD {
        return None;
    }
    let region = visible_rects(photo, canvas_w, canvas_h, view)?.region(photo);
    (region.size != photo).then_some(region)
}

/// 按视口变换求照片的可见部分；照片完全移出画布时返回 `None`。
pub fn visible_rects(
    photo: Size,
    canvas_w: u32,
    canvas_h: u32,
    view: ViewTransform,
) -> Option<VisibleRects> {
    let cw = f64::from(canvas_w);
    let ch = f64::from(canvas_h);
    let pw = f64::from(photo.width);
    let ph = f64::from(photo.height);
    let s = view.scale.max(1e-6);
    let photo_left = (cw - pw * s) * 0.5 + view.pan.0;
    let photo_top = (ch - ph * s) * 0.5 + view.pan.1;
    let x0 = photo_left.max(0.0);
    let y0 = photo_top.max(0.0);
    let x1 = (photo_left + pw * s).min(cw);
    let y1 = (photo_top + ph * s).min(ch);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(VisibleRects {
        canvas: [x0, y0, x1, y1],
        source: [
            ((x0 - photo_left) / s).clamp(0.0, pw),
            ((y0 - photo_top) / s).clamp(0.0, ph),
            ((x1 - photo_left) / s).clamp(0.0, pw),
            ((y1 - photo_top) / s).clamp(0.0, ph),
        ],
        photo_left,
        photo_top,
    })
}

/// 整幅渲染的目标尺寸：照片整张能放进画布（只看尺寸，不看平移位置）时按实际显示尺寸，
/// 否则按适应画布的尺寸（与桌面一致）。都不超过原图尺寸。返回 `(尺寸, 是否按实际显示尺寸)`。
pub fn full_view_display(photo: Size, canvas_w: u32, canvas_h: u32, scale: f64) -> (Size, bool) {
    let shown_w = f64::from(photo.width) * scale;
    let shown_h = f64::from(photo.height) * scale;
    let fits = shown_w <= f64::from(canvas_w) + 0.5 && shown_h <= f64::from(canvas_h) + 0.5;
    if fits {
        let display = Size::new(
            (shown_w.round() as u32).clamp(1, photo.width.max(1)),
            (shown_h.round() as u32).clamp(1, photo.height.max(1)),
        );
        (display, scale <= 1.0)
    } else {
        (fit_viewport_size(photo, canvas_w, canvas_h), false)
    }
}

/// 整幅纹理（盖住整张照片）的 Blit 落位：`(src_uv, dst_rect)`。
///
/// `pixel_aligned` 为 `Some(纹理尺寸)` 时纹理就是实际显示尺寸，照片起点对齐物理像素，避免 Blit 半像素
/// 重采样发虚；这时源窗口与目标矩形都取整张照片（照片可能被拖得一部分出了画布，Blit 只画落在画布内的
/// 部分）。不能拿裁过的可见源窗口去配整张照片的目标矩形，否则可见部分会被拉满整张照片的宽高而变形。
pub fn full_view_blit(
    vis: &VisibleRects,
    photo: Size,
    canvas_w: u32,
    canvas_h: u32,
    pixel_aligned: Option<Size>,
) -> ([f32; 4], [f32; 4]) {
    match pixel_aligned {
        Some(display) => {
            let cw = f64::from(canvas_w);
            let ch = f64::from(canvas_h);
            let left = vis.photo_left.round();
            let top = vis.photo_top.round();
            (
                [0.0, 0.0, 1.0, 1.0],
                [
                    (left / cw) as f32,
                    (top / ch) as f32,
                    (f64::from(display.width) / cw) as f32,
                    (f64::from(display.height) / ch) as f32,
                ],
            )
        }
        None => (vis.src_uv(photo), vis.dst_rect(canvas_w, canvas_h)),
    }
}

/// 「适应」倍率：扣掉四周装裱留白后整张放进画布（可以放大）。
pub fn fit_scale(photo: Size, canvas_w: u32, canvas_h: u32, padding: f64) -> f64 {
    let pw = f64::from(photo.width.max(1));
    let ph = f64::from(photo.height.max(1));
    let aw = (f64::from(canvas_w) - padding * 2.0).max(1.0);
    let ah = (f64::from(canvas_h) - padding * 2.0).max(1.0);
    (aw / pw).min(ah / ph)
}

/// 整张照片适应画布（扣除四周装裱留白，且不超过原图尺寸）的整幅渲染尺寸（与桌面预览 `fit_rect_in` 一致）。
pub fn fit_padded_size(photo: Size, canvas_w: u32, canvas_h: u32, padding: f64) -> Size {
    let scale = fit_scale(photo, canvas_w, canvas_h, padding).min(1.0);
    Size::new(
        ((f64::from(photo.width) * scale).round() as u32).clamp(1, photo.width.max(1)),
        ((f64::from(photo.height) * scale).round() as u32).clamp(1, photo.height.max(1)),
    )
}

/// 判断 1:1 满分辨率源图区域 `outer` 是否完全覆盖 `inner`（用于放大或微移时复用已有局部帧）。
pub fn region_contains(outer: RenderRegion, inner: RenderRegion) -> bool {
    let ox0 = outer.origin[0];
    let oy0 = outer.origin[1];
    let ox1 = ox0.saturating_add(outer.size.width);
    let oy1 = oy0.saturating_add(outer.size.height);
    let ix0 = inner.origin[0];
    let iy0 = inner.origin[1];
    let ix1 = ix0.saturating_add(inner.size.width);
    let iy1 = iy0.saturating_add(inner.size.height);
    ix0 >= ox0 && iy0 >= oy0 && ix1 <= ox1 && iy1 <= oy1
}

/// 计算已缓存的局部帧（覆盖源图矩形 `[sx, sy, sw, sh]`）在当前视口下的精确 Blit 窗口 `(src_uv, dst_rect)`。
/// 当平移或向外缩小使局部帧仅覆盖画布一部分时，只画与当前可见区域的交集，供叠画在整幅底图之上；
/// 局部帧完全移出当前画布时返回 `None`。
pub fn region_blit_rect(
    vis: &VisibleRects,
    frame_rect: [f64; 4],
    canvas_w: u32,
    canvas_h: u32,
    scale: f64,
) -> Option<([f32; 4], [f32; 4])> {
    let [vx0, vy0, vx1, vy1] = vis.source;
    let [sx, sy, sw, sh] = frame_rect;
    if sw <= 1e-6 || sh <= 1e-6 {
        return None;
    }
    let ix0 = vx0.max(sx);
    let iy0 = vy0.max(sy);
    let ix1 = vx1.min(sx + sw);
    let iy1 = vy1.min(sy + sh);
    if ix1 <= ix0 || iy1 <= iy0 {
        return None;
    }
    let cw = f64::from(canvas_w.max(1));
    let ch = f64::from(canvas_h.max(1));
    let cx0 = vis.photo_left + ix0 * scale;
    let cy0 = vis.photo_top + iy0 * scale;
    let cx1 = vis.photo_left + ix1 * scale;
    let cy1 = vis.photo_top + iy1 * scale;
    let src_uv = [
        ((ix0 - sx) / sw).clamp(0.0, 1.0) as f32,
        ((iy0 - sy) / sh).clamp(0.0, 1.0) as f32,
        ((ix1 - ix0) / sw).clamp(0.0, 1.0) as f32,
        ((iy1 - iy0) / sh).clamp(0.0, 1.0) as f32,
    ];
    let dst_rect = [
        (cx0 / cw) as f32,
        (cy0 / ch) as f32,
        ((cx1 - cx0) / cw) as f32,
        ((cy1 - cy0) / ch) as f32,
    ];
    Some((src_uv, dst_rect))
}

/// 整张照片适应画布（不放大）的渲染尺寸。
pub fn fit_viewport_size(photo: Size, canvas_w: u32, canvas_h: u32) -> Size {
    let pw = f64::from(photo.width.max(1));
    let ph = f64::from(photo.height.max(1));
    let cw = f64::from(canvas_w.max(1));
    let ch = f64::from(canvas_h.max(1));
    let scale = (cw / pw).min(ch / ph).min(1.0);
    Size::new(
        ((pw * scale).round() as u32).clamp(1, photo.width.max(1)),
        ((ph * scale).round() as u32).clamp(1, photo.height.max(1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blit 着色器的映射：画布归一化坐标 → 源纹理归一化坐标（与 `blit::BLIT_WGSL` 的 `fs_main` 一致）。
    fn blit_map(src_uv: [f32; 4], dst: [f32; 4], canvas_uv: (f64, f64)) -> (f64, f64) {
        let lx = (canvas_uv.0 - f64::from(dst[0])) / f64::from(dst[2]);
        let ly = (canvas_uv.1 - f64::from(dst[1])) / f64::from(dst[3]);
        (
            f64::from(src_uv[0]) + lx * f64::from(src_uv[2]),
            f64::from(src_uv[1]) + ly * f64::from(src_uv[3]),
        )
    }

    /// 画布上相隔 `d` 物理像素的两点，映射回源图后应相隔 `d / scale` 源图像素（横竖都一样，不变形）。
    fn assert_no_stretch(
        src_uv: [f32; 4],
        dst: [f32; 4],
        photo: Size,
        canvas: (u32, u32),
        view: ViewTransform,
        vis: &VisibleRects,
    ) {
        let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
        let [x0, y0, x1, y1] = vis.canvas;
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let d = 40.0;
        let a = blit_map(src_uv, dst, (cx / cw, cy / ch));
        let bx = blit_map(src_uv, dst, ((cx + d) / cw, cy / ch));
        let by = blit_map(src_uv, dst, (cx / cw, (cy + d) / ch));
        let dx_src = (bx.0 - a.0) * f64::from(photo.width);
        let dy_src = (by.1 - a.1) * f64::from(photo.height);
        let expect = d / view.scale;
        assert!(
            (dx_src - expect).abs() < 0.05 && (dy_src - expect).abs() < 0.05,
            "横向 {dx_src:.3}、纵向 {dy_src:.3} 源图像素，应都为 {expect:.3}"
        );
        // 画布上的点映射回源图后，应落在照片按视口变换算出的原位
        let expect_x = (cx - vis.photo_left) / view.scale;
        let got_x = a.0 * f64::from(photo.width);
        assert!(
            (got_x - expect_x).abs() < 1.0,
            "落位 {got_x:.2}，应为 {expect_x:.2}"
        );
    }

    /// 回归：照片整张比画布小但被拖得一部分出了画布（左侧），像素对齐分支不能把可见部分拉满整张照片。
    #[test]
    fn full_view_partially_off_canvas_is_not_stretched() {
        let photo = Size::new(3008, 2000);
        let canvas = (2800, 2400);
        let view = ViewTransform {
            scale: 0.6,
            pan: (-900.0, 0.0),
        };
        let (display, actual) = full_view_display(photo, canvas.0, canvas.1, view.scale);
        assert!(actual, "照片 {display:?} 应整张放得进画布");
        let vis = visible_rects(photo, canvas.0, canvas.1, view).expect("照片仍有一部分在画布内");
        assert!(vis.photo_left < 0.0, "照片左侧应已出画布");
        let (src_uv, dst) = full_view_blit(&vis, photo, canvas.0, canvas.1, Some(display));
        assert_no_stretch(src_uv, dst, photo, canvas, view, &vis);
        // 右、上、下各方向拖出也一样
        for pan in [(900.0, 0.0), (0.0, -800.0), (0.0, 800.0)] {
            let view = ViewTransform { scale: 0.6, pan };
            let vis = visible_rects(photo, canvas.0, canvas.1, view).unwrap();
            let (src_uv, dst) = full_view_blit(&vis, photo, canvas.0, canvas.1, Some(display));
            assert_no_stretch(src_uv, dst, photo, canvas, view, &vis);
        }
    }

    /// 照片超出画布（按适应尺寸渲染整幅）时，可见源窗口配可见目标矩形，同样不变形。
    #[test]
    fn full_view_larger_than_canvas_is_not_stretched() {
        let photo = Size::new(3008, 2000);
        let canvas = (1600, 1000);
        let view = ViewTransform {
            scale: 0.8,
            pan: (-300.0, 120.0),
        };
        let (_, actual) = full_view_display(photo, canvas.0, canvas.1, view.scale);
        assert!(!actual);
        let vis = visible_rects(photo, canvas.0, canvas.1, view).unwrap();
        let (src_uv, dst) = full_view_blit(&vis, photo, canvas.0, canvas.1, None);
        assert_no_stretch(src_uv, dst, photo, canvas, view, &vis);
    }

    /// 回归：小照片适应大画布时倍率超过门槛，整张都看得见，要渲染整幅才有直方图；放大到只看得见一部分才走局部。
    #[test]
    fn small_photo_enlarged_to_fit_renders_full_frame() {
        let photo = Size::new(2000, 1333);
        let (cw, ch) = (2600, 1800);
        let fit = fit_scale(photo, cw, ch, 36.0);
        assert!(fit > REGION_RENDER_THRESHOLD, "{fit}");
        let at = |scale| ViewTransform {
            scale,
            pan: (0.0, 0.0),
        };
        assert_eq!(partial_region(photo, cw, ch, at(fit)), None);
        assert_eq!(partial_region(photo, cw, ch, at(1.0)), None);
        assert_eq!(
            partial_region(photo, cw, ch, at(2.0)).map(|r| r.size),
            Some(Size::new(1300, 901))
        );
        // 大照片：适应时不到门槛，100% 时只看得见一部分。
        let large = Size::new(6000, 4000);
        assert_eq!(partial_region(large, cw, ch, at(0.42)), None);
        assert_eq!(
            partial_region(large, cw, ch, at(1.0)).map(|r| r.size),
            Some(Size::new(cw, ch))
        );
        // 对比原图：放大显示时纹理只有原图大小，不能当成实际显示尺寸去对齐像素。
        assert_eq!(full_view_display(photo, cw, ch, fit), (photo, false));
        assert_eq!(full_view_display(photo, cw, ch, 1.0), (photo, true));
    }

    #[test]
    fn fully_off_canvas_has_no_visible_rect() {
        let photo = Size::new(1000, 800);
        let view = ViewTransform {
            scale: 0.5,
            pan: (-2000.0, 0.0),
        };
        assert!(visible_rects(photo, 1200, 900, view).is_none());
    }

    #[test]
    fn fit_padded_size_and_region_contains_match_desktop_rules() {
        // 3:2 照片放进 2560×1600 画布、每边 40px 留白：有效画布 2480×1520，高度先顶到 -> 2280×1520。
        assert_eq!(
            fit_padded_size(Size::new(6000, 4000), 2560, 1600, 40.0),
            Size::new(2280, 1520)
        );
        // 小照片不放大超过原图尺寸。
        assert_eq!(
            fit_padded_size(Size::new(800, 600), 2560, 1600, 40.0),
            Size::new(800, 600)
        );

        let outer = RenderRegion {
            origin: [1000, 800],
            size: Size::new(1200, 900),
        };
        assert!(region_contains(outer, outer));
        assert!(region_contains(
            outer,
            RenderRegion {
                origin: [1200, 950],
                size: Size::new(600, 450),
            }
        ));
        assert!(!region_contains(
            outer,
            RenderRegion {
                origin: [999, 950],
                size: Size::new(600, 450),
            }
        ));
        assert!(!region_contains(
            outer,
            RenderRegion {
                origin: [1600, 950],
                size: Size::new(601, 450),
            }
        ));
    }

    #[test]
    fn region_blit_rect_clips_partial_overlap_and_offscreen_frames() {
        let photo = Size::new(6000, 4000);
        let canvas = (1000, 800);
        // 初始居中 1:1 缓存了源图 [2500..3500, 1600..2400]
        let frame_rect = [2500.0, 1600.0, 1000.0, 800.0];

        // 向右拖拽照片 200px：画布左侧 0..200 露出未渲染区域 [2300..2500]，右侧 200..1000 显示缓存左侧 0..800
        let panned = ViewTransform {
            scale: 1.0,
            pan: (200.0, 0.0),
        };
        let vis = visible_rects(photo, canvas.0, canvas.1, panned).unwrap();
        let (src_uv, dst_rect) =
            region_blit_rect(&vis, frame_rect, canvas.0, canvas.1, panned.scale).unwrap();
        assert!((src_uv[0] - 0.0).abs() < 1e-6);
        assert!((src_uv[2] - 0.8).abs() < 1e-6);
        assert!((dst_rect[0] - 0.2).abs() < 1e-6);
        assert!((dst_rect[2] - 0.8).abs() < 1e-6);

        // 大幅拖出缓存区域外时返回 None，避免拉伸越界采样
        let far = ViewTransform {
            scale: 1.0,
            pan: (1500.0, 0.0),
        };
        let vis_far = visible_rects(photo, canvas.0, canvas.1, far).unwrap();
        assert!(region_blit_rect(&vis_far, frame_rect, canvas.0, canvas.1, far.scale).is_none());
    }
}
