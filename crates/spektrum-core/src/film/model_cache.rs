//! 建好的表留着（`docs/specs/film-model.md` 第 7.1 节）：胶片库里的胶片包不变，同一款负片、同一款
//! 印放介质、同一对的表只建一次，预览、缩略图、导出各路渲染共用。
//!
//! - 负片的表（曝光表、染料量曲线、颗粒度表）和相纸的表（染料量曲线、扫描表）全部留着，
//!   份数不超过胶片包的数量；
//! - 一对的印放表和自动平衡最多留 [`ModelCache::pair_capacity`] 份，最久没用的先丢；
//! - 几个线程同时要同一份时只有一个去建，其余的等它；建表不占着锁，不挡别的表。
//!   建表出错也记下来，不重复试。

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::direct_scan::DirectScanProfile;
use super::model::{BwPaperModel, FilmModel, Lut3, ModelError, NegativeModel, PaperModel};
use super::stock::{FilmStock, StockKind};
use super::surface::PrintSurface;

/// 一份表：还没建、正在建或者建好了。
type Slot<T> = Arc<OnceLock<Result<Arc<T>, ModelError>>>;

/// 彩色相纸缓存键：相纸内部编号 + 纸面质感（第 25.2 节）。
type PaperKey = (String, PrintSurface);

/// 配对缓存键：负片编号、相纸/直扫档案编号、纸面质感（第 25.2 节）。
type PairKey = (String, String, PrintSurface);

pub(super) struct ModelCache {
    negatives: Mutex<HashMap<String, Slot<NegativeModel>>>,
    papers: Mutex<HashMap<PaperKey, Slot<PaperModel>>>,
    /// 黑白相纸的号数表（第 22.7 节；跨纸面共享同一份号数表）。
    bw_papers: Mutex<HashMap<String, Slot<BwPaperModel>>>,
    /// 彩色正片（反转片）的单卷直扫模型（按胶片编号缓存，与相纸无关，D-39）。
    reversals: Mutex<HashMap<String, Slot<FilmModel>>>,
    /// 彩色负片底片直扫的 33³ 去串色表（按负片编号缓存，标准/柔顺共用，规格第 23.2 节）。
    direct_unmix: Mutex<HashMap<String, Slot<Lut3>>>,
    /// 最近用过的在后面。
    pairs: Mutex<Vec<(PairKey, Slot<FilmModel>)>>,
    pair_capacity: AtomicUsize,
}

impl ModelCache {
    /// 胶片库有 `stocks` 款胶片包。缩略图选区一批要的配对是“每款负片配当前相纸、当前负片配每款
    /// 相纸”，不超过 `stocks` 对；留两批，换一次胶片或相纸再换回来还在。
    pub fn new(stocks: usize) -> Self {
        Self {
            negatives: Mutex::default(),
            papers: Mutex::default(),
            bw_papers: Mutex::default(),
            reversals: Mutex::default(),
            direct_unmix: Mutex::default(),
            pairs: Mutex::default(),
            pair_capacity: AtomicUsize::new((2 * stocks).max(1)),
        }
    }

    /// 动态增补胶片包时同步抬高配对缓存容量（保留已有建表缓存，不丢弃已算 LUT）。
    pub fn ensure_pair_capacity(&self, stocks: usize) {
        self.pair_capacity
            .fetch_max((2 * stocks).max(1), Ordering::Relaxed);
    }

    /// 相机胶片（负片或反转片）的前段表。`stock` 必须是胶片库里的（按编号认）。
    pub fn negative(&self, stock: &FilmStock) -> Result<Arc<NegativeModel>, ModelError> {
        let slot = single_slot(&self.negatives, &stock.id);
        slot.get_or_init(|| NegativeModel::build(stock).map(Arc::new))
            .clone()
    }

