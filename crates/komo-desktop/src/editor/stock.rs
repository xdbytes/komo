//! 胶片与印放介质的实时缩略图选区 GPUI 视图辅助（SIM-02、SIM-06、D-39）。
//!
//! 目录分组、自然排序、简称与缩略图状态派生（`StockGallery`、`StockTile`、`natural_cmp`）
//! 已下沉至 `komo_core::film`，供桌面、Web 与移动端共用（D-42）。

use std::sync::Arc;

use gpui_kit::*;
pub use komo_core::film::{StockGallery, StockTile, natural_cmp};
use komo_core::pipeline::Size;

/// 选区缩略图画框允许的宽高比范围：竖图最多撑到正方形（栏高不随竖图猛涨），全景图不会压成细条。
/// 超出范围时画框露出中性灰衬底，照片仍完整显示。
const TILE_ASPECT_MIN: f32 = 1.0;
const TILE_ASPECT_MAX: f32 = 2.0;
/// 没有打开照片时的占位宽高比。
const TILE_ASPECT_DEFAULT: f32 = 1.5;

/// 选区缩略图画框的宽高比：同一批缩略图都是同一张照片，画框直接贴合照片比例。
pub fn tile_aspect(photo_size: Option<Size>) -> f32 {
    photo_size.map_or(TILE_ASPECT_DEFAULT, |size| {
        photo_aspect(size).clamp(TILE_ASPECT_MIN, TILE_ASPECT_MAX)
    })
}

/// 画框是否和照片同比例（照片铺满画框，不露衬底）。
pub fn tile_fits_photo(photo_size: Size) -> bool {
    (TILE_ASPECT_MIN..=TILE_ASPECT_MAX).contains(&photo_aspect(photo_size))
}

fn photo_aspect(size: Size) -> f32 {
    size.width.max(1) as f32 / size.height.max(1) as f32
}

/// 将缩略图 `RenderImage` 按原图比例居中完整装裱（contain）进画框，
/// 使横图与竖图都能看全主体画面与天空/前景色彩变化，避免竖图被腰斩裁切。
pub fn render_thumb_tile_canvas(
    image: Arc<RenderImage>,
    photo_size: Size,
    corner_radius: Pixels,
) -> impl IntoElement {
    thumb_canvas(image, corner_radius, move |bounds| {
        let bw = f32::from(bounds.size.width).max(1.0);
        let bh = f32::from(bounds.size.height).max(1.0);
        let pw = (photo_size.width.max(1)) as f32;
        let ph = (photo_size.height.max(1)) as f32;
        let scale = (bw / pw).min(bh / ph);
        let draw_w = (pw * scale).max(1.0);
        let draw_h = (ph * scale).max(1.0);
        Bounds::new(
            point(
                bounds.origin.x + px((bw - draw_w) * 0.5),
                bounds.origin.y + px((bh - draw_h) * 0.5),
            ),
            size(px(draw_w), px(draw_h)),
        )
    })
}

/// 选区缩略图：画框和照片同比例时铺满（不会因取整留下灰边），否则居中装裱、照片保持直角。
pub fn render_stock_thumb(
    image: Arc<RenderImage>,
    photo_size: Size,
    corner_radius: Pixels,
) -> AnyElement {
    if tile_fits_photo(photo_size) {
        thumb_canvas(image, corner_radius, |bounds| bounds).into_any_element()
    } else {
        render_thumb_tile_canvas(image, photo_size, px(0.0)).into_any_element()
    }
}

