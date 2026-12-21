//! 外壳交来的全部胶片包，按内部编号查（film-data.md 第 5、6 节）。

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use super::bw::DEFAULT_BW_PAPER;
use super::direct_scan::{DirectScanProfile, is_direct_scan_id};
use super::model::{FilmModel, ModelError, NegativeModel};
use super::model_cache::ModelCache;
use super::stock::{FilmStock, StockKind};
use super::surface::PrintSurface;
use crate::edit::EditState;

/// 默认的胶片：Portra 400（D-19、D-34，film-data.md 第 5 节）。
pub const DEFAULT_NEGATIVE: &str = "kodak-portra-400";
/// 默认的相纸：Supra Endura（2026-11-26 Phase 1 修订 D-34，与默认负片 Portra 400 的推荐相纸一致）。
pub const DEFAULT_PAPER: &str = "kodak-supra-endura";

#[derive(Clone, Debug)]
struct LibraryCatalog {
    stocks: BTreeMap<String, Arc<FilmStock>>,
    default_negative: Arc<FilmStock>,
    default_paper: Arc<FilmStock>,
    /// 默认的黑白相纸；库里没有黑白负片时可以没有（film-data.md 第 4 节）。
    default_bw_paper: Option<Arc<FilmStock>>,
}

impl LibraryCatalog {
    fn get(&self, id: &str) -> Option<&Arc<FilmStock>> {
        self.stocks
            .get(id)
            .or_else(|| self.stocks.get(super::canonical_stock_id(id)))
    }

    fn from_map(map: BTreeMap<String, Arc<FilmStock>>) -> Result<Self, LibraryError> {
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
        let default_bw_paper = map
            .get(DEFAULT_BW_PAPER)
            .filter(|s| s.kind.is_bw_paper())
            .or_else(|| map.values().find(|s| s.kind.is_bw_paper()))
            .cloned();
        if default_bw_paper.is_none() && map.values().any(|s| s.kind.is_bw_negative()) {
            return Err(LibraryError::Missing(StockKind::BwPaper));
        }
        Ok(Self {
            stocks: map,
            default_negative,
            default_paper,
            default_bw_paper,
        })
    }
}

/// 胶片包的集合。至少要有一款负片和一款相纸。建好的表也留在这里（[`FilmLibrary::model`]），
/// 共用同一个库的各路渲染（预览、缩略图、导出）不重复建；支持就地增补胶片包而无需重建 GPU 管线。
#[derive(Clone, Debug)]
pub struct FilmLibrary {
    catalog: Arc<RwLock<LibraryCatalog>>,
    pub(super) models: Arc<ModelCache>,
}

/// 编辑状态里的编号查出来的一对。
#[derive(Clone, Debug)]
pub struct Resolved {
    pub negative: Arc<FilmStock>,
    /// 印放介质：彩色负片配彩色相纸或电影正片，黑白负片配黑白相纸；反转片或底片直扫不用实体相纸，
    /// 这里是默认的彩色相纸。
    pub paper: Arc<FilmStock>,
    /// 若彩色负片选用了内置底片直扫档案（`direct-scan-standard` / `direct-scan-soft`），记录该档案（第 23 节）。
    pub direct_scan: Option<DirectScanProfile>,
    /// 生效的反射相纸表面质感（仅彩色/黑白反射相纸生效；电影正片/底片直扫/反转片归一为 `Clean`，第 25.2 节）。
    pub surface: PrintSurface,
    /// 找不到（或种类不对）的编号：这时用默认的那款代替，界面提示缺哪款数据（film-data.md 第 5 节）。
    pub missing: Vec<String>,
}

impl FilmLibrary {
    /// 编号重复、缺负片或缺相纸时报错；有黑白负片却没有黑白相纸也报错。默认的一对（和默认的黑白相纸）
    /// 不在里面时，用编号最小的负片、相纸代替。
    pub fn new(stocks: impl IntoIterator<Item = FilmStock>) -> Result<Self, LibraryError> {
        let mut map = BTreeMap::new();
        for stock in stocks {
            let id = stock.id.clone();
            if map.insert(id.clone(), Arc::new(stock)).is_some() {
                return Err(LibraryError::Duplicate(id));
            }
        }
        let catalog = LibraryCatalog::from_map(map)?;
        let models = Arc::new(ModelCache::new(catalog.stocks.len()));
        Ok(Self {
            catalog: Arc::new(RwLock::new(catalog)),
            models,
        })
    }

