//! 引擎查找表（LUT）紧凑二进制缓存编解码（供 Web 端 OPFS 持久化缓存用，D-42）。
//!
//! 仅用于外壳侧可选的跨会话持久化：
//! - 3D LUT（33³ / 65³）与 4096 点染料量曲线以 `f32` 小端存储（GPU 管线上传本身即截断为 `f32`，
//!   因此缓存命中与冷建表在 GPU 输出上逐位完全一致）；
//! - 标量范围（`range`）与自动平衡（`balance`）原样保存 `f64`，零标定漂移；
//! - 每条缓存键均嵌入对应胶片包的 `data_version` 与 [`MODEL_CACHE_FORMAT_VERSION`]，数据更新或格式变更自动失效。

use std::sync::Arc;

use super::direct_scan::DirectScanProfile;
use super::library::FilmLibrary;
use super::model::{
    DYE_CURVE_POINTS, DyeCurve, FilmModel, Lut3, NegativeModel, PRINT_TABLE_SIZE, PaperModel,
    PrintOutput, SCAN_TABLE_SIZE,
};
use super::stock::StockKind;
use super::surface::PrintSurface;
use crate::edit::EditState;

/// 持久化查找表缓存的二进制格式版本；公式或编码改动时递增，令旧缓存自动失效。
pub const MODEL_CACHE_FORMAT_VERSION: u32 = 1;

const MAGIC: [u8; 8] = *b"SPKLUT01";

const TAG_NEG_CURVE: u8 = 1;
const TAG_PAPER_MODEL: u8 = 2;
const TAG_REVERSAL_SCAN: u8 = 3;
const TAG_DIRECT_UNMIX: u8 = 4;
const TAG_OPTICAL_PAIR: u8 = 5;

fn surface_tag(surface: PrintSurface) -> &'static str {
    match surface {
        PrintSurface::Clean => "clean",
        PrintSurface::Glossy => "glossy",
        PrintSurface::Lustre => "lustre",
        PrintSurface::Matte => "matte",
    }
}

fn parse_surface_tag(s: &str) -> Option<PrintSurface> {
    match s {
        "clean" => Some(PrintSurface::Clean),
        "glossy" => Some(PrintSurface::Glossy),
        "lustre" => Some(PrintSurface::Lustre),
        "matte" => Some(PrintSurface::Matte),
        _ => None,
    }
}

fn neg_key(id: &str, ver: &str) -> String {
    format!("v{MODEL_CACHE_FORMAT_VERSION}:neg:{id}@{ver}")
}

fn paper_key(id: &str, surface: PrintSurface, ver: &str) -> String {
    format!(
        "v{MODEL_CACHE_FORMAT_VERSION}:paper:{id}:{}@{ver}",
        surface_tag(surface)
    )
}

fn reversal_key(id: &str, ver: &str) -> String {
    format!("v{MODEL_CACHE_FORMAT_VERSION}:rev:{id}@{ver}")
}

fn unmix_key(id: &str, ver: &str) -> String {
    format!("v{MODEL_CACHE_FORMAT_VERSION}:unmix:{id}@{ver}")
}

fn pair_key(neg_id: &str, paper_id: &str, neg_ver: &str, paper_ver: &str) -> String {
    format!("v{MODEL_CACHE_FORMAT_VERSION}:pair:{neg_id}+{paper_id}:clean@{neg_ver}+{paper_ver}")
}

fn push_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_curve(out: &mut Vec<u8>, curve: &DyeCurve) {
    push_f64(out, curve.range[0]);
    push_f64(out, curve.range[1]);
    push_u32(out, curve.values.len() as u32);
    for c in &curve.values {
        out.extend_from_slice(&(c[0] as f32).to_le_bytes());
        out.extend_from_slice(&(c[1] as f32).to_le_bytes());
        out.extend_from_slice(&(c[2] as f32).to_le_bytes());
    }
}

