//! 胶片与印放介质的目录分组与实时缩略图状态派生（SIM-02、SIM-06、D-39、D-42）：
//! - 彩色负片按厂商分组（`FUJIFILM`、`KODAK`），组内按商品名的自然顺序（数字按大小：VISION3 50D 在
//!   200T 前面），电影负片自动标注「电影」；
//! - 彩色正片（反转片）按厂商分组（`FUJIFILM`、`KODAK`），组内按自然顺序排列；
//! - 印放介质按「彩色相纸 → 电影正片」排序，电影正片同样标注「电影」；
//! - 黑白负片按厂商分组，黑白相纸单列（阶段 3，D-39）：选中黑白负片时印放区换成黑白相纸；
//! - 末尾追加内置底片直扫两档（`direct-scan-standard`、`direct-scan-soft`）；
//! - 所有条目按稳定顺序编号，桌面、Web 与移动端共用同一份分组顺序、简称与缩略图派生规则。

use serde::Serialize;

use super::{DEFAULT_NEGATIVE, DirectScanProfile, FilmLibrary, StockKind};
use crate::edit::EditState;

/// 缩略图选区的单个胶片或印放介质条目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StockTile {
    /// 在缩略图渲染批次中的稳定槽位索引。
    pub index: usize,
    /// 内部编号（如 `kodak-portra-400`、`direct-scan-standard`），写入编辑状态。
    pub id: String,
    /// 完整商品名（如 `Kodak Portra 400`），用于提示与无障碍标签。
    pub name: String,
    /// 缩略图下方显示的紧凑简称（去掉厂商前缀，如 `Portra 400`、`VISION3 250D`、`X-TRA 400`、`Velvia 50`）。
    pub short_name: String,
    /// 厂商分组标题（如 `FUJIFILM`、`KODAK`）。
    pub brand: &'static str,
    pub kind: StockKind,
    /// 是否为电影胶片/电影正片（缩略图左上角显示「电影」微徽标）。
    pub is_cinema: bool,
    /// 若为内置彩色负片底片直扫配置，标明对应档位（规格第 23 节，Phase 1）。
    pub direct_scan: Option<DirectScanProfile>,
}

/// 胶片栏的完整目录（彩色负片、彩色正片、黑白负片各按厂商分组 + 彩色印放介质 + 黑白相纸 + 底片直扫）。
/// 槽位顺序：彩色负片、彩色正片、彩色印放介质、黑白负片、黑白相纸、底片直扫（新增项追加在最后，原有槽位不变）。
#[derive(Clone, Debug, Serialize)]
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
                let is_cinema = is_cinema_stock(&stock.id, kind);
                let tile = StockTile {
                    index: *next_index,
                    id: stock.id.clone(),
                    name: stock.name.clone(),
                    short_name: tile_label(short),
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
                id: stock.id.clone(),
                name: stock.name.clone(),
                short_name: tile_label(short),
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
                    id: stock.id.clone(),
                    name: stock.name.clone(),
                    short_name: tile_label(short),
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
                    id: profile.id().to_string(),
                    name: profile.ascii_name().to_string(),
                    short_name: short.to_string(),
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
            .map(|tile| tile.id.clone())
    }

    /// 基于当前编辑状态生成整批缩略图渲染参数：
    /// - 彩色负片：未手动锁定介质（`!paper_locked`）时按各自推荐默认介质渲染预览（修订 D-34），
    ///   手动锁定后统一使用当前选中的印放介质或底片直扫；
    /// - 彩色正片：直扫，沿用当前曝光与效果；
    /// - 彩色印放介质与底片直扫：当前为彩色负片时沿用当前负片，否则用默认负片作为试样基底；
    /// - 全部缩略图关闭物理颗粒（`Grain::off()`）、去掉边框与构图裁切：约 180 px 的小图上颗粒不到 1 个码值，
    ///   且胶片试样保持稳定画幅，避免极端裁切拉扁或每次调整构图触发整栏重渲。
    pub fn build_states(
        &self,
        base: &EditState,
        library: &FilmLibrary,
        paper_locked: bool,
    ) -> Vec<EditState> {
        let mut thumb_base = base.clone();
        thumb_base.grain = super::Grain::off();
        thumb_base.border.style = crate::edit::BorderStyle::None;
        thumb_base.composition.reset();
        thumb_base.date_stamp = crate::edit::DateStamp::default();
        let mut states = Vec::with_capacity(self.total_tiles);
        for (_, group) in &self.negative_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.clone();
                if !paper_locked {
                    s.print.paper = library.recommended_paper(&tile.id);
                }
                states.push(s);
            }
        }
        for (_, group) in &self.reversal_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.clone();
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
            s.print.paper = tile.id.clone();
            states.push(s);
        }
        for (_, group) in &self.bw_negative_groups {
            for tile in group {
                let mut s = thumb_base.clone();
                s.film.stock = tile.id.clone();
                states.push(s);
            }
        }
        let bw_negative = self.bw_sample_negative(&thumb_base, library);
        for tile in &self.bw_paper_tiles {
            let mut s = thumb_base.clone();
            if let Some(negative) = &bw_negative {
                s.film.stock = negative.clone();
            }
            s.print.bw_paper = tile.id.clone();
            states.push(s);
        }
        for tile in &self.direct_scan_tiles {
            let mut s = thumb_base.clone();
            if !active_is_color_negative {
                s.film.stock = DEFAULT_NEGATIVE.to_string();
            }
            s.print.paper = tile.id.clone();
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
/// `Multigrade V RC Deluxe` → `V RC Deluxe`、`Eastman Double-X 5222` → `Double-X 5222`、`VISION Premier 2393` → `Premier 2393`。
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
    if let Some(rest) = short.strip_prefix("Eastman ") {
        return rest.to_owned();
    }
    if let Some(rest) = short.strip_prefix("VISION ")
        && rest.starts_with("Premier")
    {
        return rest.to_owned();
    }
    short.replace(" Paper Type ", " ")
}

/// 判定是否为电影胶片或电影正片（缩略图左上角显示「电影」微徽标，桌面端与 Web 端统一口径）。
fn is_cinema_stock(id: &str, kind: StockKind) -> bool {
    kind == StockKind::PrintFilm
        || matches!(
            id,
            "fujifilm-reala-500d" | "fujifilm-eterna-vivid-160" | "kodak-double-x-5222"
        )
        || id.contains("vision3")
}

#[cfg(test)]
mod tests {
    use super::natural_cmp;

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