    /// 就地动态增补新的第 4 版胶片包（Web 端按需懒加载胶片包用，D-42）：
    /// - 共享同一 `Arc<FilmLibrary>` 的所有 `Scheduler`（主预览、缩略图、导出）立即可见，**无需重建 GPU 管线**；
    /// - 保留既有 `ModelCache` 全部已建查找表不重算；已存在同 `id` 的胶片包自动忽略（幂等）；
    /// - 返回增补后的胶片包总数。
    pub fn add_stocks(
        &self,
        added: impl IntoIterator<Item = FilmStock>,
    ) -> Result<usize, LibraryError> {
        let mut guard = self.catalog.write().expect("胶片库目录锁中毒");
        let mut map = guard.stocks.clone();
        for stock in added {
            map.entry(stock.id.clone())
                .or_insert_with(|| Arc::new(stock));
        }
        let next = LibraryCatalog::from_map(map)?;
        let count = next.stocks.len();
        *guard = next;
        drop(guard);
        self.models.ensure_pair_capacity(count);
        Ok(count)
    }

    /// 在已有胶片库基础上动态增补新的第 4 版胶片包（兼容旧入口，内部等价于 [`Self::add_stocks`]）。
    pub fn with_added_stocks(
        &self,
        added: impl IntoIterator<Item = FilmStock>,
    ) -> Result<Self, LibraryError> {
        self.add_stocks(added)?;
        Ok(self.clone())
    }

    /// 这一组胶片/印放的模型，`resolved` 由 [`FilmLibrary::resolve`] 给出。建过的直接给（规格第 7.1 节）。
    /// - 反转片：返回透射直扫模型（D-39）；
    /// - 彩色负片配内置底片直扫：返回 `DirectNegScan` 模型（第 23 节）；
    /// - 其余：负片配 `resolved.paper`（光学印放或黑白印放）。
    pub fn model(&self, resolved: &Resolved) -> Result<Arc<FilmModel>, ModelError> {
        if resolved.negative.kind == StockKind::Reversal {
            self.models.reversal(&resolved.negative)
        } else if let Some(profile) = resolved.direct_scan {
            self.models.direct_neg_scan(&resolved.negative, profile)
        } else {
            self.models
                .pair(&resolved.negative, &resolved.paper, resolved.surface)
        }
    }

    /// 这款相机胶片（负片或反转片）的表，`stock` 由 [`FilmLibrary::resolve`] 给出。
    pub(super) fn negative_model(
        &self,
        stock: &FilmStock,
    ) -> Result<Arc<NegativeModel>, ModelError> {
        self.models.negative(stock)
    }

    /// 主动裁剪已建好的胶片/印放查找表缓存，仅保留 `keep_negative`、`keep_paper` 及其配对
    /// （传 `None` 表示全部释放，供移动端收到内存警告时回收 CPU 内存）。下次用到时自动重建。
    pub fn trim_caches(&self, keep_negative: Option<&str>, keep_paper: Option<&str>) {
        let (keep_negative, keep_paper) = {
            let catalog = self.catalog.read().expect("胶片库目录锁中毒");
            let resolve_key = |id| {
                if catalog.stocks.contains_key(id) {
                    id
                } else {
                    super::canonical_stock_id(id)
                }
            };
            (keep_negative.map(resolve_key), keep_paper.map(resolve_key))
        };
        self.models.trim(keep_negative, keep_paper);
    }

    /// 留着几对的模型。
    #[cfg(test)]
    pub(super) fn cached_pairs(&self) -> usize {
        self.models.pair_count()
    }

    #[cfg(test)]
    pub(super) fn cached_negatives(&self) -> usize {
        self.models.negative_count()
    }

    #[cfg(test)]
    pub(super) fn cached_papers(&self) -> usize {
        self.models.paper_count()
    }

    #[cfg(test)]
    pub(super) fn cached_bw_papers(&self) -> usize {
        self.models.bw_paper_count()
    }

    #[cfg(test)]
    pub(super) fn cached_reversals(&self) -> usize {
        self.models.reversal_count()
    }

    pub fn get(&self, id: &str) -> Option<Arc<FilmStock>> {
        self.catalog
            .read()
            .expect("胶片库目录锁中毒")
            .get(id)
            .cloned()
    }

    /// 彩色负片按品类推荐的默认印放介质编号（修订 D-34，film-data.md 第 3.3 节）：
    /// 若胶片包声明了 `recommended_paper` 且该介质在库中可用（或为内置底片直扫），返回之；
    /// 否则退回库默认相纸（`kodak-supra-endura`）。
    pub fn recommended_paper(&self, stock_id: &str) -> String {
        let catalog = self.catalog.read().expect("胶片库目录锁中毒");
        if let Some(stock) = catalog.get(stock_id)
            && stock.kind == StockKind::Negative
            && let Some(rec) = stock.recommended_paper.as_deref()
            && (is_direct_scan_id(rec)
                || catalog
                    .get(rec)
                    .is_some_and(|paper| paper.kind.is_print_media()))
        {
            return rec.to_string();
        }
        catalog.default_paper.id.clone()
    }

