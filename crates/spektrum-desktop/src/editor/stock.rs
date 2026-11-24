//! 胶片、印放介质的下拉选择：按商品名显示，值是内部编号（SIM-06：显示名和编号分开，
//! 编辑状态只存编号）。印放介质按「彩色相纸 / 电影正片」分组展示，允许与任意负片自由搭配（D-36）。

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SearchableVec, SelectDelegate, SelectGroup, SelectItem};
use gpui_kit::*;
use rust_i18n::t;
use spektrum_core::film::{FilmLibrary, StockKind};

/// 下拉选择的一项。
#[derive(Clone, Debug, PartialEq)]
pub struct StockChoice {
    /// 内部编号，例如 `kodak-portra-400`。
    id: SharedString,
    /// 商品名，例如 Kodak Portra 400。
    name: SharedString,
}

/// 负片下拉选择的全部项，按商品名排。
pub type StockChoices = Vec<StockChoice>;

/// 印放介质下拉选择：按「彩色相纸」与「电影正片」分组显示（D-36）。
pub type PrintMediaChoices = SearchableVec<SelectGroup<StockChoice>>;

impl StockChoice {
    /// 胶片库里全部彩色负片，按商品名排。
    pub fn list_negatives(library: &FilmLibrary) -> StockChoices {
        Self::sorted_by_kind(library, StockKind::Negative)
    }

    /// 胶片库里全部印放介质，按「彩色相纸」「电影正片」分组显示（D-36）。
    pub fn list_print_media(library: &FilmLibrary) -> PrintMediaChoices {
        let mut groups = Vec::new();
        let papers = Self::sorted_by_kind(library, StockKind::Paper);
        if !papers.is_empty() {
            groups.push(SelectGroup::new(t!("inspector.paper_group")).items(papers));
        }
        let print_films = Self::sorted_by_kind(library, StockKind::PrintFilm);
        if !print_films.is_empty() {
            groups.push(SelectGroup::new(t!("inspector.print_film_group")).items(print_films));
        }
        SearchableVec::new(groups)
    }

    fn sorted_by_kind(library: &FilmLibrary, kind: StockKind) -> Vec<Self> {
        let mut items: Vec<Self> = library
            .stocks()
            .filter(|stock| stock.kind == kind)
            .map(|stock| Self {
                id: stock.id.clone().into(),
                name: stock.name.clone().into(),
            })
            .collect();
        items.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        items
    }

    /// `id` 在负片 `choices` 里的位置；没有时是 `None`。
    pub fn position(choices: &[Self], id: &str) -> Option<IndexPath> {
        choices
            .iter()
            .position(|choice| choice.id == id)
            .map(|row| IndexPath::default().row(row))
    }

    /// `id` 在分组印放介质 `choices` 里的位置；没有时是 `None`。
    pub fn print_media_position(choices: &PrintMediaChoices, id: &str) -> Option<IndexPath> {
        let target = SharedString::from(id.to_owned());
        choices.position(&target)
    }
}

impl SelectItem for StockChoice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn value(&self) -> &SharedString {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::IndexPath;
    use gpui_kit::component::select::SelectDelegate;

    use super::StockChoice;

    /// 仓库的胶片包：负片 12 款；印放介质分「彩色相纸」（2 款）和「电影正片」（1 款）两组。
    #[test]
    fn lists_repository_stocks_by_kind_and_groups_print_media() {
        let library = crate::films::load().unwrap();
        let negatives = StockChoice::list_negatives(&library);
        let names: Vec<_> = negatives.iter().map(|c| c.name.to_string()).collect();
        assert_eq!(
            names,
            [
                "Fujicolor Pro 160S",
                "Fujicolor Pro 400H",
                "Fujicolor Superia X-TRA 400",
                "Kodak Ektar 100",
                "Kodak Gold 200",
                "Kodak Portra 160",
                "Kodak Portra 400",
                "Kodak Portra 800",
                "Kodak UltraMax 400",
                "Kodak VISION3 200T",
                "Kodak VISION3 250D",
                "Kodak VISION3 500T",
            ]
        );
        assert_eq!(
            StockChoice::position(&negatives, "kodak-vision3-500t").map(|ix| ix.row),
            Some(11)
        );
        assert_eq!(
            StockChoice::position(&negatives, "kodak-endura-premier"),
            None
        );

        let media = StockChoice::list_print_media(&library);
        // 组 0：彩色相纸 2 款；组 1：电影正片 1 款。
        assert_eq!(media.items_count(0), 2);
        assert_eq!(media.items_count(1), 1);
        assert_eq!(
            media
                .item(IndexPath::default().section(0).row(0))
                .map(|c| c.id.as_str()),
            Some("kodak-endura-premier")
        );
        assert_eq!(
            media
                .item(IndexPath::default().section(0).row(1))
                .map(|c| c.id.as_str()),
            Some("kodak-portra-endura")
        );
        assert_eq!(
            media
                .item(IndexPath::default().section(1).row(0))
                .map(|c| c.id.as_str()),
            Some("kodak-vision-2383")
        );
        assert_eq!(
            StockChoice::print_media_position(&media, "kodak-portra-endura"),
            Some(IndexPath::default().section(0).row(1))
        );
        assert_eq!(
            StockChoice::print_media_position(&media, "kodak-vision-2383"),
            Some(IndexPath::default().section(1).row(0))
        );
    }
}
