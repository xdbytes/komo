//! 外壳交来的全部胶片包，按内部编号查（film-data.md 第 5、6 节）。

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use super::model::{FilmModel, ModelError, NegativeModel};
use super::model_cache::ModelCache;
use super::stock::{FilmStock, StockKind};

/// 默认的胶片：Portra 400（D-19、D-34，film-data.md 第 5 节）。
pub const DEFAULT_NEGATIVE: &str = "kodak-portra-400";
/// 默认的相纸：Portra Endura（2026-11-24 M4 开工前观感实验定，D-34）。
pub const DEFAULT_PAPER: &str = "kodak-portra-endura";

/// 胶片包的集合。至少要有一款负片和一款相纸。建好的表也留在这里（[`FilmLibrary::model`]），
/// 共用同一个库的各路渲染（预览、缩略图、导出）不重复建。
#[derive(Clone, Debug)]
pub struct FilmLibrary {
    stocks: BTreeMap<String, Arc<FilmStock>>,
    default_negative: Arc<FilmStock>,
    default_paper: Arc<FilmStock>,
    models: Arc<ModelCache>,
}

/// 编辑状态里的编号查出来的一对。
#[derive(Clone, Debug)]
pub struct Resolved {
    pub negative: Arc<FilmStock>,
    pub paper: Arc<FilmStock>,
    /// 找不到（或种类不对）的编号：这时用默认的那款代替，界面提示缺哪款数据（film-data.md 第 5 节）。
    pub missing: Vec<String>,
}

impl FilmLibrary {
    /// 编号重复、缺负片或缺相纸时报错。默认的一对不在里面时，用编号最小的负片、相纸代替。
    pub fn new(stocks: impl IntoIterator<Item = FilmStock>) -> Result<Self, LibraryError> {
        let mut map = BTreeMap::new();
        for stock in stocks {
            let id = stock.id.clone();
            if map.insert(id.clone(), Arc::new(stock)).is_some() {
                return Err(LibraryError::Duplicate(id));
            }
        }
        let default_negative = map
            .get(DEFAULT_NEGATIVE)
            .filter(|s| s.kind == StockKind::Negative)
            .or_else(|| map.values().find(|s| s.kind == StockKind::Negative))
            .cloned()
            .ok_or(LibraryError::Missing(StockKind::Negative))?;
        let default_paper = map
            .get(DEFAULT_PAPER)
            .filter(|s| s.kind.is_print_media())
            .or_else(|| map.values().find(|s| s.kind.is_print_media()))
            .cloned()
            .ok_or(LibraryError::Missing(StockKind::Paper))?;
        let models = Arc::new(ModelCache::new(map.len()));
        Ok(Self {
            stocks: map,
            default_negative,
            default_paper,
            models,
        })
    }

    /// 这一对的模型，`resolved` 由 [`FilmLibrary::resolve`] 给出。建过的直接给（规格第 7.1 节）。
    pub fn model(&self, resolved: &Resolved) -> Result<Arc<FilmModel>, ModelError> {
        self.models.pair(&resolved.negative, &resolved.paper)
    }

    /// 这款负片的表，`stock` 由 [`FilmLibrary::resolve`] 给出。
    pub(super) fn negative_model(
        &self,
        stock: &FilmStock,
    ) -> Result<Arc<NegativeModel>, ModelError> {
        self.models.negative(stock)
    }

    /// 留着几对的模型。
    #[cfg(test)]
    pub(super) fn cached_pairs(&self) -> usize {
        self.models.pair_count()
    }

    pub fn get(&self, id: &str) -> Option<&Arc<FilmStock>> {
        self.stocks.get(id)
    }

    /// 全部胶片包，按编号排。
    pub fn stocks(&self) -> impl Iterator<Item = &Arc<FilmStock>> {
        self.stocks.values()
    }

    /// 按编辑状态里的负片、相纸编号查；找不到或种类不对的用默认的代替，并记进 `missing`。
    pub fn resolve(&self, negative: &str, paper: &str) -> Resolved {
        let mut missing = Vec::new();
        let negative = match self
            .stocks
            .get(negative)
            .filter(|s| s.kind == StockKind::Negative)
        {
            Some(stock) => stock.clone(),
            None => {
                missing.push(negative.to_string());
                self.default_negative.clone()
            }
        };
        let paper = match self.stocks.get(paper).filter(|s| s.kind.is_print_media()) {
            Some(stock) => stock.clone(),
            None => {
                missing.push(paper.to_string());
                self.default_paper.clone()
            }
        };
        Resolved {
            negative,
            paper,
            missing,
        }
    }
}

/// 胶片包凑不成一个库。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryError {
    /// 两个胶片包的编号相同。
    Duplicate(String),
    /// 一款负片（或相纸）也没有。
    Missing(StockKind),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "有两个胶片包的编号都是 {id}"),
            Self::Missing(StockKind::Negative) => write!(f, "没有负片的胶片包"),
            Self::Missing(StockKind::Paper | StockKind::PrintFilm) => {
                write!(f, "没有相纸或电影正片的胶片包")
            }
        }
    }
}

impl std::error::Error for LibraryError {}
