//! RAW 降噪的 f64 CPU 参考实现。
//!
//! 这是规格（`docs/specs/raw-denoise.md`）的可执行版本，GPU 版本的对错以它为准。
//! 这里只求清楚、精确，不求快；每个函数对应规格里的一节，名字也一样。

use std::f64::consts::PI;
use std::sync::LazyLock;

use super::noise_table::{NOISE_POWER_BAYER, NOISE_POWER_XTRANS};
use super::{CfaKind, RawNoise};

/// 规格 3.1：开方前加的 c₀，和去马赛克用同一个域。
pub const SQRT_OFFSET: f64 = 1.0 / 256.0;
/// 规格 3.2：金字塔层数。
pub const LEVELS: usize = 4;
/// 规格 3.2：下采样的平滑核（横竖各一次）。
pub const SMOOTHING: [f64; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
/// 规格 3.3：DCT 块的边长。
pub const BLOCK: usize = 8;
/// 规格 3.3：块的步长，每个像素落在 (BLOCK / STEP)² = 4 块里。
pub const STEP: usize = 4;
/// 规格 3.3：Y、Co、Cg 的阈值，单位是噪声标准差。
pub const THRESHOLD: [f64; 3] = [2.7, 3.0, 3.0];
/// 规格 3.3：Y、Co、Cg 里阈值以下的系数去掉多少：亮度去一半，彩色全去。
pub const REMOVED: [f64; 3] = [0.5, 1.0, 1.0];
/// 规格 3.5：写回的最大码值。
pub const CODE_MAX: f64 = 65535.0;

/// 噪声表的形状：`[层][Y、Co、Cg][v · 8 + u]`，u 是横向频率，v 是纵向频率（规格 3.4）。
pub type NoisePower = [[[f32; BLOCK * BLOCK]; 3]; LEVELS];

/// 一层图像，每个像素是 (Y, Co, Cg)，按行优先。
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f64; 3]>,
}

impl Field {
    /// 逐像素填。
    pub fn from_fn(width: usize, height: usize, f: impl Fn(usize, usize) -> [f64; 3]) -> Self {
        let pixels = (0..width * height)
            .map(|i| f(i % width, i / width))
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }

    /// 取像素，出界的坐标按规格 3.2 镜像。
    fn at(&self, x: isize, y: isize) -> [f64; 3] {
        self.pixels[mirror(y, self.height) * self.width + mirror(x, self.width)]
    }
}

impl CfaKind {
    /// 规格 3.4：红蓝、绿两种采样率的倒数 (r_RB, r_G)。
    pub fn inverse_rates(self) -> [f64; 2] {
        match self {
            CfaKind::Bayer => [4.0, 2.0],
            CfaKind::XTrans => [36.0 / 8.0, 36.0 / 20.0],
        }
    }

    /// 规格 3.4：这种 CFA 的噪声表 R²。
    pub fn noise_power(self) -> &'static NoisePower {
        match self {
            CfaKind::Bayer => &NOISE_POWER_BAYER,
            CfaKind::XTrans => &NOISE_POWER_XTRANS,
        }
    }
}

/// 规格 3.1：白平衡后的线性值 → 开方域。
pub fn encode_sqrt(x: f64) -> f64 {
    (x + SQRT_OFFSET).sqrt()
}

/// 规格 3.1：开方域的 (R, G, B) → (Y, Co, Cg)。
pub fn to_opponent([r, g, b]: [f64; 3]) -> [f64; 3] {
    [0.25 * r + 0.5 * g + 0.25 * b, r - b, g - 0.5 * (r + b)]
}

/// 规格 3.1：(Y, Co, Cg) → 开方域的 (R, G, B)，[`to_opponent`] 的逆。
pub fn from_opponent([y, co, cg]: [f64; 3]) -> [f64; 3] {
    [
        y - 0.5 * cg + 0.5 * co,
        y + 0.5 * cg,
        y - 0.5 * cg - 0.5 * co,
    ]
}

/// 规格 3.1：原图码值 → 最细层 g₀。
pub fn decode(codes: &[[u16; 4]], width: usize, height: usize, camera_white: [f64; 3]) -> Field {
    assert_eq!(codes.len(), width * height, "像素数和尺寸不符");
    Field::from_fn(width, height, |x, y| {
        let code = codes[y * width + x];
        let alpha = f64::from(code[3].max(1));
        to_opponent(std::array::from_fn(|k| {
            encode_sqrt(f64::from(code[k]) / (alpha * camera_white[k]))
        }))
    })
}

/// 规格 3.2：边界镜像（不重复边上的像素）；图比核还小时夹住。
pub fn mirror(q: isize, n: usize) -> usize {
    let last = n as isize - 1;
    let q = q.abs();
    let q = if q > last { 2 * last - q } else { q };
    q.clamp(0, last) as usize
}

