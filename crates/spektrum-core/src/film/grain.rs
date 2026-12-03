//! 物理毫米坐标晶体 / 染料云预计算瓦片颗粒（`docs/specs/film-model.md` 第 26 节，Phase 4A / D-35、D-38、D-41）。
//!
//! 纯基于公开摄影科学文献（Nutting 1913、Siedentopf 1917、Selwyn 1935、Graves & Saunders 1985、
//! Jarvis 1992/1995）：
//! - 在固定物理毫米坐标（常规 384 μm × 384 μm，1.5 μm 纹元，周期无缝）上按各卷特性曲线拟合三速级
//!   卤化银晶体群的 17 档单调共享显影演进；
//! - 彩色负片模拟 C-41 氧化显影剂径向扩散与局部/全局成色剂池饱和平顶，彩色正片模拟 E-6/K-14 二显
//!   留存逆序染料云，黑白负片模拟 Nutting 单色银粒紧凑投影面积（零彩噪）；
//! - 将去均值相对透射率残差量化为 Q14 `i32` 定点并精确配平全瓦片整数和为 0，生成跨后端逐位一致、
//!   零浮点漂移的二维前缀和表（SAT），再以 48 μm 精确圆孔径弦积分归一化承接 Phase 3 跨品牌锚点；
//! - 渲染期采用 3 层 $D_4$ 正交旋转正三角形单纯形无缝拼接（拍板 1A）执行轴对齐精确 SAT 面积积分，
//!   叠加 P0-5 低密度 $C^1$ 防偏置包络后经 $-\log_{10}$ 回到密度域。

use std::f64::consts::SQRT_2;
use std::fmt;
use std::sync::{Arc, OnceLock};

use super::frame::Frame;
use super::model::{DyeCurve, GranularityCurve};
use super::reference::granularity_lookup;
use super::spatial;
use super::stock::StockKind;
use crate::display_encode::reference::lowbias32;
use crate::pipeline::Size;

/// 瓦片边长（纹元数，2 的幂以利位运算与 256 线程 Hillis-Steele 扫描，规格第 26.2 节）。
pub const GRAIN_TILE_SIZE: usize = 256;
/// 瓦片纹元总数（`256 × 256 = 65536`）。
pub const GRAIN_TILE_PIXELS: usize = GRAIN_TILE_SIZE * GRAIN_TILE_SIZE;
/// 空间晶胞边长（纹元数，与 GPU `@workgroup_size(8, 8)` 一一对应）。
pub const GRAIN_CELL_SIZE: usize = 8;
/// 每边晶胞数（`256 / 8 = 32`）。
pub const GRAIN_CELL_COUNT: usize = GRAIN_TILE_SIZE / GRAIN_CELL_SIZE;
/// 每晶胞三速级晶体上限（截断泊松均值 5.5，上限 12 颗）。
pub const GRAIN_CRYSTALS_PER_CELL: usize = 12;
/// 密度层级数（`l = 0..=16`）。
pub const GRAIN_LEVELS: usize = 17;
/// 两级预烘焙纹理每通道的 `R32Uint` 数组层数：第 `l` 层（`l = 0..=15`）每个纹元存
/// `pack2x16float(B[l], B[l+1])`，一次读出一对相邻层级 `(l0, l0+1)`（规格第 26.4 节）。
pub const GRAIN_BAKED_LAYERS: usize = GRAIN_LEVELS - 1;
/// 烘焙调度每通道的组数：每个线程照旧算一个步长 3 的 4 元组 `B[3g]…B[3g+3]`（`g = 0..=5`），
/// 再拆成 3 层写出（最后一组只写第 15 层）。和 [`GRAIN_BAKED_LAYERS`] 是两个数，不能混用。
pub const GRAIN_BAKE_GROUPS: usize = 6;
/// Q14 定点量化倍率（`2^14 = 16384`，全图 65536 纹元最坏累加和 ≤ 2^30 < i32::MAX，永不溢出）。
pub const GRAIN_Q_SCALE: f64 = 16_384.0;
/// 48 μm 圆孔径标定采样网格每边步数（`32 × 32 = 1024` 个圆心，步长 8 纹元）。
pub const GRAIN_CALIB_GRID: usize = 32;
/// 48 μm 圆孔径标定圆心步长（纹元，`256 / 32 = 8`）。
pub const GRAIN_CALIB_STRIDE: usize = GRAIN_TILE_SIZE / GRAIN_CALIB_GRID;
/// 3 层正三角形单纯形宏块有效边长（纹元）：`128 * sqrt(3/2)` 使原平面等边三角形边长精确等于 128 纹元
/// （常规 1.5 μm 纹元下物理边长 192 μm，严格等于瓦片周期 `M = 256` 纹元的一半）：位移 1 个瓦片周期
/// 时不再共享任何单纯形顶点，将长程自相关从 ~0.66 降至噪声底并彻底消除周期壁纸与莫尔干涉波纹。
pub const GRAIN_SIMPLEX_SCALE: f64 = 156.767_343_538_123_4;
/// 2D Simplex 剪切常数 `K1 = (sqrt(3) - 1) / 2`。
pub const GRAIN_SIMPLEX_K1: f64 = 0.366_025_403_784_438_65;
/// 透射率域返回密度域的最小透射率下限（防极端 `s_grain` 下 `log10(<= 0)`）。
pub const GRAIN_MIN_TRANSMITTANCE: f64 = 0.05;

/// 三速级对数正态感光阈值中心 `μ_s` 与宽度 `σ_s`（规格第 26.2 节）。
const STRATA_MU: [f64; 3] = [0.22, 0.50, 0.78];
const STRATA_SIGMA: [f64; 3] = [0.16, 0.18, 0.16];
/// 彩色负片 / 反转片三速级相对半径倍率与单颗峰值密度权（Jarvis 1992/1995 单染料云峰值密度 ~0.05–0.16；
/// 三速级粒径均值 ±18% 叠加单晶微扰 [0.85, 1.15]，总跨度 ~2×，既呈现高/暗部颗粒粗细演进，又贴合标称云径）。
const COLOR_STRATA_RADIUS_MUL: [f64; 3] = [1.18, 1.00, 0.82];
const COLOR_STRATA_PEAK: [f64; 3] = [0.16, 0.11, 0.075];
/// 黑白负片三速级相对半径倍率与单颗峰值密度权（泊松平均 5.5 核/晶胞，自然覆及净银密度 0.05–2.0）。
const BW_STRATA_RADIUS_MUL: [f64; 3] = [1.20, 1.00, 0.80];
const BW_STRATA_PEAK: [f64; 3] = [0.18, 0.12, 0.08];

/// 截断泊松分布 `Poisson(λ = 5.5)` 在 `0..=12` 颗/晶胞的 24 位累积概率阈值（Fano Factor = 0.982，
/// 消除固定每晶胞 12 颗导致的蓝噪声低频方差压制，严格服从 Nutting / Siedentopf 空间泊松涂布定律）。
const POISSON_CELL_U24: [u32; 12] = [
    68_565, 445_670, 1_482_710, 3_383_951, 5_998_157, 8_873_783, 11_509_774, 13_580_909,
    15_004_815, 15_874_980, 16_353_570, 16_592_866,
];

/// 晶体哈希与单纯形顶点哈希盐（与 `grain_tile.wgsl` / `negative.wgsl` 逐位一致）。
pub const GRAIN_CRYSTAL_SALT: u32 = 0x632b_e5ab;
pub const GRAIN_CELL_SALT: u32 = 0x243f_6a88;
pub const GRAIN_CHANNEL_MUL: u32 = 0x9e37_79b9;
pub const GRAIN_HASH_M1: u32 = 0x85eb_ca6b;
pub const GRAIN_HASH_M2: u32 = 0xc2b2_ae35;
pub const GRAIN_VERTEX_SALT: u32 = 0x517c_c1b7;

/// 三类胶片的颗粒微观物理形态（规格第 26.2 节）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum GrainKind {
    /// 彩色负片（C-41 Jarvis 扩散-饱和平顶染料云 + 成色剂池饱和，快→中→慢正序）。
    ColorNegative = 0,
    /// 彩色正片 / 反转片（E-6/K-14 二显留存染料云，慢→中→快逆序）。
    Reversal = 1,
    /// 黑白负片（Nutting 单色银粒 4 阶超高斯紧凑投影，单通道零彩噪）。
    BwNegative = 2,
}

impl GrainKind {
    pub fn from_stock_kind(kind: StockKind) -> Self {
        match kind {
            StockKind::Reversal => Self::Reversal,
            StockKind::BwNegative => Self::BwNegative,
            _ => Self::ColorNegative,
        }
    }

    pub const fn channels(self) -> usize {
        match self {
            Self::BwNegative => 1,
            Self::ColorNegative | Self::Reversal => 3,
        }
    }
}

/// 轻量颗粒瓦片生成配方（约 1 KB，常驻 `NegativeModel` / `ModelCache`，供 GPU Compute 与 CPU 参考共用）。
#[derive(Clone, Debug, PartialEq)]
pub struct GrainRecipe {
    /// 由胶片编号派生的 32 位确定性种子（FNV-1a）。
    pub stock_seed: u32,
    pub kind: GrainKind,
    /// 瓦片独立通道数（彩色 3，黑白 1）。
    pub channels: usize,
    /// 单纹元物理边长（μm）：真实胶片恒为 1.5 μm（256×256 覆盖 384×384 μm）；测试大幅放大孔径/云径时等比缩放。
    pub texel_um: f64,
    /// 测量孔径直径（纹元单位，`aperture_um / texel_um`，真实胶片为 32.0）。
    pub aperture_texels: f64,
    /// 基础染料云/银粒高斯标准差（纹元单位，`(cloud_diameter_um / 4) / texel_um`）。
    pub cloud_sigma_texels: f64,
    /// Jarvis 局部成色剂饱和指数 `β`（彩负 2.0，反转 1.6，黑白 0.0）。
    pub beta: f64,
    /// 成色剂池宏观饱和上限 `D_pool`（彩负 2.8，反转 3.5，黑白 0.0 表示不压平）。
    pub pool_density: f64,
    /// 三速级相对半径倍率（快 / 中 / 慢）。
    pub strata_radius_mul: [f64; 3],
    /// 三速级单颗峰值密度权（快 / 中 / 慢）。
    pub strata_peak: [f64; 3],
    /// 各通道染料量上限（用于将染料量 `c` 映射到 `0..=16` 层级）。
    pub c_max: [f64; 3],
    /// `[channel][level][stratum]` 的单调显影概率 `p_{s,k}(l) ∈ (0, 1)`。
    pub dev_prob: [[[f64; 3]; GRAIN_LEVELS]; 3],
}

