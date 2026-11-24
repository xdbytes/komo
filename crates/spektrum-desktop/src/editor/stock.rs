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
    /// 胶片库里 `kind` 这一类的全部胶片包；传入印放介质（`Paper` / `PrintFilm`）时列出全部
    /// 印放介质（先反射相纸、后透射电影正片，允许自由搭配，D-36）。
    pub fn list(library: &FilmLibrary, kind: StockKind) -> StockChoices {
        let mut items: Vec<(u8, Self)> = library
            .stocks()
            .filter(|stock| {
                if kind.is_print_media() {
                    stock.kind.is_print_media()
                } else {
                    stock.kind == kind
                }
            })
            .map(|stock| {
                let group = match stock.kind {
                    StockKind::Negative | StockKind::Paper => 0,
                    StockKind::PrintFilm => 1,
                };
                (
                    group,
                    Self {
                        id: stock.id.clone().into(),
                        name: stock.name.clone().into(),
                    },
                )
            })
            .collect();
        items.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.name.cmp(&b.1.name))
                .then_with(|| a.1.id.cmp(&b.1.id))
        });
        items.into_iter().map(|(_, choice)| choice).collect()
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

    /// 仓库的胶片包：负片 12 款、印放介质 3 款（先相纸后电影正片），按商品名排，值是编号。
    #[test]
    fn lists_repository_stocks_by_kind() {
        let library = crate::films::load().unwrap();
        let negatives = StockChoice::list(&library, StockKind::Negative);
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
        let papers = StockChoice::list(&library, StockKind::Paper);
        let paper_ids: Vec<_> = papers.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            paper_ids,
            [
                "kodak-endura-premier",
                "kodak-portra-endura",
                "kodak-vision-2383",
            ]
        );
    }
}