    /// 全部胶片包，按编号排。
    pub fn stocks(&self) -> std::vec::IntoIter<Arc<FilmStock>> {
        let list: Vec<Arc<FilmStock>> = self
            .catalog
            .read()
            .expect("胶片库目录锁中毒")
            .stocks
            .values()
            .cloned()
            .collect();
        list.into_iter()
    }

    /// 当前已加载的胶片包数量。
    pub fn stock_count(&self) -> usize {
        self.catalog.read().expect("胶片库目录锁中毒").stocks.len()
    }

    /// 按编辑状态查这一组：胶片是黑白负片时印放介质取 `[print] bw_paper`，否则取 `[print] paper`
    /// （film-data.md 第 4、5.3 节）。规则同 [`FilmLibrary::resolve`]。
    pub fn resolve_state(&self, state: &EditState) -> Resolved {
        let film = &state.film.stock;
        let bw = self
            .catalog
            .read()
            .expect("胶片库目录锁中毒")
            .get(film)
            .is_some_and(|s| s.kind.is_bw_negative());
        let paper = if bw {
            &state.print.bw_paper
        } else {
            &state.print.paper
        };
        self.resolve_with_surface(film, paper, state.print.surface)
    }

    /// 编辑状态里胶片的那款印放介质的编号：黑白负片是 `bw_paper`，别的是 `paper`（找不到的胶片按默认的
    /// 彩色负片算）。
    pub fn print_paper_id<'a>(&self, state: &'a EditState) -> &'a str {
        let is_bw = self
            .catalog
            .read()
            .expect("胶片库目录锁中毒")
            .get(&state.film.stock)
            .is_some_and(|s| s.kind.is_bw_negative());
        if is_bw {
            &state.print.bw_paper
        } else {
            &state.print.paper
        }
    }

    /// 按编辑状态里的胶片（负片、反转片或黑白负片）、印放介质编号查；找不到或种类不对的用默认的代替，
    /// 并记进 `missing`。印放介质要和胶片配：彩色负片配彩色相纸或电影正片，黑白负片配黑白相纸
    /// （`paper` 是黑白相纸的编号）。选中反转片时不需要印放介质：即便 `paper` 缺失也不会记入 `missing`
    /// （film-data.md 第 4、5 节）。
    pub fn resolve(&self, negative: &str, paper: &str) -> Resolved {
        self.resolve_with_surface(negative, paper, PrintSurface::Clean)
    }

    /// 同 [`FilmLibrary::resolve`]，并携带反射相纸表面质感 `surface`（第 25.2 节）：
    /// 仅当解析出的介质为彩色或黑白反射相纸时保留 `surface`，其余介质自动归一为 `Clean`。
    pub fn resolve_with_surface(
        &self,
        negative: &str,
        paper: &str,
        surface: PrintSurface,
    ) -> Resolved {
        let catalog = self.catalog.read().expect("胶片库目录锁中毒");
        let mut missing = Vec::new();
        let negative = match catalog.get(negative).filter(|s| s.kind.is_camera_film()) {
            Some(stock) => stock.clone(),
            None => {
                missing.push(negative.to_string());
                catalog.default_negative.clone()
            }
        };
        let mut direct_scan = None;
        let paper = if negative.kind.is_bw_negative() {
            let default = catalog
                .default_bw_paper
                .clone()
                .expect("有黑白负片的库校验过有黑白相纸");
            match catalog.get(paper).filter(|s| s.kind.is_bw_paper()) {
                Some(stock) => stock.clone(),
                None => {
                    missing.push(paper.to_string());
                    default
                }
            }
        } else if negative.kind == StockKind::Negative
            && let Some(profile) = DirectScanProfile::from_id(paper)
        {
            direct_scan = Some(profile);
            catalog.default_paper.clone()
        } else {
            match catalog.get(paper).filter(|s| s.kind.is_print_media()) {
                Some(stock) => stock.clone(),
                None => {
                    if !negative.kind.is_reversal() {
                        missing.push(paper.to_string());
                    }
                    catalog.default_paper.clone()
                }
            }
        };
        let effective_surface = if direct_scan.is_none()
            && !negative.kind.is_reversal()
            && matches!(paper.kind, StockKind::Paper | StockKind::BwPaper)
        {
            surface
        } else {
            PrintSurface::Clean
        };
        Resolved {
            negative,
            paper,
            direct_scan,
            surface: effective_surface,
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

impl LibraryError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Duplicate(_) => "film_library.duplicate_id",
            Self::Missing(StockKind::Negative) => "film_library.missing_negative",
            Self::Missing(StockKind::Reversal) => "film_library.missing_reversal",
            Self::Missing(StockKind::Paper | StockKind::PrintFilm) => {
                "film_library.missing_print_media"
            }
            Self::Missing(StockKind::BwNegative) => "film_library.missing_bw_negative",
            Self::Missing(StockKind::BwPaper) => "film_library.missing_bw_paper",
        }
    }
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Duplicate(id) => write!(f, "有两个胶片包的编号都是 {id}"),
            Self::Missing(StockKind::Negative) => write!(f, "没有负片的胶片包"),
            Self::Missing(StockKind::Reversal) => write!(f, "没有反转片的胶片包"),
            Self::Missing(StockKind::Paper | StockKind::PrintFilm) => {
                write!(f, "没有相纸或电影正片的胶片包")
            }
            Self::Missing(StockKind::BwNegative) => write!(f, "没有黑白负片的胶片包"),
            Self::Missing(StockKind::BwPaper) => write!(f, "有黑白负片，却没有黑白相纸的胶片包"),
        }
    }
}