impl GrainRecipe {
    /// 由胶片编号、种类、特性曲线与颗粒度数据构建确定性物理配方（规格第 26.2 节）。
    pub fn build(
        stock_id: &str,
        kind: StockKind,
        curve: &DyeCurve,
        c_max: [f64; 3],
        granularity: &GranularityCurve,
    ) -> Self {
        let grain_kind = GrainKind::from_stock_kind(kind);
        let channels = grain_kind.channels();
        let stock_seed = fnv1a_32(stock_id.as_bytes());
        // 常规真实胶片取 1.5 μm/纹元（256×256 纹元覆盖 384×384 μm 物理面积，显存不变仍为 12.75 / 4.25 MiB，
        // 48 μm 孔径精确等于 32 纹元，兼顾 Super 16 45 MP 1.51 μm/px 采样与 2.25× 低频面积自由度）。
        let texel_um = if granularity.aperture_um <= 64.0 && granularity.cloud_diameter_um <= 24.0 {
            1.5
        } else {
            (granularity.aperture_um / 32.0)
                .max(granularity.cloud_diameter_um / 16.0)
                .max(1.5)
        };
        let aperture_texels = granularity.aperture_um / texel_um;
        let (beta, pool_density, strata_radius_mul, strata_peak, moment_mul) = match grain_kind {
            // 与直径 cloud_diameter_um 的均匀圆盘二阶矩严格等价（<r^2> = d^2 / 8）：
            // C-41 Jarvis 平顶核 (β=2.0) 需缩 0.9038，反转 (β=1.6) 缩 0.9191，黑白 4 阶超高斯需扩 π^(1/4) ≈ 1.3313。
            GrainKind::ColorNegative => (
                2.0,
                2.8,
                COLOR_STRATA_RADIUS_MUL,
                COLOR_STRATA_PEAK,
                0.903_8,
            ),
            GrainKind::Reversal => (
                1.6,
                3.5,
                COLOR_STRATA_RADIUS_MUL,
                COLOR_STRATA_PEAK,
                0.919_1,
            ),
            GrainKind::BwNegative => (
                0.0,
                0.0,
                BW_STRATA_RADIUS_MUL,
                BW_STRATA_PEAK,
                1.331_335_363_800_389_7,
            ),
        };
        let cloud_sigma_texels =
            (granularity.cloud_diameter_um * 0.25 * moment_mul / texel_um).max(0.5);

        let mut dev_prob = [[[0.0; 3]; GRAIN_LEVELS]; 3];
        for (ch, ch_slot) in dev_prob.iter_mut().enumerate() {
            let src_ch = if grain_kind == GrainKind::BwNegative {
                0
            } else {
                ch
            };
            let is_rev = grain_kind == GrainKind::Reversal;
            let xi = fit_curve_xi(curve, src_ch, c_max[src_ch], is_rev);
            for l in 0..GRAIN_LEVELS {
                for s in 0..3 {
                    let p =
                        normal_cdf((xi[l] - STRATA_MU[s]) / STRATA_SIGMA[s]).clamp(1e-4, 0.9999);
                    // 反转片二显留存逆序：低密度（高光）先留存慢细晶（s=2），暗部汇入快粗晶（s=0）。
                    let dst_s = if is_rev { 2 - s } else { s };
                    ch_slot[l][dst_s] = p;
                }
            }
            // 严格保证随层级单调不减（防极端非单调曲线毛刺破坏同批晶体单调演进）。
            for l in 1..GRAIN_LEVELS {
                for s in 0..3 {
                    if ch_slot[l][s] < ch_slot[l - 1][s] {
                        ch_slot[l][s] = ch_slot[l - 1][s];
                    }
                }
            }
        }

        Self {
            stock_seed,
            kind: grain_kind,
            channels,
            texel_um,
            aperture_texels,
            cloud_sigma_texels,
            beta,
            pool_density,
            strata_radius_mul,
            strata_peak,
            c_max,
            dev_prob,
        }
    }

    /// GPU SAT 主缓冲字节数（彩色 12.75 MiB，黑白 4.25 MiB）。
    pub const fn sat_buffer_bytes(&self) -> u64 {
        (self.channels * GRAIN_LEVELS * GRAIN_TILE_PIXELS * 4) as u64
    }
}

/// 预计算完成的物理颗粒 Q14 `i32` SAT 瓦片集合（CPU f64 参考版本）。
#[derive(Clone)]
pub struct GrainTileSet {
    pub channels: usize,
    /// 平面布局：`((ch * GRAIN_LEVELS + level) * 256 + y) * 256 + x`，存 `S[1..=256, 1..=256]`。
    pub sat: Vec<i32>,
    /// 每通道每层的 48 μm 圆孔径单位化系数 `1 / s_48(l, k)`（黑白三通道复制通道 0）。
    pub scale: [[f64; GRAIN_LEVELS]; 3],
    /// 每通道相邻层级 `(l, l+1)` 的 48 μm 圆孔径相关系数 `ρ_{l, l+1}`（末槽恒为 1.0）。
    pub rho: [[f64; GRAIN_LEVELS]; 3],
}

impl fmt::Debug for GrainTileSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GrainTileSet")
            .field("channels", &self.channels)
            .field("sat_len", &self.sat.len())
            .finish_non_exhaustive()
    }
}

/// 惰性持有的 CPU 参考颗粒瓦片缓存：普通 GPU 渲染永不触发构建（常驻仅 ~1 KB 配方）；
/// CPU 参考实现、单测、`chain-check` 与金样图按需构建并随 `ModelCache::trim` 回收。
#[derive(Clone)]
pub struct GrainTileCache {
    recipe: GrainRecipe,
    tiles: Arc<OnceLock<Arc<GrainTileSet>>>,
}

impl GrainTileCache {
    pub fn new(recipe: GrainRecipe) -> Self {
        Self {
            recipe,
            tiles: Arc::new(OnceLock::new()),
        }
    }

    pub fn recipe(&self) -> &GrainRecipe {
        &self.recipe
    }

    /// 获取或按需构建 CPU f64 参考 Q14 `i32` SAT 瓦片集。
    pub fn tiles(&self) -> &Arc<GrainTileSet> {
        self.tiles
            .get_or_init(|| Arc::new(build_reference_tiles(&self.recipe)))
    }
}

impl PartialEq for GrainTileCache {
    fn eq(&self, other: &Self) -> bool {
        self.recipe == other.recipe
    }
}

impl fmt::Debug for GrainTileCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GrainTileCache")
            .field("recipe", &self.recipe)
            .field("built", &self.tiles.get().is_some())
            .finish()
    }
}