    /// 彩色正片（反转片）的完整模型（含前段表与直接透射扫描表）。`stock` 必须是胶片库里的反转片。
    pub fn reversal(&self, stock: &FilmStock) -> Result<Arc<FilmModel>, ModelError> {
        let slot = single_slot(&self.reversals, &stock.id);
        slot.get_or_init(|| {
            let negative_model = self.negative(stock)?;
            FilmModel::assemble_reversal(stock, &negative_model).map(Arc::new)
        })
        .clone()
    }

    /// 彩色负片底片直扫模型（规格第 23 节）：33³ 去串色表按负片编号缓存，标准/柔顺共用；
    /// 完整模型按 `(负片编号, 直扫档案编号)` 纳入 `pairs` LRU 缓存。
    pub fn direct_neg_scan(
        &self,
        negative: &FilmStock,
        profile: DirectScanProfile,
    ) -> Result<Arc<FilmModel>, ModelError> {
        let slot = self.pair_slot_by_id(&negative.id, profile.id(), PrintSurface::Clean);
        slot.get_or_init(|| {
            let negative_model = self.negative(negative)?;
            let unmix_slot = single_slot(&self.direct_unmix, &negative.id);
            let unmix = unmix_slot
                .get_or_init(|| {
                    FilmModel::build_unmix_table(negative, &negative_model).map(Arc::new)
                })
                .clone()?;
            Ok(Arc::new(FilmModel::assemble_direct_neg_scan(
                &negative_model,
                unmix,
                profile,
            )))
        })
        .clone()
    }

    /// 彩色相纸/电影正片的后段表（按 `(paper.id, surface)` 缓存；非 `Clean` 纸面复用 `Clean` 的
    /// 4096 点染料量曲线，仅重建 65³ 扫描表，规格第 25.2 节）。
    fn paper(
        &self,
        paper: &FilmStock,
        surface: PrintSurface,
    ) -> Result<Arc<PaperModel>, ModelError> {
        let effective_surface = if paper.kind == StockKind::Paper {
            surface
        } else {
            PrintSurface::Clean
        };
        if effective_surface == PrintSurface::Clean {
            let slot = paper_slot(&self.papers, &paper.id, PrintSurface::Clean);
            return slot
                .get_or_init(|| PaperModel::build(paper).map(Arc::new))
                .clone();
        }
        let slot = paper_slot(&self.papers, &paper.id, effective_surface);
        slot.get_or_init(|| {
            let clean = self.paper(paper, PrintSurface::Clean)?;
            PaperModel::build_with_surface(paper, effective_surface, Some(clean.curve.clone()))
                .map(Arc::new)
        })
        .clone()
    }

    /// 一对负片与印放介质的模型（彩色负片配彩色相纸或电影正片，黑白负片配黑白相纸），带纸面质感。
    /// 两个胶片包都必须是胶片库里的（按编号认）。
    pub fn pair(
        &self,
        negative: &FilmStock,
        paper: &FilmStock,
        surface: PrintSurface,
    ) -> Result<Arc<FilmModel>, ModelError> {
        let effective_surface = if matches!(paper.kind, StockKind::Paper | StockKind::BwPaper) {
            surface
        } else {
            PrintSurface::Clean
        };
        let slot = self.pair_slot_by_id(&negative.id, &paper.id, effective_surface);
        slot.get_or_init(|| {
            let negative_model = self.negative(negative)?;
            if negative.kind.is_bw_negative() {
                let bw_slot = single_slot(&self.bw_papers, &paper.id);
                let paper_model = bw_slot
                    .get_or_init(|| BwPaperModel::build(paper).map(Arc::new))
                    .clone()?;
                return Ok(Arc::new(FilmModel::assemble_bw_with_surface(
                    &negative_model,
                    &paper_model,
                    effective_surface,
                )));
            }
            if paper.kind == StockKind::Paper && effective_surface != PrintSurface::Clean {
                let clean_model = self.pair(negative, paper, PrintSurface::Clean)?;
                let surface_paper = self.paper(paper, effective_surface)?;
                return Ok(Arc::new(FilmModel::with_paper_surface(
                    &clean_model,
                    &surface_paper,
                )));
            }
            let paper_model = self.paper(paper, effective_surface)?;
            FilmModel::assemble(negative, paper, &negative_model, &paper_model).map(Arc::new)
        })
        .clone()
    }

