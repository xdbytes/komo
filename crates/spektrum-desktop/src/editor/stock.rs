//! 胶片与印放介质的实时缩略图选区数据模型（SIM-02、SIM-06）：
//! - 负片按厂商分组（`FUJIFILM`、`KODAK`），电影负片自动标注 `CINE`；
//! - 印放介质按「彩色相纸 → 电影正片」排序，电影正片同样标注 `CINE`；
//! - 所有条目按稳定顺序编号，直接映射到后台 GPU 缩略图渲染批次。

use std::sync::Arc;

use gpui_kit::*;
use spektrum_core::edit::EditState;
use spektrum_core::film::{FilmLibrary, StockKind};
use spektrum_core::pipeline::Size;

/// 缩略图选区的单个胶片或印放介质条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockTile {
    /// 在 `ThumbnailBatch` 中的稳定槽位索引。
    pub index: usize,
    /// 内部编号（如 `kodak-portra-400`），写入编辑状态。
    pub id: SharedString,
    /// 完整商品名（如 `Kodak Portra 400`），用于提示与无障碍标签。
    pub name: SharedString,
    /// 卡片下方显示的紧凑简称（去掉厂商前缀，如 `Portra 400`、`VISION3 250D`）。
    pub short_name: SharedString,
    /// 厂商分组标题（如 `FUJIFILM`、`KODAK`）。
    pub brand: &'static str,
    pub kind: StockKind,
    /// 是否为电影胶片/电影正片（缩略图左上角显示 `CINE` 微徽标）。
    pub is_cinema: bool,
}

/// 右侧「胶片」标签页的完整缩略图目录（负片按厂商分组 + 印放介质）。
#[derive(Clone, Debug)]
pub struct StockGallery {
    pub negative_groups: Vec<(&'static str, Vec<StockTile>)>,
    pub print_tiles: Vec<StockTile>,
    pub total_tiles: usize,
}

impl StockGallery {
    /// 从胶片库构建按厂商分组的缩略图目录。
    pub fn from_library(library: &FilmLibrary) -> Self {
        let mut negatives: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::Negative)
            .collect();
        negatives.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

        let mut next_index = 0usize;
        let mut negative_groups: Vec<(&'static str, Vec<StockTile>)> = Vec::new();
        for stock in negatives {
            let (brand, short) = split_brand_and_short(&stock.name);
            let is_cinema = stock.id.contains("vision3");
            let tile = StockTile {
                index: next_index,
                id: stock.id.clone().into(),
                name: stock.name.clone().into(),
                short_name: short.into(),
                brand,
                kind: StockKind::Negative,
                is_cinema,
            };
            next_index += 1;
            if let Some((_, list)) = negative_groups.iter_mut().find(|(b, _)| *b == brand) {
                list.push(tile);
            } else {
                negative_groups.push((brand, vec![tile]));
            }
        }

        let mut papers: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::Paper)
            .collect();
        papers.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

        let mut print_films: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::PrintFilm)
            .collect();
        print_films.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));

        let mut print_tiles = Vec::with_capacity(papers.len() + print_films.len());
        for stock in papers.into_iter().chain(print_films) {
            let (brand, short) = split_brand_and_short(&stock.name);
            let tile = StockTile {
                index: next_index,
                id: stock.id.clone().into(),
                name: stock.name.clone().into(),
                short_name: short.into(),
                brand,
                kind: stock.kind,
                is_cinema: stock.kind == StockKind::PrintFilm,
            };
            next_index += 1;
            print_tiles.push(tile);
        }

        Self {
            negative_groups,
            print_tiles,
            total_tiles: next_index,
        }
    }

    /// 基于当前编辑状态生成整批缩略图渲染参数：
    /// 前段遍历全部负片（沿用当前印放介质与曝光），后段遍历全部印放介质（沿用当前负片与曝光）。
    pub fn build_states(&self, base: &EditState) -> Vec<EditState> {
        let mut states = Vec::with_capacity(self.total_tiles);
        for (_, group) in &self.negative_groups {
            for tile in group {
                let mut s = base.clone();
                s.film.stock = tile.id.to_string();
                states.push(s);
            }
        }
        for tile in &self.print_tiles {
            let mut s = base.clone();
            s.print.paper = tile.id.to_string();
            states.push(s);
        }
        states
    }
}

fn split_brand_and_short(name: &str) -> (&'static str, String) {
    if let Some(rest) = name.strip_prefix("Kodak ") {
        ("KODAK", rest.to_owned())
    } else if let Some(rest) = name.strip_prefix("Fujicolor ") {
        ("FUJIFILM", rest.to_owned())
    } else if let Some(rest) = name.strip_prefix("Fujifilm ") {
        ("FUJIFILM", rest.to_owned())
    } else {
        ("OTHER", name.to_owned())
    }
}

/// 将缩略图 `RenderImage` 按原图比例居中完整装裱（contain）进圆角画框，
/// 使横图与竖图都能看全主体画面与天空/前景色彩变化，避免竖图被腰斩裁切。
pub fn render_thumb_tile_canvas(
    image: Arc<RenderImage>,
    photo_size: Size,
    corner_radius: Pixels,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let bw = f32::from(bounds.size.width).max(1.0);
            let bh = f32::from(bounds.size.height).max(1.0);
            let pw = (photo_size.width.max(1)) as f32;
            let ph = (photo_size.height.max(1)) as f32;
            let scale = (bw / pw).min(bh / ph);
            let draw_w = (pw * scale).max(1.0);
            let draw_h = (ph * scale).max(1.0);
            let rect = Bounds::new(
                point(
                    bounds.origin.x + px((bw - draw_w) * 0.5),
                    bounds.origin.y + px((bh - draw_h) * 0.5),
                ),
                size(px(draw_w), px(draw_h)),
            );
            if let Err(error) = window.paint_image(
                rect,
                bounds,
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
    use spektrum_core::edit::EditState;

    use super::StockGallery;

    #[test]
    fn gallery_groups_negatives_by_brand_and_lists_print_media() {
        let library = crate::films::load().unwrap();
        let gallery = StockGallery::from_library(&library);

        assert_eq!(gallery.total_tiles, 15);
        assert_eq!(gallery.negative_groups.len(), 2);
        assert_eq!(gallery.negative_groups[0].0, "FUJIFILM");
        assert_eq!(gallery.negative_groups[0].1.len(), 3);
        assert_eq!(gallery.negative_groups[1].0, "KODAK");
        assert_eq!(gallery.negative_groups[1].1.len(), 9);
        assert_eq!(gallery.print_tiles.len(), 3);

        // 电影负片与电影正片都标有 CINE 标记。
        let cine_neg = gallery.negative_groups[1]
            .1
            .iter()
            .filter(|t| t.is_cinema)
            .count();
        assert_eq!(cine_neg, 3);
        assert!(gallery.print_tiles.last().unwrap().is_cinema);

        // 生成的缩略图批次长度与槽位严格对应。
        let states = gallery.build_states(&EditState::default());
        assert_eq!(states.len(), 15);
        assert_eq!(states[14].print.paper, "kodak-vision-2383");
    }
}
