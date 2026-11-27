//! 胶片与印放介质的实时缩略图选区数据模型（SIM-02、SIM-06、D-39）：
//! - 彩色负片按厂商分组（`FUJIFILM`、`KODAK`），组内按商品名的自然顺序（数字按大小：VISION3 50D 在
//!   200T 前面），电影负片自动标注「电影」；
//! - 彩色正片（反转片）按厂商分组（`FUJIFILM`、`KODAK`），组内按自然顺序排列；
//! - 印放介质按「彩色相纸 → 电影正片」排序，电影正片同样标注「电影」；
//! - 黑白负片按厂商分组，黑白相纸单列（阶段 3，D-39）：选中黑白负片时印放区换成黑白相纸；
//! - 所有条目按稳定顺序编号，直接映射到后台 GPU 缩略图渲染批次。

use std::sync::Arc;

use gpui_kit::*;
use spektrum_core::edit::EditState;
use spektrum_core::film::{DEFAULT_NEGATIVE, DirectScanProfile, FilmLibrary, StockKind};
use spektrum_core::pipeline::Size;

/// 缩略图选区的单个胶片或印放介质条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockTile {
    /// 在 `ThumbnailBatch` 中的稳定槽位索引。
    pub index: usize,
    /// 内部编号（如 `kodak-portra-400`、`direct-scan-standard`），写入编辑状态。
    pub id: SharedString,
    /// 完整商品名（如 `Kodak Portra 400`），用于提示与无障碍标签。
    pub name: SharedString,
    /// 缩略图下方显示的紧凑简称（去掉厂商前缀，如 `Portra 400`、`VISION3 250D`、`X-TRA 400`、`Velvia 50`）。
    pub short_name: SharedString,
    /// 厂商分组标题（如 `FUJIFILM`、`KODAK`）。
    pub brand: &'static str,
    pub kind: StockKind,
    /// 是否为电影胶片/电影正片（缩略图左上角显示「电影」微徽标）。
    pub is_cinema: bool,
    /// 若为内置彩色负片底片直扫配置，标明对应档位（规格第 23 节，Phase 1）。
    pub direct_scan: Option<DirectScanProfile>,
}