fn push_lut3(out: &mut Vec<u8>, lut: &Lut3) {
    push_u32(out, lut.size as u32);
    for axis in &lut.range {
        push_f64(out, axis[0]);
        push_f64(out, axis[1]);
    }
    for n in &lut.nodes {
        out.extend_from_slice(&(n[0] as f32).to_le_bytes());
        out.extend_from_slice(&(n[1] as f32).to_le_bytes());
        out.extend_from_slice(&(n[2] as f32).to_le_bytes());
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let slice = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn read_u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn read_f32(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        v.is_finite().then_some(v)
    }

    fn read_f64(&mut self) -> Option<f64> {
        let v = f64::from_le_bytes(self.take(8)?.try_into().ok()?);
        v.is_finite().then_some(v)
    }

    fn read_header(&mut self, expected_tag: u8) -> Option<()> {
        let magic = self.take(8)?;
        if magic != MAGIC {
            return None;
        }
        let ver = self.read_u32()?;
        if ver != MODEL_CACHE_FORMAT_VERSION {
            return None;
        }
        let tag = self.read_u8()?;
        (tag == expected_tag).then_some(())
    }

    fn read_curve(&mut self) -> Option<DyeCurve> {
        let r0 = self.read_f64()?;
        let r1 = self.read_f64()?;
        if r1 <= r0 {
            return None;
        }
        let len = self.read_u32()? as usize;
        if len != DYE_CURVE_POINTS {
            return None;
        }
        let mut values = Vec::with_capacity(len);
        for _ in 0..len {
            let c0 = f64::from(self.read_f32()?);
            let c1 = f64::from(self.read_f32()?);
            let c2 = f64::from(self.read_f32()?);
            values.push([c0, c1, c2]);
        }
        Some(DyeCurve {
            range: [r0, r1],
            values,
        })
    }

    fn read_lut3(&mut self, expected_size: usize) -> Option<Lut3> {
        let size = self.read_u32()? as usize;
        if size != expected_size {
            return None;
        }
        let mut range = [[0.0; 2]; 3];
        for axis in &mut range {
            axis[0] = self.read_f64()?;
            axis[1] = self.read_f64()?;
            if axis[1] <= axis[0] {
                return None;
            }
        }
        let total = size * size * size;
        let mut nodes = Vec::with_capacity(total);
        for _ in 0..total {
            let v0 = f64::from(self.read_f32()?);
            let v1 = f64::from(self.read_f32()?);
            let v2 = f64::from(self.read_f32()?);
            nodes.push([v0, v1, v2]);
        }
        Some(Lut3 { size, range, nodes })
    }

    fn finish(self) -> Option<()> {
        (self.pos == self.bytes.len()).then_some(())
    }
}

fn begin_blob(tag: u8, capacity: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(&MAGIC);
    push_u32(&mut out, MODEL_CACHE_FORMAT_VERSION);
    out.push(tag);
    out
}

impl FilmLibrary {
    /// 返回渲染 `state` 所需的全部持久化缓存键（按依赖顺序排列，含已命中内存缓存的项）。
    ///
    /// 黑白负片与黑白相纸建表仅需毫秒级，不参与外部磁盘缓存。
    pub fn cache_keys_for_state(&self, state: &EditState) -> Vec<String> {
        let resolved = self.resolve_state(state);
        if resolved.negative.kind.is_bw_negative() {
            return Vec::new();
        }
        let mut keys = Vec::with_capacity(4);
        let neg = &resolved.negative;
        keys.push(neg_key(&neg.id, &neg.data_version));

        if neg.kind == StockKind::Reversal {
            keys.push(reversal_key(&neg.id, &neg.data_version));
            return keys;
        }

        if let Some(DirectScanProfile::Standard | DirectScanProfile::Soft) = resolved.direct_scan {
            keys.push(unmix_key(&neg.id, &neg.data_version));
            return keys;
        }

        let paper = &resolved.paper;
        let surface = if paper.kind == StockKind::Paper {
            resolved.surface
        } else {
            PrintSurface::Clean
        };
        keys.push(paper_key(
            &paper.id,
            PrintSurface::Clean,
            &paper.data_version,
        ));
        if surface != PrintSurface::Clean {
            keys.push(paper_key(&paper.id, surface, &paper.data_version));
        }
        keys.push(pair_key(
            &neg.id,
            &paper.id,
            &neg.data_version,
            &paper.data_version,
        ));
        keys
    }

    /// 返回渲染 `state` 所需、但当前内存 `ModelCache` 尚未建好的持久化缓存键（按依赖顺序排列）。
    ///
    /// 黑白负片与黑白相纸建表仅需毫秒级，不参与外部磁盘缓存。
    pub fn missing_cache_keys(&self, state: &EditState) -> Vec<String> {
        let resolved = self.resolve_state(state);
        if resolved.negative.kind.is_bw_negative() {
            return Vec::new();
        }
        let mut keys = Vec::with_capacity(4);
        let neg = &resolved.negative;
        if !self.models.has_negative(&neg.id) {
            keys.push(neg_key(&neg.id, &neg.data_version));
        }

        if neg.kind == StockKind::Reversal {
            if !self.models.has_reversal(&neg.id) {
                keys.push(reversal_key(&neg.id, &neg.data_version));
            }
            return keys;
        }

        if let Some(DirectScanProfile::Standard | DirectScanProfile::Soft) = resolved.direct_scan {
            if !self.models.has_direct_unmix(&neg.id) {
                keys.push(unmix_key(&neg.id, &neg.data_version));
            }
            return keys;
        }

        let paper = &resolved.paper;
        let surface = if paper.kind == StockKind::Paper {
            resolved.surface
        } else {
            PrintSurface::Clean
        };
        if !self.models.has_paper(&paper.id, PrintSurface::Clean) {
            keys.push(paper_key(
                &paper.id,
                PrintSurface::Clean,
                &paper.data_version,
            ));
        }
        if surface != PrintSurface::Clean && !self.models.has_paper(&paper.id, surface) {
            keys.push(paper_key(&paper.id, surface, &paper.data_version));
        }
        if !self
            .models
            .has_pair(&neg.id, &paper.id, PrintSurface::Clean)
        {
            keys.push(pair_key(
                &neg.id,
                &paper.id,
                &neg.data_version,
                &paper.data_version,
            ));
        }
        keys
    }

    /// 渲染 `state` 所需的全部查找表是否已在内存中就绪（含极速黑白模型）。
    pub fn is_state_cached(&self, state: &EditState) -> bool {
        self.missing_cache_keys(state).is_empty()
    }

    /// 导出当前内存 `ModelCache` 中对应 `key` 的紧凑二进制缓存字节；未建好或版本不匹配时返回 `None`。
    pub fn export_cache_entry(&self, key: &str) -> Option<Vec<u8>> {
        let rest = key.strip_prefix(&format!("v{MODEL_CACHE_FORMAT_VERSION}:"))?;
        if let Some(body) = rest.strip_prefix("neg:") {
            let (id, ver) = body.rsplit_once('@')?;
            let stock = self.get(id)?;
            if stock.data_version != ver || !stock.kind.is_camera_film() {
                return None;
            }
            let model = self.models.get_cached_negative(id)?;
            let mut out = begin_blob(TAG_NEG_CURVE, 64 + DYE_CURVE_POINTS * 12);
            push_curve(&mut out, &model.curve);
            return Some(out);
        }
        if let Some(body) = rest.strip_prefix("paper:") {
            let (id_surf, ver) = body.rsplit_once('@')?;
            let (id, surf_str) = id_surf.rsplit_once(':')?;
            let surface = parse_surface_tag(surf_str)?;
            let stock = self.get(id)?;
            if stock.data_version != ver || !stock.kind.is_print_media() {
                return None;
            }
            let model = self.models.get_cached_paper(id, surface)?;
            let mut out = begin_blob(
                TAG_PAPER_MODEL,
                128 + DYE_CURVE_POINTS * 12 + SCAN_TABLE_SIZE.pow(3) * 12,
            );
            push_curve(&mut out, &model.curve);
            push_lut3(&mut out, &model.scan);
            return Some(out);
        }
        if let Some(body) = rest.strip_prefix("rev:") {
            let (id, ver) = body.rsplit_once('@')?;
            let stock = self.get(id)?;
            if stock.data_version != ver || stock.kind != StockKind::Reversal {
                return None;
            }
            let model = self.models.get_cached_reversal(id)?;
            let mut out = begin_blob(TAG_REVERSAL_SCAN, 96 + SCAN_TABLE_SIZE.pow(3) * 12);
            push_lut3(&mut out, &model.scan);
            return Some(out);
        }
        if let Some(body) = rest.strip_prefix("unmix:") {
            let (id, ver) = body.rsplit_once('@')?;
            let stock = self.get(id)?;
            if stock.data_version != ver || stock.kind != StockKind::Negative {
                return None;
            }
            let lut = self.models.get_cached_direct_unmix(id)?;
            let mut out = begin_blob(TAG_DIRECT_UNMIX, 96 + PRINT_TABLE_SIZE.pow(3) * 12);
            push_lut3(&mut out, &lut);
            return Some(out);
        }
        if let Some(body) = rest.strip_prefix("pair:") {
            let (ids_surf, vers) = body.rsplit_once('@')?;
            let (ids, surf_str) = ids_surf.rsplit_once(':')?;
            if surf_str != "clean" {
                return None;
            }
            let (neg_id, paper_id) = ids.split_once('+')?;
            let (neg_ver, paper_ver) = vers.split_once('+')?;
            let neg = self.get(neg_id)?;
            let paper = self.get(paper_id)?;
            if neg.data_version != neg_ver
                || paper.data_version != paper_ver
                || neg.kind != StockKind::Negative
                || !paper.kind.is_print_media()
            {
                return None;
            }
            let model = self
                .models
                .get_cached_pair(neg_id, paper_id, PrintSurface::Clean)?;
            let PrintOutput::Optical(opt) = &model.output else {
                return None;
            };
            let mut out = begin_blob(TAG_OPTICAL_PAIR, 128 + PRINT_TABLE_SIZE.pow(3) * 12);
            for b in opt.balance {
                push_f64(&mut out, b);
            }
            push_lut3(&mut out, &opt.print);
            return Some(out);
        }
        None
    }

    /// 将外部持久化缓存读取出的字节注入内存 `ModelCache`（损坏、截断或版本不匹配静默返回 `false`）。
    ///
    /// 调用顺序建议遵循 [`Self::missing_cache_keys`] 的输出顺序（先 `neg` / `paper`，再 `rev` / `pair`）。
    pub fn import_cache_entry(&self, key: &str, bytes: &[u8]) -> bool {
        let Some(rest) = key.strip_prefix(&format!("v{MODEL_CACHE_FORMAT_VERSION}:")) else {
            return false;
        };
        if let Some(body) = rest.strip_prefix("neg:") {
            let Some((id, ver)) = body.rsplit_once('@') else {
                return false;
            };
            if self.models.has_negative(id) {
                return true;
            }
            let Some(stock) = self.get(id) else {
                return false;
            };
            if stock.data_version != ver || !stock.kind.is_camera_film() {
                return false;
            }
            let mut r = Reader::new(bytes);
            if r.read_header(TAG_NEG_CURVE).is_none() {
                return false;
            }
            let Some(curve) = r.read_curve() else {
                return false;
            };
            if r.finish().is_none() {
                return false;
            }
            let Ok(model) = NegativeModel::from_cached_curve(&stock, curve) else {
                return false;
            };
            self.models.insert_negative(id, Arc::new(model));
            return true;
        }
        if let Some(body) = rest.strip_prefix("paper:") {
            let Some((id_surf, ver)) = body.rsplit_once('@') else {
                return false;
            };
            let Some((id, surf_str)) = id_surf.rsplit_once(':') else {
                return false;
            };
            let Some(surface) = parse_surface_tag(surf_str) else {
                return false;
            };
            if self.models.has_paper(id, surface) {
                return true;
            }
            let Some(stock) = self.get(id) else {
                return false;
            };
            if stock.data_version != ver || !stock.kind.is_print_media() {
                return false;
            }
            let mut r = Reader::new(bytes);
            if r.read_header(TAG_PAPER_MODEL).is_none() {
                return false;
            }
            let Some(curve) = r.read_curve() else {
                return false;
            };
            let Some(scan) = r.read_lut3(SCAN_TABLE_SIZE) else {
                return false;
            };
            if r.finish().is_none() {
                return false;
            }
            let Ok(model) =
                PaperModel::from_cached(&stock, surface, Arc::new(curve), Arc::new(scan))
            else {
                return false;
            };
            self.models.insert_paper(id, surface, Arc::new(model));
            return true;
        }
        if let Some(body) = rest.strip_prefix("rev:") {
            let Some((id, ver)) = body.rsplit_once('@') else {
                return false;
            };
            if self.models.has_reversal(id) {
                return true;
            }
            let Some(stock) = self.get(id) else {
                return false;
            };
            if stock.data_version != ver || stock.kind != StockKind::Reversal {
                return false;
            }
            let Some(neg_model) = self.models.get_cached_negative(id) else {
                return false;
            };
            let mut r = Reader::new(bytes);
            if r.read_header(TAG_REVERSAL_SCAN).is_none() {
                return false;
            }
            let Some(scan) = r.read_lut3(SCAN_TABLE_SIZE) else {
                return false;
            };
            if r.finish().is_none() {
                return false;
            }
            let model = FilmModel::from_cached_reversal(&stock, &neg_model, Arc::new(scan));
            self.models.insert_reversal(id, Arc::new(model));
            return true;
        }
        if let Some(body) = rest.strip_prefix("unmix:") {
            let Some((id, ver)) = body.rsplit_once('@') else {
                return false;
            };
            if self.models.has_direct_unmix(id) {
                return true;
            }
            let Some(stock) = self.get(id) else {
                return false;
            };
            if stock.data_version != ver || stock.kind != StockKind::Negative {
                return false;
            }
            let mut r = Reader::new(bytes);
            if r.read_header(TAG_DIRECT_UNMIX).is_none() {
                return false;
            }
            let Some(lut) = r.read_lut3(PRINT_TABLE_SIZE) else {
                return false;
            };
            if r.finish().is_none() {
                return false;
            }
            self.models.insert_direct_unmix(id, Arc::new(lut));
            return true;
        }
        if let Some(body) = rest.strip_prefix("pair:") {
            let Some((ids_surf, vers)) = body.rsplit_once('@') else {
                return false;
            };
            let Some((ids, surf_str)) = ids_surf.rsplit_once(':') else {
                return false;
            };
            if surf_str != "clean" {
                return false;
            }
            let Some((neg_id, paper_id)) = ids.split_once('+') else {
                return false;
            };
            let Some((neg_ver, paper_ver)) = vers.split_once('+') else {
                return false;
            };
            if self.models.has_pair(neg_id, paper_id, PrintSurface::Clean) {
                return true;
            }
            let (Some(neg), Some(paper)) = (self.get(neg_id), self.get(paper_id)) else {
                return false;
            };
            if neg.data_version != neg_ver
                || paper.data_version != paper_ver
                || neg.kind != StockKind::Negative
                || !paper.kind.is_print_media()
            {
                return false;
            }
            let (Some(neg_model), Some(paper_model)) = (
                self.models.get_cached_negative(neg_id),
                self.models.get_cached_paper(paper_id, PrintSurface::Clean),
            ) else {
                return false;
            };
            let mut r = Reader::new(bytes);
            if r.read_header(TAG_OPTICAL_PAIR).is_none() {
                return false;
            }
            let (Some(b0), Some(b1), Some(b2)) = (r.read_f64(), r.read_f64(), r.read_f64()) else {
                return false;
            };
            let Some(print) = r.read_lut3(PRINT_TABLE_SIZE) else {
                return false;
            };
            if r.finish().is_none() {
                return false;
            }
            let model =
                FilmModel::from_cached_optical(&neg_model, &paper_model, print, [b0, b1, b2]);
            self.models
                .insert_pair(neg_id, paper_id, PrintSurface::Clean, Arc::new(model));
            return true;
        }
        false
    }
}
