//! 去马赛克（`docs/specs/demosaic.md`，D-20 补充二、补充三）：
//! - 2×2 拜耳阵列：绿按方向 LMMSE（Zhang & Wu 2005），红、蓝按绿引导残差插值（Kiku 等 2013、Monno 等 2017，
//!   引导滤波 He 等 2013）；
//! - 6×6 富士 X-Trans 阵列（[`xtrans`]）：同源平方根白平衡域，4 方向同色归一化梯度融合绿 + 绿引导残差插值红/蓝；
//!
//! 均在白平衡后的平方根域里算，量到的采样逐位原样保留，按行带并行且与跨 Worker 分带逐位相同。

pub(crate) mod xtrans;

use rayon::prelude::*;

use crate::RawError;
use crate::planes::Planes;

/// 单平面去马赛克支持的滤色阵列图案（相对有效区原点）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CfaPattern {
    /// 2×2 拜耳阵列（平面号 0 红、1 绿、2 蓝）。
    Bayer([[u8; 2]; 2]),
    /// 6×6 富士 X-Trans 阵列（平面号 0 红、1 绿、2 蓝）。
    XTrans([[u8; 6]; 6]),
}

/// 图太小没有意义（和换算法以前的限制一样）。
const MIN_SIZE: usize = 8;

/// 规格 1：平方根域的偏移 a。
pub(crate) const OFFSET: f32 = 1.0 / 256.0;
/// 规格 3：低通的 σ 和半宽（论文第 6 节：σ 约 2，L = 4）。
pub(crate) const LOWPASS_SIGMA: f64 = 2.0;
const L: usize = 4;
/// 规格 4：引导滤波的半宽和 ε。
const GUIDE: usize = 2;
pub(crate) const GUIDE_EPSILON: f32 = 1e-3;
/// 分母里防止 0 / 0 的小数（两个方差都是 0 的平坦处）。
pub(crate) const TINY: f32 = 1e-12;

/// 一个输出像素最远看多少行、列：绿 2（方向插值）+ 4（低通）+ 4（窗），红、蓝再加引导滤波 2 + 2、残差 1。
const MARGIN: usize = 16;
/// 分带时每带上下各要多给的输入行（规格第 5 节）：去马赛克的依赖范围是 15 行，留 16 行（偶数，CFA 相位不变）。
pub const DEMOSAIC_HALO: usize = MARGIN;
/// 一带的行数。
const BAND: usize = 64;

/// 单平面的 CFA 图（2×2 拜耳或 6×6 X-Trans）→ R、G、B 三个平面。`pattern` 是相对有效区原点的图案，
/// `trim` 是 OpcodeList2 的 TrimBounds 裁掉的左、上边：图案跟着移。`white` 是相机白（白平衡后的三个通道
/// 除以它），只用来算，输出仍是没有白平衡的值。
pub(crate) fn demosaic(
    image: Planes,
    pattern: CfaPattern,
    trim: [usize; 2],
    white: [f32; 3],
) -> Result<Planes, RawError> {
    match pattern {
        CfaPattern::Bayer(bayer) => demosaic_bayer(image, bayer, trim, white),
        CfaPattern::XTrans(xtrans_pat) => xtrans::demosaic(image, xtrans_pat, trim, white),
    }
}

/// 单平面的 2×2 拜耳图 → R、G、B 三个平面。
fn demosaic_bayer(
    image: Planes,
    pattern: [[u8; 2]; 2],
    trim: [usize; 2],
    white: [f32; 3],
) -> Result<Planes, RawError> {
    debug_assert_eq!(image.planes, 1);
    let (width, height) = (image.width, image.height);
    if width < MIN_SIZE || height < MIN_SIZE {
        return Err(RawError::Malformed(format!(
            "有效区只有 {width}×{height}，太小"
        )));
    }
    let cfa = BayerCfa::new(pattern, trim);
    let mut output = Planes::new(width, height, 3);
    output
        .data
        .par_chunks_mut(width * 3 * BAND)
        .enumerate()
        .for_each(|(index, rows)| {
            Band::new(&image, cfa, white, index * BAND, rows.len() / (width * 3)).run(rows);
        });
    Ok(output)
}

