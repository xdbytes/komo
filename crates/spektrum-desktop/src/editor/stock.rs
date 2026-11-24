//! 胶片、相纸的下拉选择：列出胶片库里的某一类（负片或相纸），按商品名显示，值是内部编号
//! （SIM-06：显示名和编号分开，编辑状态只存编号）。

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectItem;
use gpui_kit::*;
use spektrum_core::film::{FilmLibrary, StockKind};

/// 下拉选择的一项。
#[derive(Clone, Debug, PartialEq)]
pub struct StockChoice {
    /// 内部编号，例如 `kodak-portra-400`。
    id: SharedString,
    /// 商品名，例如 Kodak Portra 400。
    name: SharedString,
}

/// 下拉选择的全部项，按商品名排。
pub type StockChoices = Vec<StockChoice>;

impl StockChoice {
    /// 胶片库里 `kind` 这一类的全部胶片包。
    pub fn list(library: &FilmLibrary, kind: StockKind) -> StockChoices {
        let mut choices: StockChoices = library
            .stocks()
            .filter(|stock| stock.kind == kind)
            .map(|stock| Self {
                id: stock.id.clone().into(),
                name: stock.name.clone().into(),
            })
            .collect();
        choices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        choices
    }

    /// `id` 在 `choices` 里的位置；没有时是 `None`。
    pub fn position(choices: &[Self], id: &str) -> Option<IndexPath> {
        choices
            .iter()
            .position(|choice| choice.id == id)
            .map(|row| IndexPath::default().row(row))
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
    use spektrum_core::film::StockKind;

    use super::StockChoice;

    /// 仓库的胶片包：负片六款、相纸两款，按商品名排，值是编号。
    #[test]
    fn lists_repository_stocks_by_kind() {
        let library = crate::films::load().unwrap();
        let negatives = StockChoice::list(&library, StockKind::Negative);
        let names: Vec<_> = negatives.iter().map(|c| c.name.to_string()).collect();
        assert_eq!(
            names,
            [
                "Kodak Ektar 100",
                "Kodak Portra 160",
                "Kodak Portra 400",
                "Kodak Portra 800",
                "Kodak VISION3 200T",
                "Kodak VISION3 250D",
            ]
        );
        assert_eq!(
            StockChoice::position(&negatives, "kodak-vision3-250d").map(|ix| ix.row),
            Some(5)
        );
        assert_eq!(
            StockChoice::position(&negatives, "kodak-endura-premier"),
            None
        );
        let papers = StockChoice::list(&library, StockKind::Paper);
        let paper_ids: Vec<_> = papers.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(paper_ids, ["kodak-endura-premier", "kodak-portra-endura"]);
    }
}