    fn pair_slot_by_id(
        &self,
        negative_id: &str,
        paper_id: &str,
        surface: PrintSurface,
    ) -> Slot<FilmModel> {
        let mut pairs = self.pairs.lock().expect("配对缓存的锁中毒");
        let position = pairs
            .iter()
            .position(|((n, p, s), _)| n == negative_id && p == paper_id && *s == surface);
        let entry = match position {
            Some(position) => pairs.remove(position),
            None => {
                if pairs.len() >= self.pair_capacity.load(Ordering::Relaxed) {
                    pairs.remove(0);
                }
                let key = (negative_id.to_string(), paper_id.to_string(), surface);
                (key, Slot::default())
            }
        };
        let slot = entry.1.clone();
        pairs.push(entry);
        slot
    }

    /// 释放非活跃的查找表缓存（保留指定的负片/反转片、印放介质及二者配对，供移动端内存告警调用）。
    pub fn trim(&self, keep_negative: Option<&str>, keep_paper: Option<&str>) {
        self.negatives
            .lock()
            .expect("负片缓存的锁中毒")
            .retain(|id, _| keep_negative == Some(id.as_str()));
        self.papers
            .lock()
            .expect("相纸缓存的锁中毒")
            .retain(|(id, _), _| keep_paper == Some(id.as_str()));
        self.bw_papers
            .lock()
            .expect("黑白相纸缓存的锁中毒")
            .retain(|id, _| keep_paper == Some(id.as_str()));
        self.reversals
            .lock()
            .expect("反转片缓存的锁中毒")
            .retain(|id, _| keep_negative == Some(id.as_str()));
        self.direct_unmix
            .lock()
            .expect("直扫去串色表缓存的锁中毒")
            .retain(|id, _| keep_negative == Some(id.as_str()));
        self.pairs
            .lock()
            .expect("配对缓存的锁中毒")
            .retain(|((n, p, _), _)| {
                keep_negative == Some(n.as_str()) && keep_paper == Some(p.as_str())
            });
    }

    /// 留着几对。
    #[cfg(test)]
    pub fn pair_count(&self) -> usize {
        self.pairs.lock().unwrap().len()
    }