fn thumb_canvas(
    image: Arc<RenderImage>,
    corner_radius: Pixels,
    place: impl Fn(Bounds<Pixels>) -> Bounds<Pixels> + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let rect = place(bounds);
            if let Err(error) = window.paint_image(
                rect,
                rect,
                Corners::all(corner_radius),
                image.clone(),
                0,
                false,
            ) {
                log::error!("缩略图画进图集失败：{error:#}");
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use komo_core::edit::EditState;
    use komo_core::pipeline::Size;

    use super::{StockGallery, natural_cmp, tile_aspect, tile_fits_photo};

    #[test]
    fn tile_frame_follows_photo_aspect_within_limits() {
        let landscape = Size::new(3000, 2000);
        assert_eq!(tile_aspect(Some(landscape)), 1.5);
        assert!(tile_fits_photo(landscape));
        let portrait = Size::new(2000, 3000);
        assert_eq!(tile_aspect(Some(portrait)), 1.0);
        assert!(!tile_fits_photo(portrait));
        let panorama = Size::new(6000, 1000);
        assert_eq!(tile_aspect(Some(panorama)), 2.0);
        assert!(!tile_fits_photo(panorama));
        assert_eq!(tile_aspect(None), 1.5);
    }

    #[test]
    fn gallery_groups_negatives_by_brand_and_lists_print_media() {
        let library = crate::films::load().unwrap();
        let gallery = StockGallery::from_library(&library);

        assert_eq!(gallery.total_tiles, 31);
        assert_eq!(gallery.negative_groups.len(), 2);
        let fuji = &gallery.negative_groups[0];
        assert_eq!(fuji.0, "FUJIFILM");
        let fuji_names: Vec<&str> = fuji.1.iter().map(|t| t.short_name.as_str()).collect();
        assert_eq!(
            fuji_names,
            [
                "Pro 160C",
                "Pro 400H",
                "X-TRA 400",
                "Eterna Vivid 160",
                "Reala 500D"
            ]
        );
        let fuji_cine = fuji.1.iter().filter(|t| t.is_cinema).count();
        assert_eq!(fuji_cine, 2);
        let kodak = &gallery.negative_groups[1];
        assert_eq!(kodak.0, "KODAK");
        assert_eq!(kodak.1.len(), 7);
        let vision3: Vec<&str> = kodak
            .1
            .iter()
            .filter(|t| t.short_name.starts_with("VISION3"))
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(vision3, ["VISION3 500T"]);

        assert_eq!(gallery.reversal_groups.len(), 2);
        assert_eq!(gallery.reversal_groups[0].0, "FUJIFILM");
        let fuji_rev: Vec<&str> = gallery.reversal_groups[0]
            .1
            .iter()
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(
            fuji_rev,
            ["Astia 100F", "Provia 100F", "Velvia 50", "Velvia 100"]
        );
        assert_eq!(gallery.reversal_groups[1].0, "KODAK");
        let kodak_rev: Vec<&str> = gallery.reversal_groups[1]
            .1
            .iter()
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(kodak_rev, ["E100", "Kodachrome 64"]);

        let prints: Vec<&str> = gallery
            .print_tiles
            .iter()
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(
            prints,
            [
                "Ever-Beauty II",
                "Endura Premier",
                "Portra Endura",
                "Supra Endura",
                "Ultra Endura",
                "VISION 2383"
            ]
        );
        assert_eq!(gallery.print_tiles[0].brand, "FUJIFILM");

        let cine_neg = gallery.negative_groups[1]
            .1
            .iter()
            .filter(|t| t.is_cinema)
            .count();
        assert_eq!(cine_neg, 1);
        assert!(gallery.print_tiles.last().unwrap().is_cinema);

        assert_eq!(gallery.bw_negative_groups.len(), 1);
        assert_eq!(gallery.bw_negative_groups[0].0, "KODAK");
        let bw: Vec<&str> = gallery.bw_negative_groups[0]
            .1
            .iter()
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(bw, ["T-Max 100", "T-Max 400", "Tri-X 400"]);
        assert!(
            gallery.bw_negative_groups[0]
                .1
                .iter()
                .all(|tile| !tile.is_cinema)
        );
        let bw_papers: Vec<&str> = gallery
            .bw_paper_tiles
            .iter()
            .map(|t| t.short_name.as_str())
            .collect();
        assert_eq!(bw_papers, ["FB Warmtone", "V RC Deluxe"]);
        assert_eq!(gallery.bw_paper_tiles[0].brand, "ILFORD");
        assert_eq!(gallery.bw_paper_tiles[1].index, 28);
        assert_eq!(gallery.direct_scan_tiles.len(), 2);
        assert_eq!(gallery.direct_scan_tiles[0].id, "direct-scan-standard");
        assert_eq!(gallery.direct_scan_tiles[0].index, 29);
        assert_eq!(gallery.direct_scan_tiles[1].id, "direct-scan-soft");
        assert_eq!(gallery.direct_scan_tiles[1].index, 30);

        let states = gallery.build_states(&EditState::default(), &library, false);
        assert_eq!(states.len(), 31);
        assert!(states.iter().all(|s| !s.grain.is_enabled()));
        assert_eq!(states[0].film.stock, "fujicolor-pro-160c");
        assert_eq!(states[0].print.paper, "fujicolor-ever-beauty-type-ii");
        let ektar_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id == "kodak-ektar-100")
            .unwrap()
            .index;
        let vision_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id == "kodak-vision3-500t")
            .unwrap()
            .index;
        let portra_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id == "kodak-portra-400")
            .unwrap()
            .index;
        let reala_idx = gallery.negative_groups[0]
            .1
            .iter()
            .find(|t| t.id == "fujifilm-reala-500d")
            .unwrap()
            .index;
        assert_eq!(states[ektar_idx].print.paper, "kodak-supra-endura");
        assert_eq!(states[vision_idx].print.paper, "kodak-vision-2383");
        assert_eq!(states[reala_idx].print.paper, "kodak-vision-2383");
        assert_eq!(states[portra_idx].print.paper, "kodak-portra-endura");
        assert_eq!(states[29].print.paper, "direct-scan-standard");
        assert_eq!(states[30].print.paper, "direct-scan-soft");

        let mut locked_base = EditState::default();
        locked_base.print.paper = "direct-scan-standard".into();
        let locked_states = gallery.build_states(&locked_base, &library, true);
        assert_eq!(locked_states[ektar_idx].print.paper, "direct-scan-standard");
        assert_eq!(
            locked_states[vision_idx].print.paper,
            "direct-scan-standard"
        );

        assert_eq!(states[24].film.stock, "kodak-t-max-100");
        assert_eq!(states[28].film.stock, "kodak-t-max-100");
        assert_eq!(states[28].print.bw_paper, "ilford-multigrade-v-rc");
        assert_eq!(states[12].film.stock, "fujichrome-astia-100f");
        assert_eq!(states[23].print.paper, "kodak-vision-2383");

        let mut rev_base = EditState::default();
        rev_base.film.stock = "fujichrome-velvia-50".into();
        let rev_states = gallery.build_states(&rev_base, &library, false);
        assert_eq!(rev_states[23].film.stock, "kodak-portra-400");
        assert_eq!(rev_states[23].print.paper, "kodak-vision-2383");
        assert_eq!(rev_states[29].film.stock, "kodak-portra-400");
        assert_eq!(rev_states[29].print.paper, "direct-scan-standard");

        let mut bw_base = EditState::default();
        bw_base.film.stock = "kodak-tri-x-400".into();
        let bw_states = gallery.build_states(&bw_base, &library, false);
        assert_eq!(bw_states[18].film.stock, "kodak-portra-400");
        assert_eq!(bw_states[27].film.stock, "kodak-tri-x-400");
        assert_eq!(
            bw_states[27].print.bw_paper,
            "ilford-multigrade-fb-warmtone"
        );
    }

    #[test]
    fn natural_order_compares_numbers_by_value() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("Kodak VISION3 50D", "Kodak VISION3 200T"), Less);
        assert_eq!(
            natural_cmp("Kodak VISION3 500T", "Kodak VISION3 50D"),
            Greater
        );
        assert_eq!(
            natural_cmp("Fujicolor Pro 160C", "Fujicolor Pro 160S"),
            Less
        );
        assert_eq!(natural_cmp("Kodak Portra 400", "Kodak Portra 400"), Equal);
        assert_eq!(natural_cmp("Kodak Gold", "Kodak Gold 200"), Less);
    }
}