/// FNV-1a 32 位哈希（用于由胶片编号派生确定性种子）。
fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in bytes {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// 标准正态累积分布函数 `Φ(x) = 0.5 * (1 + erf(x / sqrt(2)))`。
fn normal_cdf(x: f64) -> f64 {
    0.5 * (1.0 + spatial::erf_f64(x / SQRT_2))
}

/// 由特性曲线提取 17 档归一化密度 `a_l = l/16` 对应的归一化曝光位置 `ξ_l ∈ [0.04, 1.0]`（规格第 26.2 节）。
fn fit_curve_xi(curve: &DyeCurve, ch: usize, c_max: f64, is_reversal: bool) -> [f64; GRAIN_LEVELS] {
    let n = curve.values.len();
    let [x0, x1] = curve.range;
    let inv_last = (x1 - x0) / (n - 1) as f64;
    let c_max = c_max.max(1e-6);

    // 按染料量从 0 上升到 c_max 的方向反查首个到达目标归一化密度 `target` 的曝光坐标 lg H。
    let find_log_h = |target: f64| -> f64 {
        let target_c = target * c_max;
        if is_reversal {
            // 反转片从高曝光端（索引 n-1，c≈0）向低曝光端（索引 0，c≈c_max）递增搜索。
            let mut prev_c = curve.values[n - 1][ch];
            let mut prev_x = x1;
            for idx in (0..n - 1).rev() {
                let c = curve.values[idx][ch];
                let x = x0 + idx as f64 * inv_last;
                if c >= target_c && c > prev_c {
                    let t = ((target_c - prev_c) / (c - prev_c)).clamp(0.0, 1.0);
                    return prev_x + (x - prev_x) * t;
                }
                prev_c = c;
                prev_x = x;
            }
            x0
        } else {
            let mut prev_c = curve.values[0][ch];
            let mut prev_x = x0;
            for (idx, val) in curve.values.iter().enumerate().skip(1) {
                let c = val[ch];
                let x = x0 + idx as f64 * inv_last;
                if c >= target_c && c > prev_c {
                    let t = ((target_c - prev_c) / (c - prev_c)).clamp(0.0, 1.0);
                    return prev_x + (x - prev_x) * t;
                }
                prev_c = c;
                prev_x = x;
            }
            x1
        }
    };

    let h05 = find_log_h(0.05);
    let h95 = find_log_h(0.95);
    // 反转片沿高光→暗部方向曝光递减，span 带符号，除后自然映射到递增的 [0, 1]。
    let span = h95 - h05;
    let mut xi = [0.0; GRAIN_LEVELS];
    xi[0] = 0.04;
    for (l, slot) in xi.iter_mut().enumerate().skip(1) {
        let a = l as f64 / (GRAIN_LEVELS - 1) as f64;
        let h = find_log_h(a);
        let norm = if span.abs() > 1e-6 {
            (h - h05) / span
        } else {
            a
        };
        *slot = norm.clamp(0.04, 1.0);
    }
    // 保证单调不减。
    for l in 1..GRAIN_LEVELS {
        if xi[l] < xi[l - 1] {
            xi[l] = xi[l - 1];
        }
    }
    xi
}

/// 单个晶体在晶胞内的确定性属性（与 `grain_tile.wgsl` 逐位一致）。
#[derive(Clone, Copy, Debug)]
struct Crystal {
    /// 晶胞内连续坐标（纹元，叠加晶胞原点后为瓦片坐标）。
    x: f64,
    y: f64,
    /// `1 / (2 * sigma_i^2)`。
    inv_2s2: f64,
    /// 截断半径平方 `r_cut^2`。
    r_cut2: f64,
    /// 峰值密度权。
    peak: f64,
    /// 最早激活层级 `0..=GRAIN_LEVELS`（`GRAIN_LEVELS` 表示全不激活）。
    first_level: usize,
}

#[inline]
fn poisson_cell_count(stock_seed: u32, ch: usize, cx: u32, cy: u32) -> usize {
    let key = stock_seed
        ^ (ch as u32).wrapping_mul(GRAIN_CHANNEL_MUL)
        ^ lowbias32(cx.wrapping_add(cy << 8).wrapping_add(GRAIN_CELL_SALT));
    let u24 = lowbias32(key) >> 8;
    for (k, &thr) in POISSON_CELL_U24.iter().enumerate() {
        if u24 < thr {
            return k;
        }
    }
    GRAIN_CRYSTALS_PER_CELL
}

#[inline]
fn crystal_stratum_from_hash(h1: u32) -> usize {
    match (h1 >> 16) % 6 {
        0 => 0,
        1 | 2 => 1,
        _ => 2,
    }
}

#[inline]
fn generate_crystal(
    recipe: &GrainRecipe,
    ch: usize,
    cx: u32,
    cy: u32,
    idx: usize,
    cell_n: usize,
) -> Crystal {
    if idx >= cell_n {
        return Crystal {
            x: 0.0,
            y: 0.0,
            inv_2s2: 0.0,
            r_cut2: 0.0,
            peak: 0.0,
            first_level: GRAIN_LEVELS,
        };
    }
    let key = recipe.stock_seed
        ^ (ch as u32).wrapping_mul(GRAIN_CHANNEL_MUL)
        ^ lowbias32(
            cx.wrapping_add(cy << 8)
                .wrapping_add((idx as u32) << 16)
                .wrapping_add(GRAIN_CRYSTAL_SALT),
        );
    let h0 = lowbias32(key);
    let h1 = lowbias32(h0.wrapping_add(GRAIN_HASH_M1));
    let h2 = lowbias32(h1.wrapping_add(GRAIN_HASH_M2));
    let s = crystal_stratum_from_hash(h1);

    let ux = f64::from(h0 & 0xFFFF) * (8.0 / 65_536.0);
    let uy = f64::from((h0 >> 16) & 0xFFFF) * (8.0 / 65_536.0);
    let u_sz = f64::from(h1 & 0xFFFF) * (1.0 / 65_536.0);
    let size_mul = 0.85 + 0.30 * u_sz;
    let u_dev = (f64::from(h2 >> 8) + 0.5) * (1.0 / 16_777_216.0);

    let sigma = recipe.cloud_sigma_texels * recipe.strata_radius_mul[s] * size_mul;
    let inv_2s2 = 0.5 / (sigma * sigma);
    let r_cut = if recipe.kind == GrainKind::BwNegative {
        // 4 阶超高斯在 r = 2.45 * sigma 处已衰减至 exp(-(2.45^2/2)^2) ≈ 1.2e-4，且对全部真实黑白胶片严格 < 16 纹元。
        2.45 * sigma
    } else {
        3.0 * sigma
    };

    let mut first_level = GRAIN_LEVELS;
    for (l, probs) in recipe.dev_prob[ch].iter().enumerate() {
        if u_dev < probs[s] {
            first_level = l;
            break;
        }
    }

    Crystal {
        x: ux,
        y: uy,
        inv_2s2,
        r_cut2: r_cut * r_cut,
        peak: recipe.strata_peak[s],
        first_level,
    }
}

/// 规格第 26.2–26.3 节：f64 CPU 参考构建全通道 17 档周期晶体瓦片、Q14 `i32` 零均值 SAT 与 48 μm 精确标定。
pub fn build_reference_tiles(recipe: &GrainRecipe) -> GrainTileSet {
    let channels = recipe.channels;
    let mut sat = vec![0i32; channels * GRAIN_LEVELS * GRAIN_TILE_PIXELS];
    let mut scale = [[0.0f64; GRAIN_LEVELS]; 3];
    let mut rho = [[1.0f64; GRAIN_LEVELS]; 3];

    let is_bw = recipe.kind == GrainKind::BwNegative;
    let inv_one_minus_exp_neg_beta = if !is_bw {
        1.0 / (1.0 - (-recipe.beta).exp())
    } else {
        0.0
    };
    let inv_pool = if !is_bw {
        1.0 / recipe.pool_density
    } else {
        0.0
    };

    for ch in 0..channels {
        // 1. 预生成当前通道全部 32×32 晶胞的泊松涂布晶体，按晶胞收集顺序与 WGSL 严格对齐。
        let mut cells = Vec::with_capacity(GRAIN_CELL_COUNT * GRAIN_CELL_COUNT);
        for cy in 0..GRAIN_CELL_COUNT as u32 {
            for cx in 0..GRAIN_CELL_COUNT as u32 {
                let cell_n = poisson_cell_count(recipe.stock_seed, ch, cx, cy);
                let list: [Crystal; GRAIN_CRYSTALS_PER_CELL] =
                    std::array::from_fn(|idx| generate_crystal(recipe, ch, cx, cy, idx, cell_n));
                cells.push(list);
            }
        }

        // 2. Pass 1：按晶胞 8×8 收集 5×5 邻域（300 颗晶体），17 档共享单次空间核求值。
        let mut trans = vec![0.0f64; GRAIN_LEVELS * GRAIN_TILE_PIXELS];
        let mut cell_neighbors = Vec::with_capacity(25 * GRAIN_CRYSTALS_PER_CELL);
        for cy in 0..GRAIN_CELL_COUNT as i32 {
            for cx in 0..GRAIN_CELL_COUNT as i32 {
                cell_neighbors.clear();
                for dy in -2..=2i32 {
                    let ny = (cy + dy).rem_euclid(GRAIN_CELL_COUNT as i32) as usize;
                    let off_y = (dy * GRAIN_CELL_SIZE as i32) as f64;
                    for dx in -2..=2i32 {
                        let nx = (cx + dx).rem_euclid(GRAIN_CELL_COUNT as i32) as usize;
                        let off_x = (dx * GRAIN_CELL_SIZE as i32) as f64;
                        for &cr in &cells[ny * GRAIN_CELL_COUNT + nx] {
                            if cr.first_level < GRAIN_LEVELS {
                                cell_neighbors.push(Crystal {
                                    x: cr.x + off_x,
                                    y: cr.y + off_y,
                                    ..cr
                                });
                            }
                        }
                    }
                }
                for ly in 0..GRAIN_CELL_SIZE {
                    let py = ly as f64 + 0.5;
                    let gy = cy as usize * GRAIN_CELL_SIZE + ly;
                    for lx in 0..GRAIN_CELL_SIZE {
                        let px = lx as f64 + 0.5;
                        let gx = cx as usize * GRAIN_CELL_SIZE + lx;
                        let mut delta_d = [0.0f64; GRAIN_LEVELS];
                        for cr in &cell_neighbors {
                            let dx = px - cr.x;
                            let dy = py - cr.y;
                            let r2 = dx * dx + dy * dy;
                            if r2 < cr.r_cut2 {
                                let k = if is_bw {
                                    let u = r2 * cr.inv_2s2;
                                    (-(u * u)).exp()
                                } else {
                                    let g = (-r2 * cr.inv_2s2).exp();
                                    (1.0 - (-recipe.beta * g).exp()) * inv_one_minus_exp_neg_beta
                                };
                                delta_d[cr.first_level] += cr.peak * k;
                            }
                        }
                        let mut acc = 0.0;
                        let pix = gy * GRAIN_TILE_SIZE + gx;
                        for (l, &dd) in delta_d.iter().enumerate() {
                            acc += dd;
                            let d_micro = if is_bw {
                                acc
                            } else {
                                recipe.pool_density * (1.0 - (-acc * inv_pool).exp())
                            };
                            trans[l * GRAIN_TILE_PIXELS + pix] = 10f64.powf(-d_micro);
                        }
                    }
                }
            }
        }

        // 3. Pass 2–4：逐层去均值相对透射率残差 → Q14 定点化 → 位反转精确零均值配平 → 2D i32 前缀和。
        for l in 0..GRAIN_LEVELS {
            let slice = &trans[l * GRAIN_TILE_PIXELS..(l + 1) * GRAIN_TILE_PIXELS];
            let mean = slice.iter().sum::<f64>() / GRAIN_TILE_PIXELS as f64;
            let inv_mean = if mean > 1e-12 { 1.0 / mean } else { 0.0 };
            let mut max_abs = 0.0f64;
            for &t in slice {
                let tau = t * inv_mean - 1.0;
                max_abs = max_abs.max(tau.abs());
            }
            let inv_max = if max_abs > 1e-12 {
                GRAIN_Q_SCALE / max_abs
            } else {
                0.0
            };

            let mut q0 = vec![0i32; GRAIN_TILE_PIXELS];
            let mut sum_i32: i32 = 0;
            for (i, &t) in slice.iter().enumerate() {
                let tau = t * inv_mean - 1.0;
                // 与 WGSL round() 一致（banker's rounding / round-ties-even，误差 ≤ 1 LSB）。
                let v = (tau * inv_max)
                    .round_ties_even()
                    .clamp(-GRAIN_Q_SCALE, GRAIN_Q_SCALE) as i32;
                q0[i] = v;
                sum_i32 = sum_i32.wrapping_add(v);
            }

            // 精确整数零均值配平：16 位位反转双射将余数均匀散布全瓦片（65536 纹元），使 Σ q ≡ 0。
            let base = sum_i32 >> 16;
            let rem = (sum_i32 - (base << 16)) as u32;
            let plane_offset = (ch * GRAIN_LEVELS + l) * GRAIN_TILE_PIXELS;
            let plane = &mut sat[plane_offset..plane_offset + GRAIN_TILE_PIXELS];
            for y in 0..GRAIN_TILE_SIZE {
                let mut row_acc = 0i32;
                for x in 0..GRAIN_TILE_SIZE {
                    let idx = y * GRAIN_TILE_SIZE + x;
                    let rank = (idx as u32).reverse_bits() >> 16;
                    let q = q0[idx] - base - i32::from(rank < rem);
                    row_acc += q;
                    plane[idx] = row_acc;
                }
            }
            for x in 0..GRAIN_TILE_SIZE {
                let mut col_acc = 0i32;
                for y in 0..GRAIN_TILE_SIZE {
                    let idx = y * GRAIN_TILE_SIZE + x;
                    col_acc += plane[idx];
                    plane[idx] = col_acc;
                }
            }
            debug_assert_eq!(
                plane[GRAIN_TILE_PIXELS - 1],
                0,
                "精确零均值配平后 SAT 右下角必须严格为 0"
            );
        }

        // 4. Pass 5：48 μm 精确圆孔径弦积分标定每层 scale 与相邻层相关系数 rho。
        let (ch_scale, ch_rho) = calibrate_aperture_48um(&sat, ch, recipe.aperture_texels);
        scale[ch] = ch_scale;
        rho[ch] = ch_rho;
    }

    if channels == 1 {
        scale[1] = scale[0];
        scale[2] = scale[0];
        rho[1] = rho[0];
        rho[2] = rho[0];
    }

    GrainTileSet {
        channels,
        sat,
        scale,
        rho,
    }
}

/// 周期延拓 2D `i32` 前缀和 `S_ext(i, j)`（规格第 26.3 节）。
/// 因精确零均值配平保证 `S[256, 256] ≡ 0`，该式对任意整数 `(i, j) ∈ ℤ²` 均精确成立。
#[inline]
pub fn sat_ext(sat: &[i32], plane_base: usize, i: i32, j: i32) -> i32 {
    let kx = i >> 8;
    let rx = (i & 255) as usize;
    let ky = j >> 8;
    let ry = (j & 255) as usize;
    let s_xy = if rx == 0 || ry == 0 {
        0
    } else {
        sat[plane_base + ((ry - 1) << 8) + (rx - 1)]
    };
    let s_row = if kx == 0 || ry == 0 {
        0
    } else {
        sat[plane_base + ((ry - 1) << 8) + 255]
    };
    let s_col = if ky == 0 || rx == 0 {
        0
    } else {
        sat[plane_base + (255 << 8) + (rx - 1)]
    };
    s_xy + kx * s_row + ky * s_col
}

/// 单行 `y ∈ 0..256` 到非负整数列 `i` 的 1D 周期前缀和 `R_ext(y, i)`（纯 `i32`）。
#[inline]
fn sat_row_prefix_ext(sat: &[i32], plane_base: usize, y: usize, i: i32) -> i32 {
    let kx = i >> 8;
    let rx = (i & 255) as usize;
    let row_prefix = |col: usize| -> i32 {
        if col == 0 {
            return 0;
        }
        let s1 = sat[plane_base + (y << 8) + (col - 1)];
        let s0 = if y == 0 {
            0
        } else {
            sat[plane_base + ((y - 1) << 8) + (col - 1)]
        };
        s1 - s0
    };
    let mut sum = row_prefix(rx);
    if kx != 0 {
        sum += kx * row_prefix(GRAIN_TILE_SIZE);
    }
    sum
}

/// 在单行 `y ∈ 0..256` 上对连续区间 `[x0, x1]` 做精确 1D `i32` 差分积分（48 μm 圆孔径弦积分用）。
#[inline]
fn sat_row_strip_integral(sat: &[i32], plane_base: usize, y: usize, x0: f64, x1: f64) -> f64 {
    let m = GRAIN_TILE_SIZE as f64;
    let x0_m = x0 - m * (x0 / m).floor();
    let x1_m = x0_m + (x1 - x0);
    let i0 = x0_m.floor() as i32;
    let f0 = x0_m - f64::from(i0);
    let i1 = x1_m.floor() as i32;
    let f1 = x1_m - f64::from(i1);

    let r0 = sat_row_prefix_ext(sat, plane_base, y, i0);
    let r0_n = sat_row_prefix_ext(sat, plane_base, y, i0 + 1);
    let r1 = sat_row_prefix_ext(sat, plane_base, y, i1);
    let r1_n = sat_row_prefix_ext(sat, plane_base, y, i1 + 1);
    let int_part = r1 - r0;
    let q0 = r0_n - r0;
    let q1 = r1_n - r1;
    f64::from(int_part) + f1 * f64::from(q1) - f0 * f64::from(q0)
}

/// 规格第 26.3 节：利用精确 `i32` SAT 在周期瓦片上均匀布设 `32 × 32 = 1024` 个直径 `aperture_texels` 的圆孔径，
/// 以全部 1 纹元高水平弦精确积分，求得各层单位化缩放 `scale[l] = 1 / s_48(l)` 与相邻层相关系数 `rho[l]`。
pub fn calibrate_aperture_48um(
    sat: &[i32],
    ch: usize,
    aperture_texels: f64,
) -> ([f64; GRAIN_LEVELS], [f64; GRAIN_LEVELS]) {
    let radius = 0.5 * aperture_texels;
    let half_rows = radius.ceil() as i32;
    let mut chords: Vec<(i32, f64)> = Vec::with_capacity((2 * half_rows) as usize);
    let mut total_area = 0.0;
    for dy in -half_rows..half_rows {
        let ym = f64::from(dy) + 0.5;
        let rem = radius * radius - ym * ym;
        if rem > 0.0 {
            let hx = rem.sqrt();
            chords.push((dy, hx));
            total_area += 2.0 * hx;
        }
    }
    let inv_area = if total_area > 1e-12 {
        1.0 / total_area
    } else {
        0.0
    };

    let sample_count = GRAIN_CALIB_GRID * GRAIN_CALIB_GRID;
    let inv_samples = 1.0 / sample_count as f64;
    let mut samples = vec![0.0f64; GRAIN_LEVELS * sample_count];
    let mut stds = [0.0f64; GRAIN_LEVELS];
    let mut means = [0.0f64; GRAIN_LEVELS];

    for l in 0..GRAIN_LEVELS {
        let plane_base = (ch * GRAIN_LEVELS + l) * GRAIN_TILE_PIXELS;
        let dst = &mut samples[l * sample_count..(l + 1) * sample_count];
        let mut sum = 0.0;
        for gy in 0..GRAIN_CALIB_GRID {
            let cy = (gy * GRAIN_CALIB_STRIDE) as i32;
            for gx in 0..GRAIN_CALIB_GRID {
                let cx = (gx * GRAIN_CALIB_STRIDE) as f64;
                let mut acc = 0.0;
                for &(dy, hx) in &chords {
                    let y = (cy + dy).rem_euclid(GRAIN_TILE_SIZE as i32) as usize;
                    acc += sat_row_strip_integral(sat, plane_base, y, cx - hx, cx + hx);
                }
                let val = acc * inv_area;
                dst[gy * GRAIN_CALIB_GRID + gx] = val;
                sum += val;
            }
        }
        let mean = sum * inv_samples;
        let var = dst
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f64>()
            * inv_samples;
        means[l] = mean;
        stds[l] = var.sqrt();
    }

    let mut scale = [0.0f64; GRAIN_LEVELS];
    let mut rho = [1.0f64; GRAIN_LEVELS];
    for l in 0..GRAIN_LEVELS {
        scale[l] = if stds[l] > 1e-9 { 1.0 / stds[l] } else { 0.0 };
    }
    for l in 0..GRAIN_LEVELS - 1 {
        let denom = stds[l] * stds[l + 1];
        if denom > 1e-12 {
            let a = &samples[l * sample_count..(l + 1) * sample_count];
            let b = &samples[(l + 1) * sample_count..(l + 2) * sample_count];
            let cov = a
                .iter()
                .zip(b)
                .map(|(&va, &vb)| (va - means[l]) * (vb - means[l + 1]))
                .sum::<f64>()
                * inv_samples;
            rho[l] = (cov / denom).clamp(-0.95, 1.0);
        }
    }
    (scale, rho)
}

/// 规格第 26.3 节：连续物理矩形 `[x0, x0 + w] × [y0, y0 + h]`（纹元坐标，任意位置与跨周期宽度）的
/// 精确无大数相减 `i32` SAT 面积平均值（返回 Q14 整数单位）。
#[inline]
pub fn sat_rect_mean(sat: &[i32], plane_base: usize, x0: f64, y0: f64, w: f64, h: f64) -> f64 {
    let m = GRAIN_TILE_SIZE as f64;
    let x0_m = x0 - m * (x0 / m).floor();
    let y0_m = y0 - m * (y0 / m).floor();
    let x1_m = x0_m + w;
    let y1_m = y0_m + h;

    let i0 = x0_m.floor() as i32;
    let j0 = y0_m.floor() as i32;
    let fx0 = x0_m - f64::from(i0);
    let fy0 = y0_m - f64::from(j0);

    let i1 = x1_m.floor() as i32;
    let j1 = y1_m.floor() as i32;
    let fx1 = x1_m - f64::from(i1);
    let fy1 = y1_m - f64::from(j1);

    let a00 = sat_ext(sat, plane_base, i0, j0);
    let a10 = sat_ext(sat, plane_base, i0 + 1, j0);
    let a01 = sat_ext(sat, plane_base, i0, j0 + 1);
    let a11 = sat_ext(sat, plane_base, i0 + 1, j0 + 1);

    let b00 = sat_ext(sat, plane_base, i1, j0);
    let b10 = sat_ext(sat, plane_base, i1 + 1, j0);
    let b01 = sat_ext(sat, plane_base, i1, j0 + 1);
    let b11 = sat_ext(sat, plane_base, i1 + 1, j0 + 1);

    let c00 = sat_ext(sat, plane_base, i0, j1);
    let c10 = sat_ext(sat, plane_base, i0 + 1, j1);
    let c01 = sat_ext(sat, plane_base, i0, j1 + 1);
    let c11 = sat_ext(sat, plane_base, i0 + 1, j1 + 1);

    let d00 = sat_ext(sat, plane_base, i1, j1);
    let d10 = sat_ext(sat, plane_base, i1 + 1, j1);
    let d01 = sat_ext(sat, plane_base, i1, j1 + 1);
    let d11 = sat_ext(sat, plane_base, i1 + 1, j1 + 1);

    let int_box = d00 - c00 - b00 + a00;
    let col_r = (d10 - d00) - (b10 - b00);
    let col_l = (c10 - c00) - (a10 - a00);
    let row_b = (d01 - d00) - (c01 - c00);
    let row_t = (b01 - b00) - (a01 - a00);
    let q11 = d11 - d10 - d01 + d00;
    let q01 = c11 - c10 - c01 + c00;
    let q10 = b11 - b10 - b01 + b00;
    let q00 = a11 - a10 - a01 + a00;

    let sum = f64::from(int_box) + fx1 * f64::from(col_r) - fx0 * f64::from(col_l)
        + fy1 * f64::from(row_b)
        - fy0 * f64::from(row_t)
        + (fx1 * fy1) * f64::from(q11)
        - (fx0 * fy1) * f64::from(q01)
        - (fx1 * fy0) * f64::from(q10)
        + (fx0 * fy0) * f64::from(q00);
    sum / (w * h)
}

/// 像素物理矩形经单纯形顶点 3-着色互斥 `D4` 群正交旋转/镜像 + 随机整数平移后的轴对齐矩形起点 `(u0, v0)`。
/// 等边三角形晶格 `(vx, vy)` 按 `(vx + vy) mod 3` 3-着色（任一三角形 3 个顶点 `(i,j)`、`(i+1,j)`/`(i,j+1)`、
/// `(i+1,j+1)` 的坐标和依次相差 1，模 3 严格两两互异），保证同一三角形 3 个顶点的变换分属
/// `{0°, 180°}`、`{90°, 270°}` 与 `{4 种镜像}` 三个互斥陪集，彻底杜绝同向重影碰撞与交叉方差偏置。
#[inline]
fn simplex_vertex_rect(vx: i32, vy: i32, ch_hash: u32, rx: f64, ry: f64, pt: f64) -> (f64, f64) {
    let m = GRAIN_TILE_SIZE as f64;
    let h0 = lowbias32(
        (vx as u32)
            ^ lowbias32((vy as u32).wrapping_add(GRAIN_VERTEX_SALT))
            ^ ch_hash.wrapping_mul(GRAIN_CHANNEL_MUL),
    );
    let h1 = lowbias32(h0.wrapping_add(GRAIN_CRYSTAL_SALT));
    let color = (vx.wrapping_add(vy)).rem_euclid(3) as u32;
    let rot = match color {
        // 0° 或 180° 纯旋转（rot = 0 或 3）
        0 => {
            if (h0 & 1) == 0 {
                0u32
            } else {
                3u32
            }
        }
        // 90° 或 270° 纯旋转（rot = 5 或 6）
        1 => {
            if (h0 & 1) == 0 {
                5u32
            } else {
                6u32
            }
        }
        // 4 种奇校验镜像（rot = 1, 2, 4, 7）
        _ => [1u32, 2, 4, 7][(h0 & 3) as usize],
    };
    let ox = f64::from(h1 & 0xFF);
    let oy = f64::from((h1 >> 8) & 0xFF);

    let pt_mod = pt - m * (pt / m).floor();
    let ax = if (rot & 1) != 0 { m - rx - pt_mod } else { rx };
    let ay = if (rot & 2) != 0 { m - ry - pt_mod } else { ry };
    let (tx, ty) = if (rot & 4) != 0 { (ay, ax) } else { (ax, ay) };
    (tx + ox, ty + oy)
}

/// 规格第 26.4 节：3 层正三角形单纯形宏块（等边三角形边长 128 纹元 / 192 μm）在像素中心 `(xc, yc)` 处的
/// 3 个晶格顶点与方差守恒归一化权重（`Σ w_m^2 ≡ 1`）。
#[inline]
pub fn simplex_vertices(xc: f64, yc: f64) -> ([[i32; 2]; 3], [f64; 3]) {
    let sx = xc / GRAIN_SIMPLEX_SCALE;
    let sy = yc / GRAIN_SIMPLEX_SCALE;
    let skew = (sx + sy) * GRAIN_SIMPLEX_K1;
    let u = sx + skew;
    let v = sy + skew;
    let i = u.floor() as i32;
    let j = v.floor() as i32;
    let fx = u - f64::from(i);
    let fy = v - f64::from(j);

    let (verts, b) = if fx >= fy {
        (
            [[i, j], [i + 1, j], [i + 1, j + 1]],
            [1.0 - fx, fx - fy, fy],
        )
    } else {
        (
            [[i, j], [i, j + 1], [i + 1, j + 1]],
            [1.0 - fy, fy - fx, fx],
        )
    };
    let inv_norm = 1.0 / (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
    (verts, b.map(|w| w * inv_norm))
}

/// 整数起点 `(i0, j0) ∈ [0, 255]²` 上边长 `pt` 的精确无大数相减 `i32` SAT 面积均值（已乘 `scale`）。
/// 与 `grain_bake.wgsl` 的 `bake_level` 严格对应，避免重复 16 点角点查找。
#[inline]
pub fn sat_rect_mean_int_scaled(
    tiles: &GrainTileSet,
    ch: usize,
    l: usize,
    i0: i32,
    j0: i32,
    pt: f64,
) -> f64 {
    let plane_base = (ch * GRAIN_LEVELS + l) * GRAIN_TILE_PIXELS;
    let k = pt.floor() as i32;
    let fp = pt - f64::from(k);
    let i1 = i0 + k;
    let j1 = j0 + k;

    let a00 = if i0 == 0 || j0 == 0 {
        0
    } else {
        tiles.sat[plane_base + (((j0 - 1) as usize) << 8) + (i0 - 1) as usize]
    };
    let b00 = sat_ext(&tiles.sat, plane_base, i1, j0);
    let b10 = sat_ext(&tiles.sat, plane_base, i1 + 1, j0);
    let c00 = sat_ext(&tiles.sat, plane_base, i0, j1);
    let c01 = sat_ext(&tiles.sat, plane_base, i0, j1 + 1);
    let d00 = sat_ext(&tiles.sat, plane_base, i1, j1);
    let d10 = sat_ext(&tiles.sat, plane_base, i1 + 1, j1);
    let d01 = sat_ext(&tiles.sat, plane_base, i1, j1 + 1);
    let d11 = sat_ext(&tiles.sat, plane_base, i1 + 1, j1 + 1);

    let int_box = d00 - c00 - b00 + a00;
    let col_r = (d10 - d00) - (b10 - b00);
    let row_b = (d01 - d00) - (c01 - c00);
    let q11 = d11 - d10 - d01 + d00;

    let sum = f64::from(int_box)
        + fp * f64::from(col_r)
        + fp * f64::from(row_b)
        + (fp * fp) * f64::from(q11);
    tiles.scale[ch][l] * (sum / (pt * pt))
}

/// 规格第 26.4 节：按当前帧物理像素边长 `pt`（纹元）选择预烘焙网格步长（1 / 2 / 4，对应 256² / 128² / 64²）：
/// - `pt >= 48`（极粗尺度）：`step = 4`（64²，彩 0.75 MiB）；
/// - `12 ≤ pt < 48`（1536×960 交互拖动等，步长 3 μm）：`step = 2`（128²，彩 3 MiB）；
/// - `pt < 12`（2560×1600 补全、100% 审片与 45 MP 出图，步长 1.5 μm 满分辨率）：`step = 1`（256²，彩 12 MiB）。
///
/// 显存按 `R32Uint` × 每通道 16 层计（黑白为彩色的 1/3）。
#[inline]
pub fn grain_baked_step(pt: f64) -> usize {
    if pt >= 48.0 {
        4
    } else if pt >= 12.0 {
        2
    } else {
        1
    }
}

/// 规格第 26.4 节：烘焙值以 IEEE 754 binary16 存储，就近取偶舍入（与 `grain_bake.wgsl` 的 `round_to_f16` 对应）。
///
/// |x| ≥ 2⁻¹⁴ 时保留 11 位有效数字；更小的是半精度的非正规数，间距固定 2⁻²⁴。烘焙值是归一到单位 RMS 的
/// 残差，远小于半精度的上限 65504，不处理溢出。
pub fn round_to_f16(x: f64) -> f64 {
    const MIN_NORMAL: f64 = 6.103_515_625e-5; // 2⁻¹⁴
    let a = x.abs();
    debug_assert!(a <= 65_504.0, "烘焙值 {x} 超出半精度范围");
    let ulp = if a < MIN_NORMAL {
        MIN_NORMAL / 1024.0
    } else {
        // a 的二进制指数 e（a ∈ [2^e, 2^(e+1))），半精度在这一段的间距是 2^(e − 10)。
        let e = ((a.to_bits() >> 52) & 0x7ff) as i32 - 1023;
        2f64.powi(e - 10)
    };
    // 乘除 2 的整数次幂是精确的，误差只来自 round_ties_even 这一次舍入。
    (x / ulp).round_ties_even() * ulp
}

/// 格点 `(i0, j0)` 上存进预烘焙纹理的值：精确面积均值按半精度舍入（规格第 26.4 节）。
#[inline]
fn baked_value(tiles: &GrainTileSet, ch: usize, l: usize, i0: i32, j0: i32, pt: f64) -> f64 {
    round_to_f16(sat_rect_mean_int_scaled(tiles, ch, l, i0, j0, pt))
}

/// 在周期 `baked_size × baked_size` 已烘焙平面上按 SAT 纹元坐标 `(u0, v0)` 做双线性插值。
#[inline]
fn bilerp_plane(plane: &[f64], step: usize, u0: f64, v0: f64) -> f64 {
    let size = GRAIN_TILE_SIZE / step;
    let mask = size - 1;
    let inv_step = 1.0 / step as f64;
    let bu = u0 * inv_step;
    let bv = v0 * inv_step;
    let bu_fl = bu.floor();
    let bv_fl = bv.floor();
    let ix0 = (bu_fl as i32 as usize) & mask;
    let iy0 = (bv_fl as i32 as usize) & mask;
    let ix1 = (ix0 + 1) & mask;
    let iy1 = (iy0 + 1) & mask;
    let fx = bu - bu_fl;
    let fy = bv - bv_fl;
    let r0 = iy0 * size;
    let r1 = iy1 * size;
    let v00 = plane[r0 + ix0];
    let v10 = plane[r0 + ix1];
    let v01 = plane[r1 + ix0];
    let v11 = plane[r1 + ix1];
    (v00 * (1.0 - fx) + v10 * fx) * (1.0 - fy) + (v01 * (1.0 - fx) + v11 * fx) * fy
}

/// 不预分配整张平面时直接求 4 个 `step` 对齐整数格点双线性插值（与 `bilerp_plane` 逐位一致，供单点/小图探针）。
#[inline]
fn bilerp_int_sat_direct(
    tiles: &GrainTileSet,
    ch: usize,
    l: usize,
    u0: f64,
    v0: f64,
    pt: f64,
) -> f64 {
    let step = grain_baked_step(pt);
    let size = GRAIN_TILE_SIZE / step;
    let mask = size - 1;
    let inv_step = 1.0 / step as f64;
    let bu = u0 * inv_step;
    let bv = v0 * inv_step;
    let bu_fl = bu.floor();
    let bv_fl = bv.floor();
    let ix0 = (((bu_fl as i32 as usize) & mask) * step) as i32;
    let iy0 = (((bv_fl as i32 as usize) & mask) * step) as i32;
    let ix1 = (((((bu_fl as i32 as usize) & mask) + 1) & mask) * step) as i32;
    let iy1 = (((((bv_fl as i32 as usize) & mask) + 1) & mask) * step) as i32;
    let fx = bu - bu_fl;
    let fy = bv - bv_fl;
    let v00 = baked_value(tiles, ch, l, ix0, iy0, pt);
    let v10 = baked_value(tiles, ch, l, ix1, iy0, pt);
    let v01 = baked_value(tiles, ch, l, ix0, iy1, pt);
    let v11 = baked_value(tiles, ch, l, ix1, iy1, pt);
    (v00 * (1.0 - fx) + v10 * fx) * (1.0 - fy) + (v01 * (1.0 - fx) + v11 * fx) * fy
}

/// CPU 惰性按平面烘焙表：大图（如第三层 450 万像素灰块、UX-06 1024²）仅按需烘焙实际命中的 `(ch, l)` 平面，
/// 之后每像素仅做 4 次数组双线性读，数学结果与 `bilerp_int_sat_direct` 逐位一致。
struct LazyFootprintCache<'a> {
    tiles: &'a GrainTileSet,
    pt: f64,
    step: usize,
    planes: Vec<Option<Vec<f64>>>,
}

impl<'a> LazyFootprintCache<'a> {
    fn new(tiles: &'a GrainTileSet, pt: f64) -> Self {
        Self {
            tiles,
            pt,
            step: grain_baked_step(pt),
            planes: vec![None; tiles.channels * GRAIN_LEVELS],
        }
    }

    fn plane(&mut self, ch: usize, l: usize) -> (&[f64], usize) {
        let idx = ch * GRAIN_LEVELS + l;
        let step = self.step;
        let size = GRAIN_TILE_SIZE / step;
        if self.planes[idx].is_none() {
            let mut buf = vec![0.0f64; size * size];
            for y in 0..size {
                let row = y * size;
                let iy = (y * step) as i32;
                for x in 0..size {
                    buf[row + x] = baked_value(self.tiles, ch, l, (x * step) as i32, iy, self.pt);
                }
            }
            self.planes[idx] = Some(buf);
        }
        (self.planes[idx].as_deref().expect("刚刚构建"), step)
    }

    #[inline]
    fn sample_pair(&mut self, ch: usize, l0: usize, u0: f64, v0: f64, a0: f64, a1: f64) -> f64 {
        let q0 = if a0 != 0.0 {
            let (p, step) = self.plane(ch, l0);
            bilerp_plane(p, step, u0, v0)
        } else {
            0.0
        };
        let q1 = if a1 != 0.0 {
            let (p, step) = self.plane(ch, l0 + 1);
            bilerp_plane(p, step, u0, v0)
        } else {
            0.0
        };
        a0 * q0 + a1 * q1
    }
}

/// 规格第 26.4 节：在物理全局像素 `(gx, gy)` 处为单通道 `ch`（黑白传 0）采样 3 层 $D_4$ 单纯形无缝拼接
/// 与相邻密度层方差守恒插值后的无量纲透射率残差（48 μm 圆孔径 RMS 精确归一为 1.0）。
/// 三通道在每个单纯形顶点使用各自独立的 `ch_hash = tile_ch` 随机平移与 $D_4$ 旋转，避免有限周期瓦片间的
/// 零滞后样本交叉相关被锁死并引入视觉密度 RMS 偏置。
#[inline]
pub fn sample_channel_unit(
    tiles: &GrainTileSet,
    ch: usize,
    c: f64,
    c_max: f64,
    gx: u32,
    gy: u32,
    pt: f64,
) -> f64 {
    let tile_ch = if tiles.channels == 1 { 0 } else { ch };
    let ch_hash = tile_ch as u32;
    let m = GRAIN_TILE_SIZE as f64;
    let x0 = f64::from(gx) * pt;
    let y0 = f64::from(gy) * pt;
    let rx = x0 - m * (x0 / m).floor();
    let ry = y0 - m * (y0 / m).floor();

    let (verts, weights) = simplex_vertices(x0 + 0.5 * pt, y0 + 0.5 * pt);

    let last = (GRAIN_LEVELS - 1) as f64;
    let u = (c / c_max.max(1e-6)).clamp(0.0, 1.0) * last;
    let l0 = (u.floor() as usize).min(GRAIN_LEVELS - 2);
    let t = u - l0 as f64;
    let rho = tiles.rho[tile_ch][l0];
    let norm = ((1.0 - t) * (1.0 - t) + t * t + 2.0 * t * (1.0 - t) * rho)
        .max(1e-12)
        .sqrt();
    let a0 = (1.0 - t) / norm;
    let a1 = t / norm;

    let mut acc = 0.0;
    for m_idx in 0..3 {
        let w = weights[m_idx];
        if w <= 1e-6 {
            continue;
        }
        let [vx, vy] = verts[m_idx];
        let (u0, v0) = simplex_vertex_rect(vx, vy, ch_hash, rx, ry, pt);
        let q0 = if a0 != 0.0 {
            bilerp_int_sat_direct(tiles, tile_ch, l0, u0, v0, pt)
        } else {
            0.0
        };
        let q1 = if a1 != 0.0 {
            bilerp_int_sat_direct(tiles, tile_ch, l0 + 1, u0, v0, pt)
        } else {
            0.0
        };
        acc += w * (a0 * q0 + a1 * q1);
    }
    acc
}

/// 规格第 19.4 / 26.4 节：给定孔径、云径与像素物理边长时的解析单像素标准差倍率（供低密度 P0-5 包络定宽）。
pub fn pixel_gain(aperture_um: f64, cloud_diameter_um: f64, pixel_um: f64) -> f64 {
    let v48 = spatial::grain_aperture_variance(aperture_um, cloud_diameter_um);
    spatial::grain_covariance(cloud_diameter_um, pixel_um, 0) / v48.sqrt()
}

/// 规格第 26.4 节：对整幅或局部区域（起点 `origin`，整图尺寸 `full_size`）的染料量场 `c_dir` 施加
/// 物理毫米坐标晶体 / 染料云 SAT 颗粒（含 P0-5 低密度 $C^1$ 防偏置包络与 $-\log_{10}$ 透射率回转）。
#[allow(clippy::too_many_arguments)]
pub fn apply_grain_field(
    tile_cache: &GrainTileCache,
    granularity: &GranularityCurve,
    c_max: [f64; 3],
    mono: bool,
    grain_strength: f64,
    frame: Frame,
    full_size: Size,
    origin: [u32; 2],
    tile_size: Size,
    c_dir: &[[f64; 3]],
) -> Vec<[f64; 3]> {
    assert_eq!(c_dir.len() as u64, tile_size.pixels());
    if grain_strength <= 0.0 {
        return c_dir.to_vec();
    }
    let recipe = tile_cache.recipe();
    let tiles = tile_cache.tiles();
    let px_um = spatial::pixel_um(full_size, frame);
    let pt = px_um / recipe.texel_um;
    let gain = pixel_gain(
        granularity.aperture_um,
        granularity.cloud_diameter_um,
        px_um,
    );
    let ln10 = 10f64.ln();
    let w = tile_size.width as usize;
    let m = GRAIN_TILE_SIZE as f64;
    let last = (GRAIN_LEVELS - 1) as f64;
    let use_cache = tile_size.pixels() >= 32_768;
    let mut fp_cache = use_cache.then(|| LazyFootprintCache::new(tiles, pt));

    let mut out = Vec::with_capacity(c_dir.len());
    for y in 0..tile_size.height {
        let gy = origin[1] + y;
        let y0 = f64::from(gy) * pt;
        let ry = y0 - m * (y0 / m).floor();
        let yc = y0 + 0.5 * pt;
        for x in 0..tile_size.width {
            let gx = origin[0] + x;
            let x0 = f64::from(gx) * pt;
            let rx = x0 - m * (x0 / m).floor();
            let (verts, weights) = simplex_vertices(x0 + 0.5 * pt, yc);
            let c = c_dir[y as usize * w + x as usize];
            let sigma = granularity_lookup(granularity, c);

            let mut sample_unit = |ch: usize, c_val: f64, cmax_val: f64| -> f64 {
                let tile_ch = if tiles.channels == 1 { 0 } else { ch };
                let u = (c_val / cmax_val.max(1e-6)).clamp(0.0, 1.0) * last;
                let l0 = (u.floor() as usize).min(GRAIN_LEVELS - 2);
                let t = u - l0 as f64;
                let rho = tiles.rho[tile_ch][l0];
                let norm = ((1.0 - t) * (1.0 - t) + t * t + 2.0 * t * (1.0 - t) * rho)
                    .max(1e-12)
                    .sqrt();
                let a0 = (1.0 - t) / norm;
                let a1 = t / norm;
                let mut acc = 0.0;
                for m_idx in 0..3 {
                    let wm = weights[m_idx];
                    if wm <= 1e-6 {
                        continue;
                    }
                    let [vx, vy] = verts[m_idx];
                    let (u0, v0) = simplex_vertex_rect(vx, vy, tile_ch as u32, rx, ry, pt);
                    let pair = match &mut fp_cache {
                        Some(cache) => cache.sample_pair(tile_ch, l0, u0, v0, a0, a1),
                        None => {
                            let q0 = if a0 != 0.0 {
                                bilerp_int_sat_direct(tiles, tile_ch, l0, u0, v0, pt)
                            } else {
                                0.0
                            };
                            let q1 = if a1 != 0.0 {
                                bilerp_int_sat_direct(tiles, tile_ch, l0 + 1, u0, v0, pt)
                            } else {
                                0.0
                            };
                            a0 * q0 + a1 * q1
                        }
                    };
                    acc += wm * pair;
                }
                acc
            };

            if mono {
                let unit = sample_unit(0, c[0], c_max[0]);
                let s = grain_strength * sigma[0];
                let sigma_px = s * gain;
                let u = (c[0] / (3.0 * sigma_px).max(1e-12)).clamp(0.0, 1.0);
                let env = u * u * (3.0 - 2.0 * u);
                let delta_tau = ln10 * env * s * unit;
                let t = (1.0 + delta_tau).max(GRAIN_MIN_TRANSMITTANCE);
                let val = (c[0] - t.log10()).max(0.0);
                out.push([val; 3]);
            } else {
                let mut res = [0.0; 3];
                for k in 0..3 {
                    let unit = sample_unit(k, c[k], c_max[k]);
                    let s = grain_strength * sigma[k];
                    let sigma_px = s * gain;
                    let u = (c[k] / (3.0 * sigma_px).max(1e-12)).clamp(0.0, 1.0);
                    let env = u * u * (3.0 - 2.0 * u);
                    let delta_tau = ln10 * env * s * unit;
                    let t = (1.0 + delta_tau).max(GRAIN_MIN_TRANSMITTANCE);
                    res[k] = (c[k] - t.log10()).max(0.0);
                }
                out.push(res);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::film::FilmModel;
    use crate::film::tests::data;

    /// 规格第 26.4 节：烘焙值按 binary16 就近取偶舍入（正规数、恰在中点、非正规数、负数）。
    #[test]
    fn baked_values_round_to_f16_ties_even() {
        let p = |e: i32| 2f64.powi(e);
        assert_eq!(round_to_f16(1.0), 1.0);
        assert_eq!(round_to_f16(1.0 + p(-11)), 1.0, "中点取偶（尾数 0）");
        assert_eq!(
            round_to_f16(1.0 + 3.0 * p(-11)),
            1.0 + p(-9),
            "中点取偶（尾数 2）"
        );
        assert_eq!(round_to_f16(1.0 + 0.6 * p(-10)), 1.0 + p(-10));
        assert_eq!(round_to_f16(0.1), 0.099_975_585_937_5);
        assert_eq!(round_to_f16(-0.1), -0.099_975_585_937_5);
        assert_eq!(round_to_f16(65_504.0), 65_504.0);
        assert_eq!(round_to_f16(1.5 * p(-24)), p(-23), "非正规数中点取偶");
        assert_eq!(round_to_f16(0.5 * p(-24)), 0.0);
        assert_eq!(round_to_f16(p(-14) - p(-25)), p(-14), "进位到最小正规数");
        assert_eq!(round_to_f16(0.0), 0.0);
        // 任意值：结果再舍入不变，误差不超过半个间距（11 位有效数字）。
        for i in 0..20_000 {
            let x = (f64::from(i) * 0.618_033_988_7).fract() * 40.0 - 20.0;
            let r = round_to_f16(x);
            assert_eq!(round_to_f16(r), r);
            assert!((r - x).abs() <= x.abs().max(p(-14)) * p(-11), "{x} → {r}");
        }
    }

    /// 规格第 26.3 节：Q14 `i32` SAT 精确零均值（右下角严格为 0）、任意小数/跨周期矩形积分
    /// 与直接逐纹元积分严格一致（零累加漂移），以及 48 μm 圆孔径标定精度。
    #[test]
    fn sat_zero_mean_and_exact_area_integration() {
        let model = data::default_pair();
        let tiles = model.grain.tiles();
        assert_eq!(tiles.channels, 3);

        // 1. 每通道每层右下角严格等于整数 0（精确零均值）。
        for ch in 0..3 {
            for l in 0..GRAIN_LEVELS {
                let base = (ch * GRAIN_LEVELS + l) * GRAIN_TILE_PIXELS;
                assert_eq!(
                    tiles.sat[base + GRAIN_TILE_PIXELS - 1],
                    0,
                    "ch={ch} l={l} 右下角应严格为 0"
                );
                assert!(tiles.scale[ch][l] > 0.0 && tiles.scale[ch][l].is_finite());
                if l + 1 < GRAIN_LEVELS {
                    // 相邻层级共享单调递增激活的同一批晶体，48 μm 孔径下恒正相关（趾部拐点可低至 ~0.35，中高密度 > 0.8）。
                    assert!(
                        tiles.rho[ch][l] > 0.1 && tiles.rho[ch][l] <= 1.0,
                        "相邻共享晶体层级应正相关：ch={ch} l={l} rho={}",
                        tiles.rho[ch][l]
                    );
                }
            }
        }

        // 2. 还原 ch=1, l=8 的原始整数瓦片 q(x, y)，与 sat_rect_mean 在各类矩形上直接对比。
        let base = (GRAIN_LEVELS + 8) * GRAIN_TILE_PIXELS;
        let mut q = vec![0i32; GRAIN_TILE_PIXELS];
        for y in 0..GRAIN_TILE_SIZE {
            for x in 0..GRAIN_TILE_SIZE {
                let s11 = sat_ext(&tiles.sat, base, x as i32 + 1, y as i32 + 1);
                let s01 = sat_ext(&tiles.sat, base, x as i32, y as i32 + 1);
                let s10 = sat_ext(&tiles.sat, base, x as i32 + 1, y as i32);
                let s00 = sat_ext(&tiles.sat, base, x as i32, y as i32);
                q[y * GRAIN_TILE_SIZE + x] = s11 - s01 - s10 + s00;
            }
        }
        assert_eq!(q.iter().map(|&v| i64::from(v)).sum::<i64>(), 0);

        let brute_rect_mean = |x0: f64, y0: f64, w: f64, h: f64| -> f64 {
            let x1 = x0 + w;
            let y1 = y0 + h;
            let ix0 = x0.floor() as i32;
            let ix1 = x1.ceil() as i32;
            let iy0 = y0.floor() as i32;
            let iy1 = y1.ceil() as i32;
            let mut sum = 0.0;
            for iy in iy0..iy1 {
                let oy = (f64::from(iy + 1).min(y1) - f64::from(iy).max(y0)).max(0.0);
                if oy == 0.0 {
                    continue;
                }
                let wy = iy.rem_euclid(GRAIN_TILE_SIZE as i32) as usize;
                for ix in ix0..ix1 {
                    let ox = (f64::from(ix + 1).min(x1) - f64::from(ix).max(x0)).max(0.0);
                    if ox == 0.0 {
                        continue;
                    }
                    let wx = ix.rem_euclid(GRAIN_TILE_SIZE as i32) as usize;
                    sum += ox * oy * f64::from(q[wy * GRAIN_TILE_SIZE + wx]);
                }
            }
            sum / (w * h)
        };

        // 覆盖：单纹元内部、跨单边、普通像素、跨 256 周期边界、跨多个周期、负坐标。
        for (x0, y0, w, h) in [
            (10.2, 20.3, 0.4, 0.5),
            (10.7, 20.8, 0.6, 0.7),
            (15.3, 40.6, 4.39, 4.39),
            (254.2, 253.7, 14.06, 14.06),
            (-12.4, 250.1, 23.4375, 23.4375),
            (100.3, 50.9, 312.5, 280.2),
        ] {
            let got = sat_rect_mean(&tiles.sat, base, x0, y0, w, h);
            let want = brute_rect_mean(x0, y0, w, h);
            let err = (got - want).abs();
            assert!(
                err < 1e-9,
                "矩形 ({x0}, {y0}, {w}, {h})：SAT={got} 对暴力={want}，差={err:.3e}"
            );
        }
    }

    /// 规格第 26.4 节：3 层 D4 单纯形拼接对物理全局坐标的绝对确定性（分块与整幅逐位一致），
    /// 且覆盖全部 6 个 Frame 枚举（7 种物理画幅）。
    #[test]
    fn simplex_grain_depends_only_on_global_coordinates_across_all_frames() {
        let model = data::default_pair();
        let full = Size::new(64, 48);
        let c_full = vec![[0.85, 0.67, 0.89]; full.pixels() as usize];
        let tile_origin = [17u32, 9u32];
        let tile_size = Size::new(21, 19);
        let c_tile = vec![[0.85, 0.67, 0.89]; tile_size.pixels() as usize];

        for frame in Frame::ALL {
            let whole = apply_grain_field(
                &model.grain,
                &model.granularity,
                model.c_max,
                model.mono,
                1.0,
                frame,
                full,
                [0, 0],
                full,
                &c_full,
            );
            let part = apply_grain_field(
                &model.grain,
                &model.granularity,
                model.c_max,
                model.mono,
                1.0,
                frame,
                full,
                tile_origin,
                tile_size,
                &c_tile,
            );
            for y in 0..tile_size.height as usize {
                for x in 0..tile_size.width as usize {
                    assert_eq!(
                        part[y * tile_size.width as usize + x],
                        whole[(y + tile_origin[1] as usize) * full.width as usize
                            + x
                            + tile_origin[0] as usize],
                        "画幅 {} 分块与整幅不一致",
                        frame.id()
                    );
                }
            }
        }

        // 核验 3-着色公式 `(vx + vy) mod 3`：任一单纯形三角形 3 个顶点颜色严格两两互异（0/1/2 各占其一），
        // 保证 3 个 D4 旋转/镜像陪集严格互斥，杜绝同向重影碰撞。
        for iy in -20..=20 {
            for ix in -20..=20 {
                let (verts, _) = simplex_vertices(f64::from(ix) * 73.1, f64::from(iy) * 61.7);
                let mut seen = [false; 3];
                for [vx, vy] in verts {
                    let c = (vx + vy).rem_euclid(3) as usize;
                    seen[c] = true;
                }
                assert_eq!(
                    seen,
                    [true, true, true],
                    "三角形顶点 {verts:?} 未满足 3-着色两两互异"
                );
            }
        }
    }

    /// 规格第 26.5 节（UX-06 跨尺度一致性）：全分辨率渲染均匀灰块（含 Super 16 与半格）后按
    /// 2×/4×/8× 面积平均缩小，与直接在缩小分辨率下渲染对比：均值差 ≤ 0.002，标准差相对差 ≤ 4%（验收 10%）。
    #[test]
    fn ux06_tile_grain_downscale_consistency() {
        const N: u32 = 1024;
        const MAX_STD_REL: f64 = 0.04;
        const MAX_MEAN_DIFF: f64 = 0.002;
        let model = data::default_pair();
        let base_c = [0.85, 0.67, 0.89];
        let stats = |values: &[f64]| {
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
            (mean, var.sqrt())
        };
        let render = |size: u32, frame: Frame, full_long_edge: u32| -> Vec<f64> {
            let full = Size::new(full_long_edge, full_long_edge);
            let tile = Size::new(size, size);
            let input = vec![base_c; tile.pixels() as usize];
            apply_grain_field(
                &model.grain,
                &model.granularity,
                model.c_max,
                false,
                1.0,
                frame,
                full,
                [0, 0],
                tile,
                &input,
            )
            .into_iter()
            .map(|c| c[1])
            .collect()
        };

        let mut worst = [0.0f64; 2];
        for (frame, long_edge) in [
            (Frame::Super16, 8192u32),
            (Frame::Super16, 6000),
            (Frame::Half, 8192),
            (Frame::F135, 8192),
            (Frame::F135, 6000),
            (Frame::F6x6, 8192),
        ] {
            let full = render(N, frame, long_edge);
            let p_full = spatial::pixel_um(Size::new(long_edge, 1), frame);
            for m in [2u32, 4, 8] {
                let small = N / m;
                let mut down = vec![0.0; (small * small) as usize];
                for (i, &v) in full.iter().enumerate() {
                    let (x, y) = (i as u32 % N, i as u32 / N);
                    down[(y / m * small + x / m) as usize] += v / f64::from(m * m);
                }
                let (mean_a, std_a) = stats(&down);
                let direct = render(N, frame, long_edge / m);
                let (mean_b, std_b) = stats(&direct);
                let mean_diff = (mean_a - mean_b).abs();
                let std_rel = (std_a / std_b - 1.0).abs();
                eprintln!(
                    "Phase 4A UX-06（{}，{p_full:.2} → {:.2} μm，{m}×）：均值差 {mean_diff:.5}（≤ {MAX_MEAN_DIFF}），标准差 {std_a:.5} 对 {std_b:.5}，差 {:+.2}%（≤ {:.0}%）",
                    frame.id(),
                    p_full * f64::from(m),
                    100.0 * (std_a / std_b - 1.0),
                    100.0 * MAX_STD_REL,
                );
                worst[0] = worst[0].max(mean_diff);
                worst[1] = worst[1].max(std_rel);
            }
        }
        assert!(
            worst[0] <= MAX_MEAN_DIFF && worst[1] <= MAX_STD_REL,
            "UX-06 超限：{worst:?}"
        );
    }

    /// 黑白负片单通道银粒瓦片：仅生成 1 通道（4.25 MiB）、三通道输出严格 R = G = B 逐位一致；
    /// 反转片高光 c = 0 严格零颗粒。
    #[test]
    fn bw_mono_zero_chroma_and_reversal_highlight_clean() {
        let bw_model = data::tri_x_rc_model();
        assert_eq!(bw_model.grain.recipe().channels, 1);
        assert_eq!(bw_model.grain.recipe().sat_buffer_bytes(), 4_456_448);
        let size = Size::new(64, 64);
        let bw_out = apply_grain_field(
            &bw_model.grain,
            &bw_model.granularity,
            bw_model.c_max,
            true,
            1.0,
            Frame::F135,
            Size::new(2560, 1600),
            [0, 0],
            size,
            &vec![[0.9; 3]; size.pixels() as usize],
        );
        for c in &bw_out {
            assert_eq!(c[0], c[1]);
            assert_eq!(c[1], c[2]);
        }

        let rev_model = FilmModel::build_reversal(data::velvia50()).unwrap();
        assert_eq!(rev_model.grain.recipe().channels, 3);
        assert_eq!(rev_model.grain.recipe().sat_buffer_bytes(), 13_369_344);
        let rev_zero = apply_grain_field(
            &rev_model.grain,
            &rev_model.granularity,
            rev_model.c_max,
            false,
            1.0,
            Frame::F135,
            Size::new(2560, 1600),
            [0, 0],
            size,
            &vec![[0.0; 3]; size.pixels() as usize],
        );
        for c in &rev_zero {
            assert_eq!(*c, [0.0; 3], "反转片高光 c=0 必须严格零颗粒");
        }
    }

    /// 规格第 26.5 节（防周期平铺与莫尔干涉永久回归门禁）：在大面积均匀灰阶（含最严苛的黑白单通道
    /// 高密度天空与彩负中灰，覆盖预览 1700 px 与 2560 px 尺度）上验证：
    /// 1) 2D 长程自相关（半径 5..=80 px）最大绝对值 ≤ 0.12（彻底杜绝周期壁纸重复）；
    /// 2) 2D Hann 窗 FFT 功率谱同半径环带（r ∈ [6, 128)）峰均比 ≤ 16.0×（杜绝布拉格衍射尖峰）。
    #[test]
    fn no_periodic_tiling_or_moire_in_uniform_sky() {
        const W: usize = 384;
        const H: usize = 384;
        const FFT_N: usize = 256;
        const MAX_LONG_CORR: f64 = 0.12;
        const MAX_RADIAL_PEAK_RATIO: f64 = 16.0;

        fn fft1d(re: &mut [f64], im: &mut [f64]) {
            let n = re.len();
            let mut j = 0usize;
            for i in 1..n {
                let mut bit = n >> 1;
                while (j & bit) != 0 {
                    j ^= bit;
                    bit >>= 1;
                }
                j ^= bit;
                if i < j {
                    re.swap(i, j);
                    im.swap(i, j);
                }
            }
            let mut len = 2usize;
            while len <= n {
                let ang = -2.0 * std::f64::consts::PI / len as f64;
                let (wlen_r, wlen_i) = (ang.cos(), ang.sin());
                let half = len >> 1;
                for i in (0..n).step_by(len) {
                    let (mut wr, mut wi) = (1.0, 0.0);
                    for k in 0..half {
                        let u_r = re[i + k];
                        let u_i = im[i + k];
                        let v_r = re[i + k + half] * wr - im[i + k + half] * wi;
                        let v_i = re[i + k + half] * wi + im[i + k + half] * wr;
                        re[i + k] = u_r + v_r;
                        im[i + k] = u_i + v_i;
                        re[i + k + half] = u_r - v_r;
                        im[i + k + half] = u_i - v_i;
                        let nwr = wr * wlen_r - wi * wlen_i;
                        wi = wr * wlen_i + wi * wlen_r;
                        wr = nwr;
                    }
                }
                len <<= 1;
            }
        }

        let check_case = |label: &str,
                          cache: &GrainTileCache,
                          gran: &GranularityCurve,
                          c_max: [f64; 3],
                          mono: bool,
                          base_c: [f64; 3],
                          full_long: u32| {
            let tile = Size::new(W as u32, H as u32);
            let input = vec![base_c; W * H];
            let out = apply_grain_field(
                cache,
                gran,
                c_max,
                mono,
                1.0,
                Frame::F135,
                Size::new(full_long, full_long * 2 / 3),
                [0, 0],
                tile,
                &input,
            );
            let vals: Vec<f64> = out.iter().map(|c| c[1]).collect();
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            let centered: Vec<f64> = vals.iter().map(|&v| v - mean).collect();
            let var = centered.iter().map(|&v| v * v).sum::<f64>() / centered.len() as f64;
            assert!(var > 1e-10, "{label} 颗粒方差过小");

            // 1. 2D 长程自相关：覆盖 5..=80 px 全平面滞后（包含 18/31/36/54/62/72 px 等一切潜在瓦片谐波）。
            let (sx0, sy0, sw, sh) = (84usize, 84usize, W - 168, H - 168);
            let mut max_corr = 0.0f64;
            let mut worst_lag = (0i32, 0i32);
            for dy in 0..=80i32 {
                for dx in -80..=80i32 {
                    if dx * dx + dy * dy < 25 {
                        continue;
                    }
                    let mut acc = 0.0;
                    let mut n = 0usize;
                    for y in (sy0..sy0 + sh).step_by(3) {
                        let r1 = &centered[y * W..(y + 1) * W];
                        let y2 = (y as i32 + dy) as usize;
                        let r2 = &centered[y2 * W..(y2 + 1) * W];
                        for x in (sx0..sx0 + sw).step_by(3) {
                            let x2 = (x as i32 + dx) as usize;
                            acc += r1[x] * r2[x2];
                            n += 1;
                        }
                    }
                    let c = (acc / (n as f64 * var)).abs();
                    if c > max_corr {
                        max_corr = c;
                        worst_lag = (dx, dy);
                    }
                }
            }

            // 2. 2D Hann 窗 FFT 功率谱峰值比（检测布拉格衍射尖峰）。
            let hann: Vec<f64> = (0..FFT_N)
                .map(|i| {
                    0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (FFT_N - 1) as f64).cos())
                })
                .collect();
            let ox = (W - FFT_N) / 2;
            let oy = (H - FFT_N) / 2;
            let mut re = vec![0.0; FFT_N * FFT_N];
            let mut im = vec![0.0; FFT_N * FFT_N];
            for y in 0..FFT_N {
                for x in 0..FFT_N {
                    re[y * FFT_N + x] = centered[(oy + y) * W + (ox + x)] * hann[x] * hann[y];
                }
                fft1d(
                    &mut re[y * FFT_N..(y + 1) * FFT_N],
                    &mut im[y * FFT_N..(y + 1) * FFT_N],
                );
            }
            let mut col_r = vec![0.0; FFT_N];
            let mut col_i = vec![0.0; FFT_N];
            for x in 0..FFT_N {
                for y in 0..FFT_N {
                    col_r[y] = re[y * FFT_N + x];
                    col_i[y] = im[y * FFT_N + x];
                }
                fft1d(&mut col_r, &mut col_i);
                for y in 0..FFT_N {
                    re[y * FFT_N + x] = col_r[y];
                    im[y * FFT_N + x] = col_i[y];
                }
            }
            // 2. 2D Hann 窗 FFT 同半径环带峰均比（剔除物理低通/像素 sinc 衰减斜率，专门精准抓取布拉格衍射尖峰）。
            let max_r = FFT_N / 2;
            let mut ring_sum = vec![0.0f64; max_r + 1];
            let mut ring_cnt = vec![0usize; max_r + 1];
            let mut ring_max = vec![0.0f64; max_r + 1];
            let mut ring_best_k = vec![(0i32, 0i32); max_r + 1];
            for ky in 0..FFT_N {
                let sy = if ky <= FFT_N / 2 {
                    ky as i32
                } else {
                    ky as i32 - FFT_N as i32
                };
                for kx in 0..FFT_N {
                    let sx = if kx <= FFT_N / 2 {
                        kx as i32
                    } else {
                        kx as i32 - FFT_N as i32
                    };
                    let r = ((sx * sx + sy * sy) as f64).sqrt().round() as usize;
                    if r < 6 || r >= max_r {
                        continue;
                    }
                    let idx = ky * FFT_N + kx;
                    let p = re[idx] * re[idx] + im[idx] * im[idx];
                    ring_sum[r] += p;
                    ring_cnt[r] += 1;
                    if p > ring_max[r] {
                        ring_max[r] = p;
                        ring_best_k[r] = (sx, sy);
                    }
                }
            }
            let mut fft_ratio = 0.0f64;
            let mut worst_k = (0i32, 0i32);
            for r in 6..max_r {
                if ring_cnt[r] >= 32 && ring_sum[r] > 0.0 {
                    let avg = ring_sum[r] / ring_cnt[r] as f64;
                    let ratio = ring_max[r] / avg;
                    if ratio > fft_ratio {
                        fft_ratio = ratio;
                        worst_k = ring_best_k[r];
                    }
                }
            }
            eprintln!(
                "Phase 4A 防周期平铺门禁（{label}，full={full_long}px）：max_long_|corr|={max_corr:.4} @ {worst_lag:?}（≤ {MAX_LONG_CORR}），2D FFT 环带峰均比={fft_ratio:.2}× @ k={worst_k:?}（≤ {MAX_RADIAL_PEAK_RATIO}×）"
            );
            assert!(
                max_corr <= MAX_LONG_CORR,
                "{label} 检出长程周期重复：|corr|={max_corr:.4} @ {worst_lag:?} > {MAX_LONG_CORR}"
            );
            assert!(
                fft_ratio <= MAX_RADIAL_PEAK_RATIO,
                "{label} 检出 2D FFT 布拉格尖峰：环带峰均比={fft_ratio:.2}× @ k={worst_k:?} > {MAX_RADIAL_PEAK_RATIO}×"
            );
        };

        let bw = data::tri_x_rc_model();
        let sky_c = [bw.c_max[0] * 0.82; 3];
        check_case(
            "Tri-X 400 黑白亮天空",
            &bw.grain,
            &bw.granularity,
            bw.c_max,
            true,
            sky_c,
            1700,
        );
        check_case(
            "Tri-X 400 黑白亮天空",
            &bw.grain,
            &bw.granularity,
            bw.c_max,
            true,
            sky_c,
            2560,
        );

        let color = data::default_pair();
        check_case(
            "Portra 400 彩负中灰",
            &color.grain,
            &color.granularity,
            color.c_max,
            false,
            [0.85, 0.67, 0.89],
            1700,
        );
    }
}
