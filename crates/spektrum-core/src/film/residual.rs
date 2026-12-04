//! 光谱重建的统计校正（L1 的后半，`docs/specs/film-model.md` 第 4.6 节，D-45）：和胶片无关的对数残差
//! 光谱场。
//!
//! [`jh`] 的光谱只由颜色决定：平滑、在 [0, 1] 里、颜色对，但和同色的真实材料比有系统偏差，胶片红层
//! 看得到的 650 nm 以后常常少算（规格第 4.3 节）。这里用实测反射率（仓库的 `data/reconstruction/`：
//! USGS splib07a 1588 条 + NIST 皮肤 100 人）学一个“对数残差随色度变化”的场，建曝光表时作用到每个
//! 节点的 JH 光谱上。一份场所有胶片共用，黑白的五张滤镜表、富士第 4 青感层也一样用它。
//!
//! - 色度 p = (R/Σ − 1/3, G/Σ − 1/3)，工作空间线性 RGB，Σ = R + G + B（[`chromaticity`]），中灰是原点。
//! - 特征 φ(p) = (x, y, x², xy, y², 1 − e^(−|p|/d₀))，d₀ = [`SOFT_ANCHOR`]（[`features`]）：二次式不带
//!   常数项，再加一项软锚定。中灰处所有特征严格为 0，灰阶不变；离开中灰一点就能有常数偏移。
//! - 场 ĝ(p, λ) = w(p) · Σ_k φ_k(p) β_k(λ)。w 在训练色度的凸包里是 1，凸包外按距离线性降到 0，
//!   距离 [`FADE_DISTANCE`] 处为 0（[`ResidualField::log_residual`]）。
//! - 天光颜色带（[`sky_mask`]，2026-12-05 加）：实际作用的是 ĝ′ = (1 − s(p)) · ĝ。s 在天光的色度方向、
//!   彩度不高的地方是 1（不校正，用 JH 光谱本身），离开这一带按方向、彩度线性降到 0。场把天光、天光照的阴影
//!   当成了蓝色材料，照颜料在 650 nm 以后回升的样子给红层加曝光，蓝天印出来往品红偏 10–18°；这里在 RGB
//!   分不开天空和蓝颜料的地方让天空赢（规格 4.6 第 6 步）。
//! - 校正（[`ResidualField::correct`]）：f′ = f · e^ĝ′；再把 f′ 在 D65 下的 XYZ 拉回 f 的，裁到 [0, 1]；
//!   拉回、裁剪交替 [`PASSES`] 轮。节点的颜色不变，只换同色异谱的形状。
//! - 系数 β（6 × 81 个）和凸包顶点离线拟合后作为数据放进仓库：`residual_field.bin`，f64 小端，先是 β
//!   （按特征、波长的顺序），再是凸包顶点 (x, y)（逆时针）。重新拟合要显式运行（同金样图）：
//!   `cargo test -p spektrum-core --release --lib -- --ignored update_residual_field`。平时的测试
//!   `residual_field_matches_training_data` 从训练数据重新拟合，核对仓库里的系数没走样。
//! - 拟合（[`fit`]，只在测试里编译）：每条训练光谱按它在 D65 下的颜色走 L1（色域映射、归一），
//!   取 α₀ 切片上的对数残差，加权岭回归，皮肤占总权重的 [`fit::SKIN_SHARE`]。

use std::sync::OnceLock;

use super::jh::{self, Colorimetry, SIZE};
use super::linear::solve3;
use super::spectral::{COUNT, Spectrum};

/// 特征个数：二次式 5 项加软锚定 1 项。
pub const FEATURES: usize = 6;
/// 软锚定的色度距离 d₀（规格 4.6）。
pub const SOFT_ANCHOR: f64 = 0.03;
/// 训练色度的凸包外，到这个色度距离时场淡出为 0。
pub const FADE_DISTANCE: f64 = 0.2;
/// 拉回颜色、裁到 [0, 1] 交替的轮数（裁剪会再动一点颜色）：两轮时色域边上的节点颜色还差 ΔE76 0.013，
/// 三轮 5 × 10⁻⁵（规格 4.6）。
pub const PASSES: usize = 3;
/// 拉回颜色时的权重下限（反射率单位）：W = diag(max(f, 10⁻⁶))。
const RESTORE_FLOOR: f64 = 1e-6;