/// 规格 3.2：平滑后隔点取样，尺寸减半（向上取整）。
pub fn downsample(fine: &Field) -> Field {
    Field::from_fn(fine.width.div_ceil(2), fine.height.div_ceil(2), |x, y| {
        let mut sum = [0.0; 3];
        for (dy, ky) in SMOOTHING.iter().enumerate() {
            for (dx, kx) in SMOOTHING.iter().enumerate() {
                let p = fine.at(
                    2 * x as isize + dx as isize - 2,
                    2 * y as isize + dy as isize - 2,
                );
                for k in 0..3 {
                    sum[k] += kx * ky * p[k];
                }
            }
        }
        sum
    })
}

/// 规格 3.2：双线性放大到 `width × height`。细层像素 p 对应粗层坐标 p / 2，出界的夹住。
pub fn upsample(coarse: &Field, width: usize, height: usize) -> Field {
    let at = |x: usize, y: usize| {
        coarse.pixels[y.min(coarse.height - 1) * coarse.width + x.min(coarse.width - 1)]
    };
    Field::from_fn(width, height, |x, y| {
        let (x0, y0) = (x / 2, y / 2);
        let (x1, y1) = (x0 + x % 2, y0 + y % 2);
        let corners = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
        std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f64>() / 4.0)
    })
}

/// 规格 3.3：8 点正交 DCT-II 的基，第 k 个频率在第 x 点的值。
pub fn dct_basis(k: usize, x: usize) -> f64 {
    let scale: f64 = if k == 0 { 1.0 / 8.0 } else { 2.0 / 8.0 };
    scale.sqrt() * ((2 * x + 1) as f64 * k as f64 * PI / 16.0).cos()
}

/// [`dct_basis`] 的全部值，`[k][x]`。
static BASIS: LazyLock<[[f64; BLOCK]; BLOCK]> =
    LazyLock::new(|| std::array::from_fn(|k| std::array::from_fn(|x| dct_basis(k, x))));

/// 规格 3.3：8×8 正交 DCT。`block[y · 8 + x]` → `[v · 8 + u]`。
pub fn dct(block: &[f64; 64]) -> [f64; 64] {
    let basis = &*BASIS;
    separable(block, |frequency, position| basis[frequency][position])
}

/// 规格 3.3：[`dct`] 的逆。
pub fn inverse_dct(coefficients: &[f64; 64]) -> [f64; 64] {
    let basis = &*BASIS;
    separable(coefficients, |position, frequency| {
        basis[frequency][position]
    })
}

/// 先横后竖各做一次 8 点变换，`weight(出, 入)`。
fn separable(input: &[f64; 64], weight: impl Fn(usize, usize) -> f64) -> [f64; 64] {
    let rows: [f64; 64] = std::array::from_fn(|i| {
        (0..8)
            .map(|x| weight(i % 8, x) * input[i / 8 * 8 + x])
            .sum()
    });
    std::array::from_fn(|i| (0..8).map(|y| weight(i / 8, y) * rows[y * 8 + i % 8]).sum())
}

/// 规格 3.4：传感器噪声换到白平衡后的开方域，`mu` 是开方域的 (R, G, B)，返回三个通道的方差 v。
pub fn sqrt_variance(noise: &RawNoise, mu: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| {
        let white = noise.camera_white[k];
        let square = mu[k].max(0.0).powi(2);
        let variance = noise.a * white * (square - SQRT_OFFSET).max(0.0) + noise.b;
        variance / (4.0 * white * white * square.max(SQRT_OFFSET))
    })
}

/// 规格 3.4：三个通道的方差 v → Y、Co、Cg 的低频噪声功率 N。
pub fn noise_density(cfa: CfaKind, [v_r, v_g, v_b]: [f64; 3]) -> [f64; 3] {
    let [rate_rb, rate_g] = cfa.inverse_rates();
    let red_blue = rate_rb * (v_r + v_b);
    let green = rate_g * v_g;
    [
        red_blue / 16.0 + green / 4.0,
        red_blue,
        green + red_blue / 4.0,
    ]
}

/// 一层收缩的结果。
pub struct Shrunk {
    /// 规格 3.3 的 o_l。
    pub field: Field,
    /// 规格 3.5 的 e：每个像素被去掉的亮度能量（4 块平均，不含直流）。
    pub removed_luma: Vec<f64>,
}