impl std::error::Error for LibraryError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::film::FilmStock;
    use std::path::Path;

    fn load_stock(name: &str) -> FilmStock {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/films")
            .join(format!("{name}.toml"));
        let text = std::fs::read_to_string(&path).expect("读取胶片包");
        FilmStock::from_toml(&text).expect("解析胶片包")
    }

    #[test]
    fn trim_caches_evicts_unused_models() {
        let lib = FilmLibrary::new([
            load_stock("kodak-portra-400"),
            load_stock("kodak-gold-200"),
            load_stock("kodak-portra-endura"),
            load_stock("kodak-endura-premier"),
        ])
        .expect("构建胶片库");

        let r1 = lib.resolve("kodak-portra-400", "kodak-portra-endura");
        let r2 = lib.resolve("kodak-gold-200", "kodak-endura-premier");
        lib.model(&r1).expect("建表 1");
        lib.model(&r2).expect("建表 2");
        assert_eq!(lib.cached_negatives(), 2);
        assert_eq!(lib.cached_papers(), 2);
        assert_eq!(lib.cached_pairs(), 2);

        // 仅保留当前活跃的一对。
        lib.trim_caches(Some("kodak-portra-400"), Some("kodak-portra-endura"));
        assert_eq!(lib.cached_negatives(), 1);
        assert_eq!(lib.cached_papers(), 1);
        assert_eq!(lib.cached_pairs(), 1);

        // 全部清空后仍可无缝重建。
        lib.trim_caches(None, None);
        assert_eq!(lib.cached_negatives(), 0);
        assert_eq!(lib.cached_papers(), 0);
        assert_eq!(lib.cached_pairs(), 0);
        lib.model(&r2).expect("重建表 2");
        assert_eq!(lib.cached_pairs(), 1);
    }

    #[test]
    fn get_and_trim_caches_resolve_retired_stock_ids() {
        let lib = FilmLibrary::new([
            load_stock("kodak-portra-400"),
            load_stock("kodak-vision3-500t"),
            load_stock("kodak-ektachrome-e100"),
            load_stock("kodak-tri-x-400"),
            load_stock("kodak-supra-endura"),
            load_stock("kodak-vision-2383"),
            load_stock("ilford-multigrade-v-rc"),
        ])
        .expect("构建胶片库");

        assert_eq!(
            lib.get("kodak-portra-800")
                .as_deref()
                .map(|s| s.id.as_str()),
            Some("kodak-portra-400")
        );
        assert_eq!(
            lib.get("kodak-ektachrome-e100vs")
                .as_deref()
                .map(|s| (s.id.as_str(), s.kind)),
            Some(("kodak-ektachrome-e100", StockKind::Reversal))
        );
        assert_eq!(
            lib.get("kodak-double-x-5222")
                .as_deref()
                .map(|s| (s.id.as_str(), s.kind)),
            Some(("kodak-tri-x-400", StockKind::BwNegative))
        );
        assert_eq!(
            lib.get("kodak-vision-premier-2393")
                .as_deref()
                .map(|s| (s.id.as_str(), s.kind)),
            Some(("kodak-vision-2383", StockKind::PrintFilm))
        );
        assert!(lib.get("unknown-stock-999").is_none());

        // 传入历史编号调用 trim_caches 时，应保留对应保留款的已建模型缓存。
        let r1 = lib.resolve("kodak-vision3-500t", "kodak-vision-2383");
        let r2 = lib.resolve("kodak-portra-400", "kodak-supra-endura");
        lib.model(&r1).expect("建表 1");
        lib.model(&r2).expect("建表 2");
        assert_eq!(lib.cached_pairs(), 2);

        lib.trim_caches(
            Some("kodak-vision3-250d"),
            Some("kodak-vision-premier-2393"),
        );
        assert_eq!(lib.cached_negatives(), 1);
        assert_eq!(lib.cached_papers(), 1);
        assert_eq!(lib.cached_pairs(), 1);
    }
}