/// 左侧胶片栏的完整缩略图目录（彩色负片、彩色正片、黑白负片各按厂商分组 + 彩色印放介质 + 黑白相纸 + 底片直扫）。
/// 槽位顺序：彩色负片、彩色正片、彩色印放介质、黑白负片、黑白相纸、底片直扫（新增项追加在最后，原有槽位不变）。
#[derive(Clone, Debug)]
pub struct StockGallery {
    pub negative_groups: Vec<(&'static str, Vec<StockTile>)>,
    pub reversal_groups: Vec<(&'static str, Vec<StockTile>)>,
    pub print_tiles: Vec<StockTile>,
    pub bw_negative_groups: Vec<(&'static str, Vec<StockTile>)>,
    pub bw_paper_tiles: Vec<StockTile>,
    pub direct_scan_tiles: Vec<StockTile>,
    pub total_tiles: usize,
}

impl StockGallery {
    /// 从胶片库构建按厂商分组的缩略图目录。
    pub fn from_library(library: &FilmLibrary) -> Self {
        let mut next_index = 0usize;
        let group_by_brand = |kind: StockKind, next_index: &mut usize| {
            let mut stocks: Vec<_> = library
                .stocks()
                .filter(|stock| stock.kind == kind)
                .collect();
            stocks.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
            let mut groups: Vec<(&'static str, Vec<StockTile>)> = Vec::new();
            for stock in stocks {
                let (brand, short) = split_brand_and_short(&stock.name);
                let is_cinema = kind == StockKind::Negative && stock.id.contains("vision3");
                let tile = StockTile {
                    index: *next_index,
                    id: stock.id.clone().into(),
                    name: stock.name.clone().into(),
                    short_name: tile_label(short).into(),
                    brand,
                    kind,
                    is_cinema,
                    direct_scan: None,
                };
                *next_index += 1;
                if let Some((_, list)) = groups.iter_mut().find(|(b, _)| *b == brand) {
                    list.push(tile);
                } else {
                    groups.push((brand, vec![tile]));
                }
            }
            groups
        };

        let negative_groups = group_by_brand(StockKind::Negative, &mut next_index);
        let reversal_groups = group_by_brand(StockKind::Reversal, &mut next_index);

        let mut papers: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::Paper)
            .collect();
        papers.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));

        let mut print_films: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::PrintFilm)
            .collect();
        print_films.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));

        let mut print_tiles = Vec::with_capacity(papers.len() + print_films.len());
        for stock in papers.into_iter().chain(print_films) {
            let (brand, short) = split_brand_and_short(&stock.name);
            let tile = StockTile {
                index: next_index,
                id: stock.id.clone().into(),
                name: stock.name.clone().into(),
                short_name: tile_label(short).into(),
                brand,
                kind: stock.kind,
                is_cinema: stock.kind == StockKind::PrintFilm,
                direct_scan: None,
            };
            next_index += 1;
            print_tiles.push(tile);
        }

        let bw_negative_groups = group_by_brand(StockKind::BwNegative, &mut next_index);
        let mut bw_papers: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::BwPaper)
            .collect();
        bw_papers.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
        let bw_paper_tiles = bw_papers
            .into_iter()
            .map(|stock| {
                let (brand, short) = split_brand_and_short(&stock.name);
                let tile = StockTile {
                    index: next_index,
                    id: stock.id.clone().into(),
                    name: stock.name.clone().into(),
                    short_name: tile_label(short).into(),
                    brand,
                    kind: stock.kind,
                    is_cinema: false,
                    direct_scan: None,
                };
                next_index += 1;
                tile
            })
            .collect();

        // 内置彩色负片底片直扫两档（标准 / 柔顺），追加在末尾保持既有槽位稳定。
        let direct_scan_tiles = DirectScanProfile::ALL
            .into_iter()
            .map(|profile| {
                let short = match profile {
                    DirectScanProfile::Standard => "Standard",
                    DirectScanProfile::Soft => "Soft",
                };
                let tile = StockTile {
                    index: next_index,
                    id: profile.id().into(),
                    name: profile.ascii_name().into(),
                    short_name: short.into(),
                    brand: "SCANNER",
                    kind: StockKind::Paper,
                    is_cinema: false,
                    direct_scan: Some(profile),
                };
                next_index += 1;
                tile
            })
            .collect();

        Self {
            negative_groups,
            reversal_groups,
            print_tiles,
            bw_negative_groups,
            bw_paper_tiles,
            direct_scan_tiles,
            total_tiles: next_index,
        }
    }

    /// 黑白相纸试样用的负片：当前是黑白负片就用它，否则用目录里第一款黑白负片。
    fn bw_sample_negative(&self, base: &EditState, library: &FilmLibrary) -> Option<String> {
        if library
            .get(&base.film.stock)
            .is_some_and(|stock| stock.kind.is_bw_negative())
        {
            return Some(base.film.stock.clone());
        }
        self.bw_negative_groups
            .first()
            .and_then(|(_, tiles)| tiles.first())
            .map(|tile| tile.id.to_string())
    }

    /// 基于当前编辑状态生成整批缩略图渲染参数：
    /// - 彩色负片：未手动锁定介质（`!paper_locked`）时按各自推荐默认介质渲染预览（修订 D-34），
    ///   手动锁定后统一使用当前选中的印放介质或底片直扫；
    /// - 彩色正片：直扫，沿用当前曝光与效果；
    /// - 彩色印放介质与底片直扫：当前为彩色负片时沿用当前负片，否则用默认负片作为试样基底。
    pub fn build_states(
        &self,
        base: &EditState,
        library: &FilmLibrary,
        paper_locked: bool,
    ) -> Vec<EditState> {
        // 180 px 缩略图上（~200 μm/px）物理颗粒视觉差异 < 1 个 8 位码值；关闭缩略图颗粒可避免
        // 左侧胶片栏每批 26 款胶片在 GPU 队列上轮番重建颗粒瓦片（节省 ~0.8 s 抢占与数十 MiB 显存）。
        let mut thumb_base = base.clone();
        thumb_base.film.grain = 0.0;
        let mut states = Vec::with_capacity(self.total_tiles);
        for (_, group) in &self.negative_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.to_string();
                if !paper_locked {
                    s.print.paper = library.recommended_paper(&tile.id).to_string();
                }
                states.push(s);
            }
        }
        for (_, group) in &self.reversal_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.to_string();
                states.push(s);
            }
        }
        // 彩色印放介质与底片直扫的试样要一款彩色负片：当前是正片或黑白负片时改用默认负片。
        let active_is_color_negative = library
            .get(&thumb_base.film.stock)
            .is_some_and(|stock| stock.kind == StockKind::Negative);
        for tile in &self.print_tiles {
            let mut s = thumb_base.clone();
            if !active_is_color_negative {
                s.film.stock = DEFAULT_NEGATIVE.to_string();
            }
            s.print.paper = tile.id.to_string();
            states.push(s);
        }
        for (_, group) in &self.bw_negative_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.to_string();
                states.push(s);
            }
        }
        let bw_negative = self.bw_sample_negative(&thumb_base, library);
        for tile in &self.bw_paper_tiles {
            let mut s = thumb_base.clone();
            if let Some(negative) = &bw_negative {
                s.film.stock = negative.clone();
            }
            s.print.bw_paper = tile.id.to_string();
            states.push(s);
        }
        for tile in &self.direct_scan_tiles {
            let mut s = thumb_base.clone();
            if !active_is_color_negative {
                s.film.stock = DEFAULT_NEGATIVE.to_string();
            }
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
    } else if let Some(rest) = name.strip_prefix("Fujichrome ") {
        ("FUJIFILM", rest.to_owned())
    } else if let Some(rest) = name.strip_prefix("Fujifilm ") {
        ("FUJIFILM", rest.to_owned())
    } else if let Some(rest) = name.strip_prefix("Ilford ") {
        ("ILFORD", rest.to_owned())
    } else {
        ("OTHER", name.to_owned())
    }
}