/// 已叠加 `trim` 偏移的滤色阵列（供缩略图按块合并与测试通用查询颜色）。
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cfa {
    Bayer(BayerCfa),
    XTrans(xtrans::XTransCfa),
}

impl Cfa {
    pub(crate) fn new(pattern: CfaPattern, trim: [usize; 2]) -> Self {
        match pattern {
            CfaPattern::Bayer(bayer) => Self::Bayer(BayerCfa::new(bayer, trim)),
            CfaPattern::XTrans(pat) => Self::XTrans(xtrans::XTransCfa::new(pat, trim)),
        }
    }

    /// 第 `y` 行第 `x` 列的颜色（0 红、1 绿、2 蓝）。
    #[inline]
    pub(crate) fn color(self, y: usize, x: usize) -> usize {
        match self {
            Self::Bayer(cfa) => cfa.color(y, x),
            Self::XTrans(cfa) => cfa.color(y, x),
        }
    }

    /// 滤色阵列的重复周期（拜耳 2，X-Trans 6）。
    #[inline]
    pub(crate) fn period(self) -> usize {
        match self {
            Self::Bayer(_) => 2,
            Self::XTrans(_) => 6,
        }
    }
}

/// 2×2 的拜耳图案：红在哪一行、哪一列（余数）。蓝在对角，其余是绿。
#[derive(Clone, Copy, Debug)]
pub(crate) struct BayerCfa {
    red: [usize; 2],
}

impl BayerCfa {
    pub(crate) fn new(pattern: [[u8; 2]; 2], trim: [usize; 2]) -> Self {
        let at = |row: usize, col: usize| pattern[(row + trim[1]) % 2][(col + trim[0]) % 2];
        let red = (0..4)
            .map(|i| [i / 2, i % 2])
            .find(|&[row, col]| at(row, col) == 0)
            .expect("图案里有红（读标签时查过）");
        Self { red }
    }

    /// 第 `y` 行第 `x` 列的颜色（0 红、1 绿、2 蓝）。
    pub(crate) fn color(self, y: usize, x: usize) -> usize {
        match (y % 2 == self.red[0], x % 2 == self.red[1]) {
            (true, true) => 0,
            (false, false) => 2,
            _ => 1,
        }
    }
}

/// 规格 1：白平衡后的值 → 平方根域。负数（黑电平以下的噪声）沿 0 处的切线延拓，不裁。
pub(crate) fn forward(y: f32) -> f32 {
    let root = OFFSET.sqrt();
    if y >= 0.0 {
        (y + OFFSET).sqrt()
    } else {
        root + y / (2.0 * root)
    }
}

/// [`forward`] 的逆。
pub(crate) fn inverse(z: f32) -> f32 {
    let root = OFFSET.sqrt();
    if z >= root {
        z * z - OFFSET
    } else {
        2.0 * root * (z - root)
    }
}

/// 图外的行、列：按边上的像素镜像（不重复边上那个），CFA 的相位不变。
pub(crate) fn mirror(index: isize, length: usize) -> usize {
    let period = 2 * (length as isize - 1);
    let i = index.rem_euclid(period);
    (if i < length as isize { i } else { period - i }) as usize
}

/// 低通的 9 个权重（归一）。
fn lowpass() -> [f32; 2 * L + 1] {
    let raw: [f64; 2 * L + 1] = std::array::from_fn(|i| {
        let d = i as f64 - L as f64;
        (-d * d / (2.0 * LOWPASS_SIGMA * LOWPASS_SIGMA)).exp()
    });
    let sum: f64 = raw.iter().sum();
    raw.map(|v| (v / sum) as f32)
}

/// 带的工作区：上下各多 [`MARGIN`] 行、左右各多 [`MARGIN`] 列，图外镜像。
struct Band<'a> {
    image: &'a Planes,
    cfa: BayerCfa,
    white: [f32; 3],
    /// 带的第一行和行数（原图坐标）。
    top: usize,
    rows: usize,
    /// 工作区的行数、列数。
    h: usize,
    w: usize,
}