/// 天光颜色带的方向范围（度，色度 p 的 atan2(y, x)，0–360）：瑞利家族 (1 − α) + α(λ/550)^−n
/// （n 1–4、α 0.3–1）的色度方向在 199.03°–209.06° 之间，取整到 0.1°（规格 4.6 第 6 步）。
/// 测试 `sky_band_covers_rayleigh_family` 重算核对。范围里方向因子是 1。
pub const SKY_DIRECTION: [f64; 2] = [199.0, 209.1];
/// 往青一侧（方向角小于 [`SKY_DIRECTION`] 的下限）的斜坡：夹角 ≤ 15° 时方向因子是 1，22° 起是 0。
/// 实拍蓝天多往青散（165–195°），所以青一侧放宽；CIE 224 第 68 块（青，夹角 23.3°）不能碰。
pub const SKY_CYAN_RAMP: [f64; 2] = [15.0, 22.0];
/// 往品红一侧的斜坡：≤ 10° 是 1，16° 起是 0。8000 K 冷光下的灰卡在品红一侧 9.5°（218.6°），要全盖住；
/// CIE 224 第 80 块（紫，夹角 17.9°）不能碰。
pub const SKY_MAGENTA_RAMP: [f64; 2] = [10.0, 16.0];
/// 彩度段（|p|）：≤ 0.19 时彩度因子是 1，0.22 起是 0。53 张实拍样张蓝天像素的 |p| 99% 分位是 0.196；
/// CIE 224 第 76、78 块（C\* 44 的饱和蓝，|p| 0.222、0.223）要保住校正。
pub const SKY_CHROMA_RAMP: [f64; 2] = [0.19, 0.22];

static FIELD_BYTES: &[u8] = include_bytes!("residual_field.bin");

/// 对数残差光谱场：每个特征一条系数光谱，加上训练色度的凸包。
#[derive(Clone, Debug, PartialEq)]
pub struct ResidualField {
    /// `beta[k]` 是第 k 个特征（[`features`] 的顺序）的系数光谱。
    pub beta: [Spectrum; FEATURES],
    /// 训练光谱色度（[`chromaticity`]）的凸包，逆时针。
    pub hull: Vec<[f64; 2]>,
}

/// 工作空间颜色的色度，以中灰为原点：(R/Σ − 1/3, G/Σ − 1/3)。写成 ((2R − G − B)/3Σ, (2G − R − B)/3Σ)，
/// 三个分量相等时严格是 0。
pub fn chromaticity(rgb: [f64; 3]) -> [f64; 2] {
    let [r, g, b] = rgb;
    let sum = 3.0 * (r + g + b);
    [(2.0 * r - g - b) / sum, (2.0 * g - r - b) / sum]
}