/// 规格 3.3：一层的收缩 S_l。
pub fn shrink(input: &Field, level: usize, noise: &RawNoise) -> Shrunk {
    let (width, height) = (input.width, input.height);
    let power = &noise.cfa.noise_power()[level];
    let per_pixel = (BLOCK / STEP).pow(2) as f64;
    let mut sum = vec![[0.0; 3]; width * height];
    let mut removed_luma = vec![0.0; width * height];
    let margin = (BLOCK - STEP) as isize;
    for top in (-margin..height as isize).step_by(STEP) {
        for left in (-margin..width as isize).step_by(STEP) {
            let mut coefficients: [[f64; 64]; 3] = std::array::from_fn(|k| {
                dct(&std::array::from_fn(|i| {
                    input.at(left + (i % 8) as isize, top + (i / 8) as isize)[k]
                }))
            });
            // 直流 / 8 是块均值。
            let mean = from_opponent(std::array::from_fn(|k| coefficients[k][0] / 8.0));
            let density = noise_density(noise.cfa, sqrt_variance(noise, mean));
            let mut removed = 0.0;
            for k in 0..3 {
                for i in 1..64 {
                    let c = coefficients[k][i];
                    let deviation = (density[k] * f64::from(power[k][i])).sqrt();
                    if c.abs() <= THRESHOLD[k] * deviation {
                        let kept = c * (1.0 - REMOVED[k]);
                        coefficients[k][i] = kept;
                        if k == 0 {
                            removed += (c * c - kept * kept) / 64.0;
                        }
                    }
                }
            }
            let block = coefficients.map(|c| inverse_dct(&c));
            for (i, removed) in [removed / per_pixel; 64].into_iter().enumerate() {
                let (x, y) = (left + (i % 8) as isize, top + (i / 8) as isize);
                if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
                    continue;
                }
                let at = y as usize * width + x as usize;
                for k in 0..3 {
                    sum[at][k] += block[k][i] / per_pixel;
                }
                removed_luma[at] += removed;
            }
        }
    }
    Shrunk {
        field: Field {
            width,
            height,
            pixels: sum,
        },
        removed_luma,
    }
}

/// 规格 3.5：κ，噪声全在阈值以下时，亮度每个像素去掉的能量和 N_Y 的比。
pub fn removal_ratio(cfa: CfaKind) -> f64 {
    let sum: f64 = cfa.noise_power()[0][0][1..]
        .iter()
        .map(|&power| f64::from(power))
        .sum();
    (1.0 - (1.0 - REMOVED[0]).powi(2)) * sum / 64.0
}

/// 规格 3.5：还原成白平衡后的线性值，补回开方域求平均丢掉的光量。
pub fn restore(noise: &RawNoise, opponent: [f64; 3], removed_luma: f64) -> [f64; 3] {
    let sqrt = from_opponent(opponent).map(|v| v.max(0.0));
    let variance = sqrt_variance(noise, sqrt);
    let density = noise_density(noise.cfa, variance)[0];
    let gain = removed_luma / (removal_ratio(noise.cfa) * density);
    std::array::from_fn(|k| sqrt[k] * sqrt[k] - SQRT_OFFSET + gain * variance[k])
}

/// 各层的中间结果，逐级对比用。
pub struct Trace {
    /// g₀…g₃（规格 3.2）。
    pub levels: Vec<Field>,
    /// D₀…D₃（规格 3.2）。
    pub changes: Vec<Field>,
    /// 还原后的白平衡线性值（规格 3.5，取整之前）。
    pub restored: Vec<[f64; 3]>,
}

/// 规格第 3 节整条流程。
pub fn trace(codes: &[[u16; 4]], width: usize, height: usize, noise: &RawNoise) -> Trace {
    let mut levels = vec![decode(codes, width, height, noise.camera_white)];
    for level in 1..LEVELS {
        levels.push(downsample(&levels[level - 1]));
    }
    let mut changes: Vec<Field> = Vec::new();
    let mut restored = Vec::new();
    for level in (0..LEVELS).rev() {
        let g = &levels[level];
        let mut input = g.clone();
        if let Some(coarser) = changes.last() {
            let change = upsample(coarser, g.width, g.height);
            for (p, d) in input.pixels.iter_mut().zip(&change.pixels) {
                for k in 0..3 {
                    p[k] += d[k];
                }
            }
        }
        let shrunk = shrink(&input, level, noise);
        if level == 0 {
            restored = shrunk
                .field
                .pixels
                .iter()
                .zip(&shrunk.removed_luma)
                .map(|(&opponent, &removed)| restore(noise, opponent, removed))
                .collect();
        }
        let mut change = shrunk.field;
        for (o, g) in change.pixels.iter_mut().zip(&g.pixels) {
            for k in 0..3 {
                o[k] -= g[k];
            }
        }
        changes.push(change);
    }
    changes.reverse();
    Trace {
        levels,
        changes,
        restored,
    }
}

/// 规格 3.5：写回码值。乘 A · w，四舍五入，夹到 0–65535；A 不变。
pub fn encode_code(code: [u16; 4], restored: [f64; 3], camera_white: [f64; 3]) -> [u16; 4] {
    let alpha = f64::from(code[3].max(1));
    let value = |k: usize| {
        (restored[k] * camera_white[k] * alpha)
            .round()
            .clamp(0.0, CODE_MAX) as u16
    };
    [value(0), value(1), value(2), code[3]]
}

/// 整幅降噪：码值进，码值出。
pub fn denoise(codes: &[[u16; 4]], width: usize, height: usize, noise: &RawNoise) -> Vec<[u16; 4]> {
    trace(codes, width, height, noise)
        .restored
        .iter()
        .zip(codes)
        .map(|(&restored, &code)| encode_code(code, restored, noise.camera_white))
        .collect()
}