impl<'a> Band<'a> {
    fn new(image: &'a Planes, cfa: BayerCfa, white: [f32; 3], top: usize, rows: usize) -> Self {
        Self {
            image,
            cfa,
            white,
            top,
            rows,
            h: rows + 2 * MARGIN,
            w: image.width + 2 * MARGIN,
        }
    }

    /// 工作区第 `y` 行第 `x` 列的颜色。MARGIN 是偶数，列的相位和原图一样。
    fn color(&self, y: usize, x: usize) -> usize {
        self.cfa.color(self.top + y, x)
    }

    fn plane(&self) -> Vec<f32> {
        vec![0.0; self.h * self.w]
    }

    /// 平方根域的采样。
    fn transformed(&self) -> Vec<f32> {
        let mut out = self.plane();
        let scale = self.white.map(|w| 1.0 / w);
        for (y, row) in out.chunks_exact_mut(self.w).enumerate() {
            let source_y = mirror((self.top + y) as isize - MARGIN as isize, self.image.height);
            let source = self.image.row(source_y);
            let scales = [0, 1].map(|x| scale[self.color(y, x)]);
            for (x, value) in row[MARGIN..MARGIN + source.len()].iter_mut().enumerate() {
                *value = forward(source[x] * scales[x % 2]);
            }
            for x in 0..MARGIN {
                row[x] = row[MARGIN + mirror(x as isize - MARGIN as isize, source.len())];
                let right = MARGIN + source.len() + x;
                row[right] = row[MARGIN + mirror((source.len() + x) as isize, source.len())];
            }
        }
        out
    }