/// 规格 4.6 的特征 φ(p) = (x, y, x², xy, y², 1 − e^(−|p|/d₀))。
pub fn features(p: [f64; 2]) -> [f64; FEATURES] {
    let [x, y] = p;
    let d = (x * x + y * y).sqrt();
    [x, y, x * x, x * y, y * y, -(-d / SOFT_ANCHOR).exp_m1()]
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// 点 `q` 到凸多边形 `hull`（逆时针）的距离；在多边形里（含边上）是 0。
pub fn hull_distance(hull: &[[f64; 2]], q: [f64; 2]) -> f64 {
    let n = hull.len();
    if (0..n).all(|i| cross(hull[i], hull[(i + 1) % n], q) >= 0.0) {
        return 0.0;
    }
    (0..n)
        .map(|i| {
            let (a, b) = (hull[i], hull[(i + 1) % n]);
            let ab = [b[0] - a[0], b[1] - a[1]];
            let t = (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1])
                / (ab[0] * ab[0] + ab[1] * ab[1]))
                .clamp(0.0, 1.0);
            let (dx, dy) = (q[0] - a[0] - t * ab[0], q[1] - a[1] - t * ab[1]);
            (dx * dx + dy * dy).sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

/// x ≤ `ramp[0]` 时是 1，x ≥ `ramp[1]` 时是 0，中间线性。
fn ramp(x: f64, ramp: [f64; 2]) -> f64 {
    let [a, b] = ramp;
    if x <= a {
        1.0
    } else if x >= b {
        0.0
    } else {
        (b - x) / (b - a)
    }
}

/// 天光颜色带 s(p) ∈ [0, 1]（规格 4.6 第 6 步）：方向因子 × 彩度因子。方向因子看 p 的方向角到
/// [`SKY_DIRECTION`] 的夹角，在青、品红两侧各按 [`SKY_CYAN_RAMP`]、[`SKY_MAGENTA_RAMP`] 降到 0（夹角取两侧
/// 里小的那个）；彩度因子按 |p| 照 [`SKY_CHROMA_RAMP`] 降到 0。中灰（p = 0）是 0。
pub fn sky_mask(p: [f64; 2]) -> f64 {
    let r = p[0].hypot(p[1]);
    if r == 0.0 {
        return 0.0;
    }
    let angle = p[1].atan2(p[0]).to_degrees().rem_euclid(360.0);
    let [lo, hi] = SKY_DIRECTION;
    let direction = if (lo..=hi).contains(&angle) {
        1.0
    } else {
        let cyan = (lo - angle).rem_euclid(360.0);
        let magenta = (angle - hi).rem_euclid(360.0);
        if cyan <= magenta {
            ramp(cyan, SKY_CYAN_RAMP)
        } else {
            ramp(magenta, SKY_MAGENTA_RAMP)
        }
    };
    direction * ramp(r, SKY_CHROMA_RAMP)
}

fn dot(a: &Spectrum, b: &Spectrum) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// 把 `f` 在 D65 下的 XYZ 拉回 `target`：δ = W Aᵀ (A W Aᵀ)⁻¹ (target − A f)，A 的三行是 `xyz`
/// （[`Colorimetry::weights`]），W = diag(max(f, 10⁻⁶))。在所有让颜色正好等于 `target` 的改动里，
/// 它使 Σ δ² / w 最小：暗的波段少动，不容易变负。
fn restore(xyz: &[Spectrum; 3], f: &Spectrum, target: [f64; 3]) -> Spectrum {
    let w = f.map(|v| v.max(RESTORE_FLOOR));
    let d: [f64; 3] = std::array::from_fn(|k| target[k] - dot(&xyz[k], f));
    let m: [[f64; 3]; 3] = std::array::from_fn(|r| {
        std::array::from_fn(|c| (0..COUNT).map(|i| xyz[r][i] * w[i] * xyz[c][i]).sum())
    });
    let Some(c) = solve3(m, d) else {
        return *f;
    };
    std::array::from_fn(|i| f[i] + w[i] * (xyz[0][i] * c[0] + xyz[1][i] * c[1] + xyz[2][i] * c[2]))
}

impl ResidualField {
    /// 由 `residual_field.bin` 的字节读出；字节数对不上（β 之后不是 3 个以上的顶点）时 `None`。
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (chunks, rest) = bytes.as_chunks::<8>();
        if !rest.is_empty() {
            return None;
        }
        let values: Vec<f64> = chunks.iter().map(|c| f64::from_le_bytes(*c)).collect();
        let hull_values = values.len().checked_sub(FEATURES * COUNT)?;
        if hull_values < 6 || hull_values % 2 != 0 {
            return None;
        }
        Some(Self {
            beta: std::array::from_fn(|k| std::array::from_fn(|i| values[k * COUNT + i])),
            hull: values[FEATURES * COUNT..].as_chunks::<2>().0.to_vec(),
        })
    }

    /// 写成 `residual_field.bin` 的字节（[`Self::from_bytes`] 的逆）。
    pub fn to_bytes(&self) -> Vec<u8> {
        self.beta
            .iter()
            .flatten()
            .chain(self.hull.iter().flatten())
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// 凸包外淡出的权重 w(p)：凸包里是 1，到凸包的距离为 [`FADE_DISTANCE`] 时降到 0。
    pub fn weight(&self, p: [f64; 2]) -> f64 {
        (1.0 - hull_distance(&self.hull, p) / FADE_DISTANCE).clamp(0.0, 1.0)
    }

    /// 色度 `p` 处的对数残差 ĝ（含淡出）。
    pub fn log_residual(&self, p: [f64; 2]) -> Spectrum {
        let w = self.weight(p);
        if w == 0.0 {
            return [0.0; COUNT];
        }
        let phi = features(p).map(|v| w * v);
        std::array::from_fn(|i| (0..FEATURES).map(|k| phi[k] * self.beta[k][i]).sum())
    }

    /// 实际作用的对数残差 ĝ′ = (1 − s(p)) · ĝ（s 是天光颜色带 [`sky_mask`]）。
    pub fn applied_log_residual(&self, p: [f64; 2]) -> Spectrum {
        let keep = 1.0 - sky_mask(p);
        if keep == 0.0 {
            return [0.0; COUNT];
        }
        self.log_residual(p).map(|v| keep * v)
    }

    /// 规格 4.6：色度 `p` 的节点光谱 `base` 校正后的光谱（用 [`Self::applied_log_residual`]）。`xyz` 是
    /// D65 下求 XYZ 的三条权重（[`Colorimetry::weights`]）。ĝ′ 处处为 0 时（中灰、远在凸包外、天光颜色带
    /// 全关的地方）原样返回。
    pub fn correct(&self, xyz: &[Spectrum; 3], base: &Spectrum, p: [f64; 2]) -> Spectrum {
        let g = self.applied_log_residual(p);
        if g.iter().all(|&v| v == 0.0) {
            return *base;
        }
        let target: [f64; 3] = std::array::from_fn(|k| dot(&xyz[k], base));
        let mut f: Spectrum = std::array::from_fn(|i| base[i] * g[i].exp());
        for _ in 0..PASSES {
            f = restore(xyz, &f, target);
            f = f.map(|v| v.clamp(0.0, 1.0));
        }
        f
    }
}

/// 仓库里的场（`residual_field.bin`）。
pub fn field() -> &'static ResidualField {
    static FIELD: OnceLock<ResidualField> = OnceLock::new();
    FIELD.get_or_init(|| {
        ResidualField::from_bytes(FIELD_BYTES)
            .expect("residual_field.bin 的大小不对，重新生成：见 film/residual.rs 开头")
    })
}

/// 节点下标 `j`（[`jh::node_index`] 的顺序）的 (分表, a, b)。
pub const fn node_coordinates(j: usize) -> (usize, usize, usize) {
    (j / (SIZE * SIZE), j % SIZE, (j / SIZE) % SIZE)
}

/// 用场 `field` 校正全部 3 × 65² 个节点的 JH 光谱（不缓存；平时用 [`node_reflectances`]）。
pub fn correct_nodes(field: &ResidualField) -> Vec<Spectrum> {
    let colorimetry = Colorimetry::new();
    jh::reflectances()
        .iter()
        .enumerate()
        .map(|(j, base)| {
            let (table, a, b) = node_coordinates(j);
            field.correct(
                colorimetry.weights(),
                base,
                chromaticity(jh::node_color(table, a, b)),
            )
        })
        .collect()
}

/// 全部 3 × 65² 个节点校正后的反射率光谱，曝光表用它（规格第 4.4、4.6 节）。和胶片无关，全局只算一次。
pub fn node_reflectances() -> &'static [Spectrum] {
    static NODES: OnceLock<Vec<Spectrum>> = OnceLock::new();
    NODES.get_or_init(|| correct_nodes(field()))
}