    pub fn has_negative(&self, id: &str) -> bool {
        self.negatives
            .lock()
            .expect("负片缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .is_some_and(Result::is_ok)
    }

    pub fn has_paper(&self, id: &str, surface: PrintSurface) -> bool {
        self.papers
            .lock()
            .expect("相纸缓存的锁中毒")
            .get(&(id.to_string(), surface))
            .and_then(|slot| slot.get())
            .is_some_and(Result::is_ok)
    }

    pub fn has_reversal(&self, id: &str) -> bool {
        self.reversals
            .lock()
            .expect("反转片缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .is_some_and(Result::is_ok)
    }

    pub fn has_direct_unmix(&self, id: &str) -> bool {
        self.direct_unmix
            .lock()
            .expect("直扫去串色表缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .is_some_and(Result::is_ok)
    }

    pub fn has_pair(&self, neg_id: &str, paper_id: &str, surface: PrintSurface) -> bool {
        self.pairs
            .lock()
            .expect("配对缓存的锁中毒")
            .iter()
            .find(|((n, p, s), _)| n == neg_id && p == paper_id && *s == surface)
            .and_then(|(_, slot)| slot.get())
            .is_some_and(Result::is_ok)
    }

    pub fn get_cached_negative(&self, id: &str) -> Option<Arc<NegativeModel>> {
        self.negatives
            .lock()
            .expect("负片缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .and_then(|res| res.as_ref().ok().cloned())
    }

    pub fn get_cached_paper(&self, id: &str, surface: PrintSurface) -> Option<Arc<PaperModel>> {
        self.papers
            .lock()
            .expect("相纸缓存的锁中毒")
            .get(&(id.to_string(), surface))
            .and_then(|slot| slot.get())
            .and_then(|res| res.as_ref().ok().cloned())
    }

    pub fn get_cached_reversal(&self, id: &str) -> Option<Arc<FilmModel>> {
        self.reversals
            .lock()
            .expect("反转片缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .and_then(|res| res.as_ref().ok().cloned())
    }

    pub fn get_cached_direct_unmix(&self, id: &str) -> Option<Arc<Lut3>> {
        self.direct_unmix
            .lock()
            .expect("直扫去串色表缓存的锁中毒")
            .get(id)
            .and_then(|slot| slot.get())
            .and_then(|res| res.as_ref().ok().cloned())
    }

    pub fn get_cached_pair(
        &self,
        neg_id: &str,
        paper_id: &str,
        surface: PrintSurface,
    ) -> Option<Arc<FilmModel>> {
        self.pairs
            .lock()
            .expect("配对缓存的锁中毒")
            .iter()
            .find(|((n, p, s), _)| n == neg_id && p == paper_id && *s == surface)
            .and_then(|(_, slot)| slot.get())
            .and_then(|res| res.as_ref().ok().cloned())
    }

    pub fn insert_negative(&self, id: &str, model: Arc<NegativeModel>) {
        let slot = single_slot(&self.negatives, id);
        let _ = slot.set(Ok(model));
    }

    pub fn insert_paper(&self, id: &str, surface: PrintSurface, model: Arc<PaperModel>) {
        let slot = paper_slot(&self.papers, id, surface);
        let _ = slot.set(Ok(model));
    }

    pub fn insert_reversal(&self, id: &str, model: Arc<FilmModel>) {
        let slot = single_slot(&self.reversals, id);
        let _ = slot.set(Ok(model));
    }

    pub fn insert_direct_unmix(&self, id: &str, lut: Arc<Lut3>) {
        let slot = single_slot(&self.direct_unmix, id);
        let _ = slot.set(Ok(lut));
    }

    pub fn insert_pair(
        &self,
        neg_id: &str,
        paper_id: &str,
        surface: PrintSurface,
        model: Arc<FilmModel>,
    ) {
        let slot = self.pair_slot_by_id(neg_id, paper_id, surface);
        let _ = slot.set(Ok(model));
    }

    #[cfg(test)]
    pub fn negative_count(&self) -> usize {
        self.negatives.lock().unwrap().len()
    }

    #[cfg(test)]
    pub fn paper_count(&self) -> usize {
        self.papers.lock().unwrap().len()
    }

    #[cfg(test)]
    pub fn bw_paper_count(&self) -> usize {
        self.bw_papers.lock().unwrap().len()
    }

    #[cfg(test)]
    pub fn reversal_count(&self) -> usize {
        self.reversals.lock().unwrap().len()
    }
}

/// 编号 `id` 的那一份，没有就放一个空的。
fn single_slot<T>(slots: &Mutex<HashMap<String, Slot<T>>>, id: &str) -> Slot<T> {
    let mut slots = slots.lock().expect("表缓存的锁中毒");
    if let Some(slot) = slots.get(id) {
        return slot.clone();
    }
    slots.entry(id.to_string()).or_default().clone()
}

/// 编号 `(id, surface)` 的彩色相纸表槽位，没有就放一个空的。
fn paper_slot(
    slots: &Mutex<HashMap<PaperKey, Slot<PaperModel>>>,
    id: &str,
    surface: PrintSurface,
) -> Slot<PaperModel> {
    let mut slots = slots.lock().expect("相纸缓存的锁中毒");
    let key = (id.to_string(), surface);
    if let Some(slot) = slots.get(&key) {
        return slot.clone();
    }
    slots.entry(key).or_default().clone()
}

/// 不把几 MB 的表打印出来。
impl fmt::Debug for ModelCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelCache").finish_non_exhaustive()
    }
}