    fn run(&self, output: &mut [f32]) {
        let t = self.transformed();
        let g = self.green(&t);
        let red = self.chroma(&t, &g, 0);
        let blue = self.chroma(&t, &g, 2);
        let width = self.image.width;
        for (y, row) in output.chunks_exact_mut(width * 3).enumerate() {
            let offset = (y + MARGIN) * self.w + MARGIN;
            let source = self.image.row(self.top + y);
            let planes = [&red[offset..], &g[offset..], &blue[offset..]];
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                for k in 0..3 {
                    pixel[k] = inverse(planes[k][x]) * self.white[k];
                }
                // 量到的采样原样保留。
                pixel[self.color(y + MARGIN, x + MARGIN)] = source[x];
            }
        }
        debug_assert_eq!(output.len(), self.rows * width * 3);
    }

    /// 规格 2、3：全部像素的绿（平方根域）。
    fn green(&self, t: &[f32]) -> Vec<f32> {
        let [dh, dv] = self.differences(t);
        let [xh, eh] = self.lmmse(&dh, 1);
        let [xv, ev] = self.lmmse(&dv, self.w);
        let mut g = t.to_vec();
        for y in 0..self.h {
            let row = y * self.w..(y + 1) * self.w;
            let start = usize::from(self.color(y, 0) == 1);
            let (xh, eh) = (&xh[row.clone()], &eh[row.clone()]);
            let (xv, ev) = (&xv[row.clone()], &ev[row.clone()]);
            for (x, value) in g[row].iter_mut().enumerate().skip(start).step_by(2) {
                // 规格 3：两个方向按误差方差融合（论文式 4-2、4-7）。
                let delta = (xh[x] * (ev[x] + TINY) + xv[x] * (eh[x] + TINY))
                    / (eh[x] + ev[x] + 2.0 * TINY);
                *value += delta;
            }
        }
        g
    }

    /// 规格 2：两个方向的色差 Δ = G − C 的初步观测（论文式 2-2 到 2-6）：缺的那个颜色按二阶拉普拉斯
    /// 插值。
    fn differences(&self, t: &[f32]) -> [Vec<f32>; 2] {
        [1, self.w].map(|step| {
            let mut out = self.plane();
            let (first, last) = (2 * self.w, (self.h - 2) * self.w);
            let center = &t[first..last];
            let (m1, p1) = (&t[first - step..last - step], &t[first + step..last + step]);
            let (m2, p2) = (
                &t[first - 2 * step..last - 2 * step],
                &t[first + 2 * step..last + 2 * step],
            );
            for (i, value) in out[first..last].iter_mut().enumerate() {
                let estimate = 0.5 * (m1[i] + p1[i]) + 0.25 * (2.0 * center[i] - m2[i] - p2[i]);
                *value = estimate - center[i];
            }
            // 上面是“插出来的 − 量到的”：色度位置上正好是 G − C，绿位置上要反号。
            for y in 2..self.h - 2 {
                let start = usize::from(self.color(y, 0) != 1);
                for value in out[y * self.w..(y + 1) * self.w]
                    .iter_mut()
                    .skip(start)
                    .step_by(2)
                {
                    *value = -*value;
                }
            }
            out
        })
    }

    /// 规格 3：沿一个方向（相邻两个样差 `step` 个像素）的 LMMSE（论文式 2-12、3-4 到 3-11）：返回估计 x̂ 和
    /// 误差方差。
    fn lmmse(&self, d: &[f32], step: usize) -> [Vec<f32>; 2] {
        let weights = lowpass();
        // 低通、窗各往外 4 个样：先算低通，再算窗，范围逐级收。
        let reach = |n: usize| -> std::ops::Range<usize> {
            // 横向的越界由左右多出的列兜着：按行切，最多看到上一行的尾巴，那些列本来就不用。
            let rows = if step == 1 { 0 } else { n };
            (2 + rows) * self.w + L..(self.h - 2 - rows) * self.w - L
        };
        let mut s = self.plane();
        let range = reach(L);
        for (k, &weight) in weights.iter().enumerate() {
            let source = &d[range.start + k * step - L * step..range.end + k * step - L * step];
            for (out, &value) in s[range.clone()].iter_mut().zip(source) {
                *out += weight * value;
            }
        }
        let range = reach(2 * L);
        let count = 1.0 / (2 * L + 1) as f32;
        // 窗里第 k 个样的范围。
        let window = |k: usize| range.start + k * step - L * step..range.end + k * step - L * step;
        let mut mean = vec![0.0f32; range.len()];
        for k in 0..=2 * L {
            for (out, &value) in mean.iter_mut().zip(&s[window(k)]) {
                *out += count * value;
            }
        }
        let mut var_x = vec![0.0f32; range.len()];
        let mut var_n = vec![0.0f32; range.len()];
        for k in 0..=2 * L {
            let samples = s[window(k)].iter().zip(&d[window(k)]).zip(&mean);
            for ((var_x, var_n), ((&s, &d), &mean)) in var_x.iter_mut().zip(&mut var_n).zip(samples)
            {
                *var_x += count * (s - mean) * (s - mean);
                *var_n += count * (s - d) * (s - d);
            }
        }
        let mut estimate = self.plane();
        let mut error = self.plane();
        let center = &d[range.clone()];
        for (i, (estimate, error)) in estimate[range.clone()]
            .iter_mut()
            .zip(&mut error[range.clone()])
            .enumerate()
        {
            let total = var_x[i] + var_n[i] + TINY;
            *estimate = mean[i] + var_x[i] / total * (center[i] - mean[i]);
            *error = var_x[i] * var_n[i] / total;
        }
        [estimate, error]
    }

    /// 规格 4：颜色 `color`（0 红、2 蓝）的全部像素（平方根域）。
    fn chroma(&self, t: &[f32], g: &[f32], color: usize) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        // 有采样的行、列的余数。
        let site = [
            usize::from(self.cfa.red[0] != self.top % 2) ^ usize::from(color == 2),
            self.cfa.red[1] ^ usize::from(color == 2),
        ];
        debug_assert_eq!(self.color(site[0], site[1]), color);
        // 采样处的绿 I、色差 p = C − G，和它们的积，在 5×5 窗里的和。
        let [sum_g, sum_p, sum_gp, sum_gg] = [
            self.sites(site, |i| g[i]),
            self.sites(site, |i| t[i] - g[i]),
            self.sites(site, |i| g[i] * (t[i] - g[i])),
            self.sites(site, |i| g[i] * g[i]),
        ]
        .map(|plane| self.box_sum(&plane));
        // 5×5 窗里的采样数：同余数的行、列是 3，否则是 2。
        let samples = |y: usize, x: usize| {
            let count = |v: usize, s: usize| if v % 2 == s { 3.0f32 } else { 2.0 };
            count(y, site[0]) * count(x, site[1])
        };
        let mut a = self.plane();
        let mut b = self.plane();
        for y in 0..h {
            let inv = [0, 1].map(|x| 1.0 / samples(y, x));
            let row = y * w..(y + 1) * w;
            let (sg, sp) = (&sum_g[row.clone()], &sum_p[row.clone()]);
            let (sgp, sgg) = (&sum_gp[row.clone()], &sum_gg[row.clone()]);
            let (a, b) = (&mut a[row.clone()], &mut b[row]);
            for x in 0..w {
                let n = inv[x % 2];
                let (mean_g, mean_p) = (sg[x] * n, sp[x] * n);
                let covariance = sgp[x] * n - mean_g * mean_p;
                let variance = sgg[x] * n - mean_g * mean_g;
                a[x] = covariance / (variance.max(0.0) + GUIDE_EPSILON);
                b[x] = mean_p - a[x] * mean_g;
            }
        }
        // 盖住这个像素的 25 个窗的系数平均（He 等 2013 式 8）。
        let count = 1.0 / ((2 * GUIDE + 1) * (2 * GUIDE + 1)) as f32;
        let (mean_a, mean_b) = (self.box_sum(&a), self.box_sum(&b));
        let mut tentative = self.plane();
        for (i, value) in tentative.iter_mut().enumerate() {
            *value = g[i] + count * (mean_a[i] * g[i] + mean_b[i]);
        }
        // 残差在采样处，双线性插到别处：[1 2 1]ᵀ[1 2 1] / 4。
        let residual = self.sites(site, |i| t[i] - tentative[i]);
        let mut rows = self.plane();
        for (out, r) in rows.chunks_exact_mut(w).zip(residual.chunks_exact(w)) {
            for x in 1..w - 1 {
                out[x] = r[x - 1] + 2.0 * r[x] + r[x + 1];
            }
        }
        for y in 1..h - 1 {
            let above = &rows[(y - 1) * w..y * w];
            let here = &rows[y * w..(y + 1) * w];
            let below = &rows[(y + 1) * w..(y + 2) * w];
            for (x, value) in tentative[y * w..(y + 1) * w].iter_mut().enumerate() {
                *value += 0.25 * (above[x] + 2.0 * here[x] + below[x]);
            }
        }
        tentative
    }

    /// 只有采样处（行、列的余数是 `site`）有值、别处是 0 的图。
    fn sites(&self, site: [usize; 2], f: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut plane = self.plane();
        for y in (site[0]..self.h).step_by(2) {
            for x in (site[1]..self.w).step_by(2) {
                plane[y * self.w + x] = f(y * self.w + x);
            }
        }
        plane
    }

    /// 5 × 5 的和（半宽 [`GUIDE`]）；工作区边上 2 行 2 列不用，留 0。
    fn box_sum(&self, plane: &[f32]) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        let mut columns = self.plane();
        for y in GUIDE..h - GUIDE {
            let out = &mut columns[y * w..(y + 1) * w];
            for j in y - GUIDE..=y + GUIDE {
                for (out, &value) in out.iter_mut().zip(&plane[j * w..(j + 1) * w]) {
                    *out += value;
                }
            }
        }
        let mut sums = self.plane();
        for (out, row) in sums.chunks_exact_mut(w).zip(columns.chunks_exact(w)) {
            for (x, value) in out[GUIDE..w - GUIDE].iter_mut().enumerate() {
                *value = row[x] + row[x + 1] + row[x + 2] + row[x + 3] + row[x + 4];
            }
        }
        sums
    }
}

#[cfg(test)]
mod tests;