/// 拟合（规格 4.6，只在测试里编译）。
#[cfg(test)]
pub mod fit {
    use super::{COUNT, Colorimetry, FEATURES, ResidualField, SIZE, Spectrum, chromaticity, cross};
    use super::{features, jh};
    use crate::film::reference::{gamut_map, normalize};
    use crate::film::spectral::lambda;
    use crate::input_transform::reference::{mat_inv, mat_vec};

    /// 皮肤（NIST 100 人）占总权重的比例（2026-12-03 项目所有者定，D-45）；其余每条等权。
    pub const SKIN_SHARE: f64 = 0.2;
    /// 岭回归的 λ：权重归一到平均 1 以后，加在 XᵀWX 的对角上。
    pub const RIDGE: f64 = 1e-6;
    /// 对数残差的下限：ln max(·, 10⁻⁵)（α₀ 切片上的反射率单位，切片上的中灰是 0.1）。
    pub const LOG_FLOOR: f64 = 1e-5;

    /// 一条训练光谱。
    pub struct Sample {
        pub id: String,
        /// NIST 的皮肤（`category` 是 `skin`）。
        pub skin: bool,
        pub reflectance: Spectrum,
    }

    /// 读 `data/reconstruction/training.csv`：表头 `id,source,category,instrument,380,…,780`。
    pub fn parse(text: &str) -> Vec<Sample> {
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().expect("表头").split(',').collect();
        assert_eq!(header.len(), 4 + COUNT, "表头的列数");
        for (i, name) in header[4..].iter().enumerate() {
            assert_eq!(name.parse::<f64>().ok(), Some(lambda(i)), "第 {i} 个波长");
        }
        lines
            .filter(|line| !line.is_empty())
            .map(|line| {
                let fields: Vec<&str> = line.split(',').collect();
                assert_eq!(fields.len(), 4 + COUNT, "{}", fields[0]);
                Sample {
                    id: fields[0].to_owned(),
                    skin: fields[2] == "skin",
                    reflectance: std::array::from_fn(|i| {
                        fields[4 + i].parse().expect("反射率是数")
                    }),
                }
            })
            .collect()
    }