/// 商品名的自然顺序：连续的数字按数值比，其余按字符比（`VISION3 50D` < `VISION3 200T`，
/// `Pro 160C` < `Pro 400H`）。
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut n: u64 = 0;
                    while let Some(d) = it.peek().and_then(|c| c.to_digit(10)) {
                        n = n.saturating_mul(10).saturating_add(u64::from(d));
                        it.next();
                    }
                    n
                };
                let (n, m) = (take(&mut a), take(&mut b));
                if n != m {
                    return n.cmp(&m);
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

/// 缩略图下方只有一行，放不下的系列名略去，保住感光度与型号后缀（悬停提示里有全名）：
/// `Superia X-TRA 400` → `X-TRA 400`、`Ektachrome E100VS` → `E100VS`、`Ever-Beauty Paper Type II` → `Ever-Beauty II`、
/// `Multigrade V RC Deluxe` → `V RC Deluxe`。
fn tile_label(short: String) -> String {
    if let Some(rest) = short.strip_prefix("Superia ")
        && rest.starts_with("X-TRA")
    {
        return rest.to_owned();
    }
    if let Some(rest) = short.strip_prefix("Ektachrome ")
        && rest.starts_with('E')
    {
        return rest.to_owned();
    }
    if let Some(rest) = short.strip_prefix("Multigrade ") {
        return rest.to_owned();
    }
    short.replace(" Paper Type ", " ")
}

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
    use spektrum_core::edit::EditState;

    use spektrum_core::pipeline::Size;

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

        assert_eq!(gallery.total_tiles, 36);
        assert_eq!(gallery.negative_groups.len(), 2);
        let fuji = &gallery.negative_groups[0];
        assert_eq!(fuji.0, "FUJIFILM");
        let fuji_names: Vec<&str> = fuji.1.iter().map(|t| t.short_name.as_ref()).collect();
        assert_eq!(
            fuji_names,
            ["C200", "Pro 160C", "Pro 160S", "Pro 400H", "X-TRA 400"]
        );
        let kodak = &gallery.negative_groups[1];
        assert_eq!(kodak.0, "KODAK");
        assert_eq!(kodak.1.len(), 11);
        let vision3: Vec<&str> = kodak
            .1
            .iter()
            .filter(|t| t.short_name.starts_with("VISION3"))
            .map(|t| t.short_name.as_ref())
            .collect();
        assert_eq!(
            vision3,
            [
                "VISION3 50D",
                "VISION3 200T",
                "VISION3 250D",
                "VISION3 500T"
            ]
        );

        // 彩色正片（反转片）按厂商分组（FUJIFILM 4 款 + KODAK 3 款）。
        assert_eq!(gallery.reversal_groups.len(), 2);
        assert_eq!(gallery.reversal_groups[0].0, "FUJIFILM");
        let fuji_rev: Vec<&str> = gallery.reversal_groups[0]
            .1
            .iter()
            .map(|t| t.short_name.as_ref())
            .collect();
        assert_eq!(
            fuji_rev,
            ["Astia 100F", "Provia 100F", "Velvia 50", "Velvia 100"]
        );
        assert_eq!(gallery.reversal_groups[1].0, "KODAK");
        let kodak_rev: Vec<&str> = gallery.reversal_groups[1]
            .1
            .iter()
            .map(|t| t.short_name.as_ref())
            .collect();
        assert_eq!(kodak_rev, ["E100", "E100VS", "Kodachrome 64"]);

        let prints: Vec<&str> = gallery
            .print_tiles
            .iter()
            .map(|t| t.short_name.as_ref())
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

        // 电影负片与电影正片都标有「电影」标记。
        let cine_neg = gallery.negative_groups[1]
            .1
            .iter()
            .filter(|t| t.is_cinema)
            .count();
        assert_eq!(cine_neg, 4);
        assert!(gallery.print_tiles.last().unwrap().is_cinema);

        // 黑白负片（KODAK 3 款）与黑白相纸（ILFORD 2 款）追加在最后，原有槽位不变。
        assert_eq!(gallery.bw_negative_groups.len(), 1);
        assert_eq!(gallery.bw_negative_groups[0].0, "KODAK");
        let bw: Vec<&str> = gallery.bw_negative_groups[0]
            .1
            .iter()
            .map(|t| t.short_name.as_ref())
            .collect();
        assert_eq!(bw, ["T-Max 100", "T-Max 400", "Tri-X 400"]);
        let bw_papers: Vec<&str> = gallery
            .bw_paper_tiles
            .iter()
            .map(|t| t.short_name.as_ref())
            .collect();
        assert_eq!(bw_papers, ["FB Warmtone", "V RC Deluxe"]);
        assert_eq!(gallery.bw_paper_tiles[0].brand, "ILFORD");
        assert_eq!(gallery.bw_paper_tiles[1].index, 33);
        assert_eq!(gallery.direct_scan_tiles.len(), 2);
        assert_eq!(
            gallery.direct_scan_tiles[0].id.as_ref(),
            "direct-scan-standard"
        );
        assert_eq!(gallery.direct_scan_tiles[0].index, 34);
        assert_eq!(gallery.direct_scan_tiles[1].id.as_ref(), "direct-scan-soft");
        assert_eq!(gallery.direct_scan_tiles[1].index, 35);

        // 生成的缩略图批次长度与槽位严格对应；未锁定时各彩色负片按各自推荐默认介质预览（修订 D-34），
        // 且全部缩略图关闭物理颗粒以避免 26 款胶片在 GPU 队列上轮番重建颗粒瓦片。
        let states = gallery.build_states(&EditState::default(), &library, false);
        assert_eq!(states.len(), 36);
        assert!(states.iter().all(|s| s.film.grain == 0.0));
        let ektar_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id.as_ref() == "kodak-ektar-100")
            .unwrap()
            .index;
        let vision_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id.as_ref() == "kodak-vision3-250d")
            .unwrap()
            .index;
        let portra_idx = gallery.negative_groups[1]
            .1
            .iter()
            .find(|t| t.id.as_ref() == "kodak-portra-400")
            .unwrap()
            .index;
        assert_eq!(states[ektar_idx].print.paper, "kodak-endura-premier");
        assert_eq!(states[vision_idx].print.paper, "kodak-vision-2383");
        assert_eq!(states[portra_idx].print.paper, "kodak-supra-endura");
        assert_eq!(states[34].print.paper, "direct-scan-standard");
        assert_eq!(states[35].print.paper, "direct-scan-soft");

        // 手动锁定为底片直扫后，全部彩色负片缩略图统一使用锁定介质。
        let mut locked_base = EditState::default();
        locked_base.print.paper = "direct-scan-standard".into();
        let locked_states = gallery.build_states(&locked_base, &library, true);
        assert_eq!(locked_states[ektar_idx].print.paper, "direct-scan-standard");
        assert_eq!(
            locked_states[vision_idx].print.paper,
            "direct-scan-standard"
        );

        assert_eq!(states[29].film.stock, "kodak-t-max-100");
        // 当前是彩色负片时，黑白相纸试样用第一款黑白负片。
        assert_eq!(states[33].film.stock, "kodak-t-max-100");
        assert_eq!(states[33].print.bw_paper, "ilford-multigrade-v-rc");
        assert_eq!(states[16].film.stock, "fujichrome-astia-100f");
        assert_eq!(states[28].print.paper, "kodak-vision-2383");

        // 选中正片时，印放与直扫试样槽位自动回退默认负片作为基底以展示真实差异。
        let mut rev_base = EditState::default();
        rev_base.film.stock = "fujichrome-velvia-50".into();
        let rev_states = gallery.build_states(&rev_base, &library, false);
        assert_eq!(rev_states[28].film.stock, "kodak-portra-400");
        assert_eq!(rev_states[28].print.paper, "kodak-vision-2383");
        assert_eq!(rev_states[34].film.stock, "kodak-portra-400");
        assert_eq!(rev_states[34].print.paper, "direct-scan-standard");

        // 选中黑白负片时：彩色印放试样回退默认负片，黑白相纸试样沿用当前黑白负片。
        let mut bw_base = EditState::default();
        bw_base.film.stock = "kodak-tri-x-400".into();
        let bw_states = gallery.build_states(&bw_base, &library, false);
        assert_eq!(bw_states[23].film.stock, "kodak-portra-400");
        assert_eq!(bw_states[32].film.stock, "kodak-tri-x-400");
        assert_eq!(
            bw_states[32].print.bw_paper,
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