    /// 一条光谱的色度和 α₀ 切片上的对数残差 ln(ρ/s) − ln f_eff。光谱按它在 D65 下的颜色走 L1：色域映射、
    /// 归一出 (s, i, u, v)；f_eff 是所在格子 4 个节点 JH 光谱的双线性混合，格子和权重同
    /// `reference::exposure_lookup4`，就是曝光表实际给出的光谱。`to_rgb` 是 XYZ → 工作空间 RGB。
    pub fn residual(
        colorimetry: &Colorimetry,
        to_rgb: &[[f64; 3]; 3],
        reflectance: &Spectrum,
    ) -> ([f64; 2], Spectrum) {
        let rgb = mat_vec(to_rgb, colorimetry.xyz(reflectance));
        let mapped = gamut_map(rgb).expect("训练光谱都不是黑");
        let n = normalize(mapped).expect("训练光谱都不是黑");
        let base = jh::reflectances();
        let last = (SIZE - 1) as f64;
        let (ga, gb) = ((n.u * last).clamp(0.0, last), (n.v * last).clamp(0.0, last));
        let (a, b) = (
            (ga.floor() as usize).min(SIZE - 2),
            (gb.floor() as usize).min(SIZE - 2),
        );
        let (fa, fb) = (ga - a as f64, gb - b as f64);
        let cell = [
            (jh::node_index(n.table, a, b), (1.0 - fa) * (1.0 - fb)),
            (jh::node_index(n.table, a + 1, b), fa * (1.0 - fb)),
            (jh::node_index(n.table, a, b + 1), (1.0 - fa) * fb),
            (jh::node_index(n.table, a + 1, b + 1), fa * fb),
        ];
        let g = std::array::from_fn(|i| {
            let f_eff: f64 = cell.iter().map(|&(j, w)| w * base[j][i]).sum();
            (reflectance[i] / n.scale).max(LOG_FLOOR).ln() - f_eff.max(LOG_FLOOR).ln()
        });
        (chromaticity(mapped), g)
    }

    /// 每条训练光谱的权重，归一到平均 1：皮肤合起来占 [`SKIN_SHARE`]，其余合起来占 1 − SKIN_SHARE。
    pub fn weights(samples: &[Sample]) -> Vec<f64> {
        let skin = samples.iter().filter(|s| s.skin).count();
        let others = samples.len() - skin;
        assert!(skin > 0 && others > 0, "皮肤和其他材料都要有");
        let raw: Vec<f64> = samples
            .iter()
            .map(|s| {
                if s.skin {
                    SKIN_SHARE / skin as f64
                } else {
                    (1.0 - SKIN_SHARE) / others as f64
                }
            })
            .collect();
        let mean = raw.iter().sum::<f64>() / raw.len() as f64;
        raw.iter().map(|w| w / mean).collect()
    }

    /// 规格 4.6：加权岭回归 (XᵀWX + λI) B = XᵀWY 解出 β（X 的行是特征，Y 的行是对数残差），凸包取全部
    /// 训练光谱的色度。
    pub fn fit(samples: &[Sample]) -> ResidualField {
        let colorimetry = Colorimetry::new();
        let to_rgb = mat_inv(&colorimetry.rgb_to_xyz);
        let rows: Vec<([f64; 2], Spectrum)> = samples
            .iter()
            .map(|s| residual(&colorimetry, &to_rgb, &s.reflectance))
            .collect();
        let mut normal = [[0.0; FEATURES]; FEATURES];
        let mut rhs = [[0.0; COUNT]; FEATURES];
        for ((p, g), w) in rows.iter().zip(weights(samples)) {
            let phi = features(*p);
            for r in 0..FEATURES {
                for c in 0..FEATURES {
                    normal[r][c] += w * phi[r] * phi[c];
                }
                for i in 0..COUNT {
                    rhs[r][i] += w * phi[r] * g[i];
                }
            }
        }
        for (r, row) in normal.iter_mut().enumerate() {
            row[r] += RIDGE;
        }
        ResidualField {
            beta: solve(normal, rhs),
            hull: convex_hull(rows.iter().map(|(p, _)| *p).collect()),
        }
    }

    /// 高斯–若尔当消元（部分选主元），一次解 81 个右端。
    fn solve(
        mut a: [[f64; FEATURES]; FEATURES],
        mut b: [Spectrum; FEATURES],
    ) -> [Spectrum; FEATURES] {
        for col in 0..FEATURES {
            let pivot = (col..FEATURES)
                .max_by(|&p, &q| a[p][col].abs().total_cmp(&a[q][col].abs()))
                .expect("非空");
            a.swap(col, pivot);
            b.swap(col, pivot);
            for row in 0..FEATURES {
                if row == col {
                    continue;
                }
                let factor = a[row][col] / a[col][col];
                for k in col..FEATURES {
                    a[row][k] -= factor * a[col][k];
                }
                for i in 0..COUNT {
                    b[row][i] -= factor * b[col][i];
                }
            }
        }
        std::array::from_fn(|r| b[r].map(|v| v / a[r][r]))
    }

    /// 凸包（Andrew 单调链），逆时针，不含共线的点。
    pub fn convex_hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
        points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        let mut lower: Vec<[f64; 2]> = Vec::new();
        for &q in &points {
            while lower.len() >= 2
                && cross(lower[lower.len() - 2], lower[lower.len() - 1], q) <= 0.0
            {
                lower.pop();
            }
            lower.push(q);
        }
        let mut upper: Vec<[f64; 2]> = Vec::new();
        for &q in points.iter().rev() {
            while upper.len() >= 2
                && cross(upper[upper.len() - 2], upper[upper.len() - 1], q) <= 0.0
            {
                upper.pop();
            }
            upper.push(q);
        }
        lower.pop();
        upper.pop();
        lower.extend(upper);
        lower
    }
}
