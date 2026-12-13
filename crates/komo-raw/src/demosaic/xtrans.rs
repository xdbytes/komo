//! 富士 6×6 X-Trans 滤色阵列去马赛克（`docs/specs/demosaic.md` 第 7 节，D-20 补充三）：
//!
//! - 与拜耳去马赛克同源的平方根白平衡域 `T(y)`（量到的采样逐位原样保留，输出仍为未白平衡的相机线性 RGB）；
//! - 绿通道：沿水平、垂直、主对角、副对角 4 个方向，按同色邻像素的距离归一化方向梯度平方经 5×5 窗口平滑为
//!   方向粗糙度，再以反粗糙度权重融合 4 方向绿估计；
//! - 红、蓝通道：与拜耳相同的绿引导残差插值（Monno 等 2017、He 等 2013，5×5 稀疏引导滤波 + 可分离 5×5 帐篷核
//!   归一化残差插值）；
//! - 图外边界按 6 周期同色相延拓（严格保持 6×6 X-Trans 滤色相位），按行带并行且与跨 Worker 分带逐位相同。

use rayon::prelude::*;

use crate::RawError;
use crate::planes::Planes;

use super::{GUIDE, GUIDE_EPSILON, TINY, forward, inverse};

/// X-Trans 最小允许宽高（保证 6 周期边界延拓与 5×5 窗口无退化）。
const MIN_SIZE: usize = 12;

/// 一个输出像素最远依赖半径：绿 4（梯度 2 + 5×5 平滑 2），红/蓝再加 6（引导滤波 2 + 系数平均 2 + 残差 2）= 10；
/// 取 6 的倍数 12，既严格覆盖全部依赖（12 > 10），又保持工作区列相位与原图一致，且 `12 ≤ DEMOSAIC_HALO (16)`。
const MARGIN: usize = 12;

/// 并行分带行数（与拜耳一致）。
const BAND: usize = 64;

/// 方向权重分母中的极小正则项（平坦处四方向等权融合）。
pub(crate) const DIR_EPSILON: f32 = 1e-6;

/// 标准 6×6 富士 X-Trans 阵列模板（0 红、1 绿、2 蓝；20 G + 8 R + 8 B）。
/// 所有合法 X-Trans 图案（任意循环移位、水平/垂直镜像、转置、红蓝互换）均精确落在此模板的 36 种 `(dy, dx)` 移位内。
pub(crate) const CANONICAL_XTRANS: [[u8; 6]; 6] = [
    [1, 2, 1, 1, 0, 1],
    [0, 1, 0, 2, 1, 2],
    [1, 2, 1, 1, 0, 1],
    [1, 0, 1, 1, 2, 1],
    [2, 1, 2, 0, 1, 0],
    [1, 0, 1, 1, 2, 1],
];

/// 四个方向：水平、垂直、主对角、副对角。
pub(crate) const DIRS: [(isize, isize); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];

/// 检查 6×6 阵列是否为合法富士 X-Trans，并返回相对 [`CANONICAL_XTRANS`] 的唯一移位 `[row_shift, col_shift]`。
pub(crate) fn find_shift(pattern: &[[u8; 6]; 6]) -> Option<[u8; 2]> {
    for sr in 0..6 {
        for sc in 0..6 {
            let mut ok = true;
            'check: for (r, row) in pattern.iter().enumerate() {
                for (c, &cell) in row.iter().enumerate() {
                    if cell != CANONICAL_XTRANS[(r + sr) % 6][(c + sc) % 6] {
                        ok = false;
                        break 'check;
                    }
                }
            }
            if ok {
                return Some([sr as u8, sc as u8]);
            }
        }
    }
    None
}

/// 由移位 `[row_shift, col_shift]` 还原 6×6 X-Trans 阵列。
pub(crate) fn from_shift(shift: [u8; 2]) -> [[u8; 6]; 6] {
    let [sr, sc] = [usize::from(shift[0] % 6), usize::from(shift[1] % 6)];
    std::array::from_fn(|r| std::array::from_fn(|c| CANONICAL_XTRANS[(r + sr) % 6][(c + sc) % 6]))
}

/// 图外行/列延拓：按 6 周期落到最近的内侧同色相坐标，严格保持 6×6 CFA 相位。
/// 要求 `length >= 6`。
#[inline]
pub(crate) fn pad_periodic(index: isize, length: usize) -> usize {
    if index < 0 {
        index.rem_euclid(6) as usize
    } else if (index as usize) >= length {
        let over = index as usize - length;
        let steps = over / 6 + 1;
        index as usize - steps * 6
    } else {
        index as usize
    }
}

/// 6×6 X-Trans 滤色阵列（已叠加 `trim` 偏移）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct XTransCfa {
    pattern: [[u8; 6]; 6],
}

impl XTransCfa {
    pub(crate) fn new(pattern: [[u8; 6]; 6], trim: [usize; 2]) -> Self {
        let shifted = std::array::from_fn(|r| {
            std::array::from_fn(|c| pattern[(r + trim[1]) % 6][(c + trim[0]) % 6])
        });
        Self { pattern: shifted }
    }

    #[inline]
    pub(crate) fn color(self, y: usize, x: usize) -> usize {
        usize::from(self.pattern[y % 6][x % 6])
    }

    #[inline]
    pub(crate) fn color_signed(self, y: isize, x: isize) -> usize {
        usize::from(self.pattern[y.rem_euclid(6) as usize][x.rem_euclid(6) as usize])
    }
}

/// 单方向同色梯度采样规则（按 6×6 单元格预计算，内层零分支判断）。
#[derive(Clone, Copy, Debug)]
enum GradRule {
    /// 全绿对角线 `G-G-G`：两段相邻一步差分平方均值，除以 `step_len²`。
    AllSameStep1 { inv_len2: f32 },
    /// 居中两步同色 `A - X - A`：`((t(+1) - t(-1)) / (2 * step_len))²`。
    CenteredStep2 { inv_2len: f32 },
    /// 单侧相邻同色 `A - A`（`sign = +1` 或 `-1`）：`((t(s) - t(0)) / step_len)²`。
    OneSideStep1 { sign: isize, inv_len: f32 },
    /// 单侧两步同色 `A - X - A`（`sign = +1` 或 `-1`）：`((t(2s) - t(0)) / (2 * step_len))²`。
    OneSideStep2 { sign: isize, inv_2len: f32 },
    /// 非全绿对角线三周期 `R-B-G-R-B-G`：两组居中三步同色 `(t(+2)-t(-1))` 与 `(t(+1)-t(-2))` 平方均值。
    DiagPeriod3 { inv_3len: f32 },
}

/// 单方向绿估计规则（仅在非绿位置使用）。
#[derive(Clone, Copy, Debug)]
enum GreenRule {
    /// 对称绿夹心（`G - C - G`）：`0.5 * (t(-d) + t(+d))`。
    Symmetric,
    /// 正交非对称轴（`+s` 为绿、`-2s` 为绿、`+2s` 为同色 `C`）：
    /// `(8/9) G(+s) + (1/9) G(-2s) + (1/3) (C(0) - C(+2s))`（对常数、一次与二次多项式均精确）。
    OrthoAsymmetric { sign: isize },
    /// 对角轴（`+s` 为绿、`-2s` 为绿、`±3` 为同色 `C`）：
    /// `(2/3) G(+s) + (1/3) G(-2s) + (1/9) (2 C(0) - C(-3d) - C(+3d))`（对常数、一次与二次多项式均精确）。
    DiagAsymmetric { sign: isize },
}

/// 6×6 周期查表：避免在千万像素内循环里重复做几何判断。
struct Lookup {
    grad: [[[GradRule; 6]; 6]; 4],
    green: [[[GreenRule; 6]; 6]; 4],
    /// 每个颜色（0 红、2 蓝）在 5×5 窗口内测量点数的倒数。
    inv_site_count: [[[f32; 6]; 6]; 3],
    /// 每个颜色（0 红、2 蓝）在 5×5 帐篷核 `[1,2,3,2,1]⊗[1,2,3,2,1]` 下测量点总权重的倒数。
    inv_tent_weight: [[[f32; 6]; 6]; 3],
}

impl Lookup {
    fn build(cfa: XTransCfa) -> Self {
        let mut grad = [[[GradRule::SymmetricPlaceholder(); 6]; 6]; 4];
        let mut green = [[[GreenRule::Symmetric; 6]; 6]; 4];

        for (dir_idx, &(dy, dx)) in DIRS.iter().enumerate() {
            let step_len = if dir_idx < 2 {
                1.0f32
            } else {
                std::f32::consts::SQRT_2
            };
            let inv_len = 1.0 / step_len;
            let inv_len2 = inv_len * inv_len;
            let inv_2len = 1.0 / (2.0 * step_len);
            let inv_3len = 1.0 / (3.0 * step_len);

            for r in 0..6isize {
                for c in 0..6isize {
                    let c0 = cfa.color_signed(r, c);
                    let cm1 = cfa.color_signed(r - dy, c - dx);
                    let cp1 = cfa.color_signed(r + dy, c + dx);
                    let cm2 = cfa.color_signed(r - 2 * dy, c - 2 * dx);
                    let cp2 = cfa.color_signed(r + 2 * dy, c + 2 * dx);

                    grad[dir_idx][r as usize][c as usize] = if cm1 == c0 && cp1 == c0 {
                        GradRule::AllSameStep1 { inv_len2 }
                    } else if cm1 == cp1 {
                        GradRule::CenteredStep2 { inv_2len }
                    } else if cp1 == c0 {
                        GradRule::OneSideStep1 { sign: 1, inv_len }
                    } else if cm1 == c0 {
                        GradRule::OneSideStep1 { sign: -1, inv_len }
                    } else if cp2 == c0 {
                        GradRule::OneSideStep2 { sign: 1, inv_2len }
                    } else if cm2 == c0 {
                        GradRule::OneSideStep2 { sign: -1, inv_2len }
                    } else {
                        debug_assert!(cm1 == cp2 && cp1 == cm2);
                        GradRule::DiagPeriod3 { inv_3len }
                    };

                    if c0 != 1 {
                        green[dir_idx][r as usize][c as usize] = if cm1 == 1 && cp1 == 1 {
                            GreenRule::Symmetric
                        } else {
                            let sign = if cp1 == 1 && cm2 == 1 {
                                1
                            } else {
                                debug_assert!(cm1 == 1 && cp2 == 1);
                                -1
                            };
                            if dir_idx < 2 {
                                debug_assert!(
                                    (sign == 1 && cp2 == c0) || (sign == -1 && cm2 == c0)
                                );
                                GreenRule::OrthoAsymmetric { sign }
                            } else {
                                debug_assert!(
                                    cfa.color_signed(r + 3 * dy, c + 3 * dx) == c0
                                        && cfa.color_signed(r - 3 * dy, c - 3 * dx) == c0
                                );
                                GreenRule::DiagAsymmetric { sign }
                            }
                        };
                    }
                }
            }
        }

        let mut inv_site_count = [[[0.0f32; 6]; 6]; 3];
        let mut inv_tent_weight = [[[0.0f32; 6]; 6]; 3];
        for color in [0usize, 2usize] {
            for r in 0..6isize {
                for c in 0..6isize {
                    let mut cnt = 0.0f32;
                    let mut wsum = 0.0f32;
                    for ky in -(GUIDE as isize)..=(GUIDE as isize) {
                        let wy = (3 - ky.abs()) as f32;
                        for kx in -(GUIDE as isize)..=(GUIDE as isize) {
                            if cfa.color_signed(r + ky, c + kx) == color {
                                cnt += 1.0;
                                wsum += wy * (3 - kx.abs()) as f32;
                            }
                        }
                    }
                    debug_assert!(cnt >= 4.0 && wsum >= 4.0);
                    inv_site_count[color][r as usize][c as usize] = 1.0 / cnt;
                    inv_tent_weight[color][r as usize][c as usize] = 1.0 / wsum;
                }
            }
        }

        Self {
            grad,
            green,
            inv_site_count,
            inv_tent_weight,
        }
    }
}

impl GradRule {
    #[allow(non_snake_case)]
    const fn SymmetricPlaceholder() -> Self {
        Self::CenteredStep2 { inv_2len: 0.5 }
    }
}

/// 单平面 6×6 X-Trans 图 → R、G、B 三平面（未白平衡相机线性 RGB）。
pub(crate) fn demosaic(
    image: Planes,
    pattern: [[u8; 6]; 6],
    trim: [usize; 2],
    white: [f32; 3],
) -> Result<Planes, RawError> {
    debug_assert_eq!(image.planes, 1);
    let (width, height) = (image.width, image.height);
    if width < MIN_SIZE || height < MIN_SIZE {
        return Err(RawError::Malformed(format!(
            "X-Trans 有效区只有 {width}×{height}，太小"
        )));
    }
    let cfa = XTransCfa::new(pattern, trim);
    let lookup = Lookup::build(cfa);
    let mut output = Planes::new(width, height, 3);
    output
        .data
        .par_chunks_mut(width * 3 * BAND)
        .enumerate()
        .for_each(|(index, rows)| {
            Band::new(
                &image,
                cfa,
                &lookup,
                white,
                index * BAND,
                rows.len() / (width * 3),
            )
            .run(rows);
        });
    Ok(output)
}

/// 带的工作区：上下各多 [`MARGIN`] 行、左右各多 [`MARGIN`] 列，图外按 6 周期同色相延拓。
struct Band<'a> {
    image: &'a Planes,
    cfa: XTransCfa,
    lookup: &'a Lookup,
    white: [f32; 3],
    top: usize,
    rows: usize,
    h: usize,
    w: usize,
}

impl<'a> Band<'a> {
    fn new(
        image: &'a Planes,
        cfa: XTransCfa,
        lookup: &'a Lookup,
        white: [f32; 3],
        top: usize,
        rows: usize,
    ) -> Self {
        Self {
            image,
            cfa,
            lookup,
            white,
            top,
            rows,
            h: rows + 2 * MARGIN,
            w: image.width + 2 * MARGIN,
        }
    }

    #[inline]
    fn color(&self, y: usize, x: usize) -> usize {
        self.cfa.color(self.top + y, x)
    }

    fn plane(&self) -> Vec<f32> {
        vec![0.0; self.h * self.w]
    }

    /// 平方根白平衡域采样（含四周 12 像素 6 周期同色相边界延拓）。
    fn transformed(&self) -> Vec<f32> {
        let mut out = self.plane();
        let scale = self.white.map(|w| 1.0 / w);
        let src_w = self.image.width;
        for (y, row) in out.chunks_exact_mut(self.w).enumerate() {
            let source_y =
                pad_periodic((self.top + y) as isize - MARGIN as isize, self.image.height);
            let source = self.image.row(source_y);
            let row_phase = (self.top + y) % 6;
            let scales: [f32; 6] = std::array::from_fn(|c| scale[self.cfa.color(row_phase, c)]);
            for (x, value) in row[MARGIN..MARGIN + src_w].iter_mut().enumerate() {
                *value = forward(source[x] * scales[x % 6]);
            }
            for x in 0..MARGIN {
                let left_src = pad_periodic(x as isize - MARGIN as isize, src_w);
                row[x] = row[MARGIN + left_src];
                let right_src = pad_periodic((src_w + x) as isize, src_w);
                row[MARGIN + src_w + x] = row[MARGIN + right_src];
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
                // 量到的采样逐位原样保留。
                pixel[self.color(y + MARGIN, x + MARGIN)] = source[x];
            }
        }
        debug_assert_eq!(output.len(), self.rows * width * 3);
    }

    /// 第 1 步：4 方向同色梯度能量 + 方向绿插值融合。
    fn green(&self, t: &[f32]) -> Vec<f32> {
        let w = self.w as isize;
        let strides = [1isize, w, w + 1, w - 1];

        let mut energies = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for dir_idx in 0..4 {
            let step = strides[dir_idx];
            let mut grad = self.plane();
            let rules = &self.lookup.grad[dir_idx];
            for y in 2..self.h - 2 {
                let r = (self.top + y) % 6;
                let row_rules = &rules[r];
                let row_base = y * self.w;
                for x in 2..self.w - 2 {
                    let idx = (row_base + x) as isize;
                    let c = x % 6;
                    let g2 = match row_rules[c] {
                        GradRule::AllSameStep1 { inv_len2 } => {
                            let c0 = t[idx as usize];
                            let d1 = t[(idx + step) as usize] - c0;
                            let d2 = c0 - t[(idx - step) as usize];
                            0.5 * (d1 * d1 + d2 * d2) * inv_len2
                        }
                        GradRule::CenteredStep2 { inv_2len } => {
                            let d =
                                (t[(idx + step) as usize] - t[(idx - step) as usize]) * inv_2len;
                            d * d
                        }
                        GradRule::OneSideStep1 { sign, inv_len } => {
                            let d = (t[(idx + sign * step) as usize] - t[idx as usize]) * inv_len;
                            d * d
                        }
                        GradRule::OneSideStep2 { sign, inv_2len } => {
                            let d =
                                (t[(idx + 2 * sign * step) as usize] - t[idx as usize]) * inv_2len;
                            d * d
                        }
                        GradRule::DiagPeriod3 { inv_3len } => {
                            let d1 = (t[(idx + 2 * step) as usize] - t[(idx - step) as usize])
                                * inv_3len;
                            let d2 = (t[(idx + step) as usize] - t[(idx - 2 * step) as usize])
                                * inv_3len;
                            0.5 * (d1 * d1 + d2 * d2)
                        }
                    };
                    grad[row_base + x] = g2;
                }
            }
            // 5×5 平滑为局部方向粗糙度。
            let mut smoothed = self.box_sum(&grad);
            let inv25 = 1.0 / 25.0;
            for v in &mut smoothed {
                *v *= inv25;
            }
            energies[dir_idx] = smoothed;
        }

        let mut g = t.to_vec();
        for y in 4..self.h - 4 {
            let r = (self.top + y) % 6;
            let row_base = y * self.w;
            for x in 4..self.w - 4 {
                let c = x % 6;
                if self.cfa.color(r, c) == 1 {
                    continue;
                }
                let idx_u = row_base + x;
                let idx = idx_u as isize;
                let mut w_sum = 0.0f32;
                let mut g_sum = 0.0f32;
                for dir_idx in 0..4 {
                    let step = strides[dir_idx];
                    let est = match self.lookup.green[dir_idx][r][c] {
                        GreenRule::Symmetric => {
                            0.5 * (t[(idx - step) as usize] + t[(idx + step) as usize])
                        }
                        GreenRule::OrthoAsymmetric { sign } => {
                            let gp = t[(idx + sign * step) as usize];
                            let gm = t[(idx - 2 * sign * step) as usize];
                            let c0 = t[idx_u];
                            let c2 = t[(idx + 2 * sign * step) as usize];
                            (8.0 / 9.0) * gp + (1.0 / 9.0) * gm + (1.0 / 3.0) * (c0 - c2)
                        }
                        GreenRule::DiagAsymmetric { sign } => {
                            let gp = t[(idx + sign * step) as usize];
                            let gm = t[(idx - 2 * sign * step) as usize];
                            let c0 = t[idx_u];
                            let cm3 = t[(idx - 3 * step) as usize];
                            let cp3 = t[(idx + 3 * step) as usize];
                            (2.0 / 3.0) * gp
                                + (1.0 / 3.0) * gm
                                + (1.0 / 9.0) * (2.0 * c0 - cm3 - cp3)
                        }
                    };
                    let inv_e = 1.0 / (energies[dir_idx][idx_u] + DIR_EPSILON);
                    let weight = inv_e * inv_e;
                    w_sum += weight;
                    g_sum += weight * est;
                }
                g[idx_u] = g_sum / w_sum;
            }
        }
        g
    }

    /// 第 2 步：绿引导残差插值（He 等 2013、Monno 等 2017），适配 6×6 稀疏采样网格。
    fn chroma(&self, t: &[f32], g: &[f32], color: usize) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        let [sum_g, sum_p, sum_gp, sum_gg] = [
            self.sites(color, |i| g[i]),
            self.sites(color, |i| t[i] - g[i]),
            self.sites(color, |i| g[i] * (t[i] - g[i])),
            self.sites(color, |i| g[i] * g[i]),
        ]
        .map(|plane| self.box_sum(&plane));

        let inv_counts = &self.lookup.inv_site_count[color];
        let mut a = self.plane();
        let mut b = self.plane();
        for y in 0..h {
            let row_inv = &inv_counts[(self.top + y) % 6];
            let row = y * w..(y + 1) * w;
            let (sg, sp) = (&sum_g[row.clone()], &sum_p[row.clone()]);
            let (sgp, sgg) = (&sum_gp[row.clone()], &sum_gg[row.clone()]);
            let (a_row, b_row) = (&mut a[row.clone()], &mut b[row]);
            for x in 0..w {
                let n = row_inv[x % 6];
                let (mean_g, mean_p) = (sg[x] * n, sp[x] * n);
                let covariance = sgp[x] * n - mean_g * mean_p;
                let variance = sgg[x] * n - mean_g * mean_g;
                a_row[x] = covariance / (variance.max(0.0) + GUIDE_EPSILON);
                b_row[x] = mean_p - a_row[x] * mean_g;
            }
        }

        let inv25 = 1.0 / ((2 * GUIDE + 1) * (2 * GUIDE + 1)) as f32;
        let (mean_a, mean_b) = (self.box_sum(&a), self.box_sum(&b));
        let mut tentative = self.plane();
        for (i, value) in tentative.iter_mut().enumerate() {
            *value = g[i] + inv25 * (mean_a[i] * g[i] + mean_b[i]);
        }

        // 稀疏残差经可分离 5×5 帐篷核 `[1, 2, 3, 2, 1] ⊗ [1, 2, 3, 2, 1]` 归一化插值加回。
        let residual = self.sites(color, |i| t[i] - tentative[i]);
        let mut horiz = self.plane();
        for (out, r) in horiz.chunks_exact_mut(w).zip(residual.chunks_exact(w)) {
            for x in 2..w - 2 {
                out[x] = r[x - 2] + 2.0 * r[x - 1] + 3.0 * r[x] + 2.0 * r[x + 1] + r[x + 2];
            }
        }
        let inv_weights = &self.lookup.inv_tent_weight[color];
        for y in 2..h - 2 {
            let row_inv_w = &inv_weights[(self.top + y) % 6];
            let r_m2 = &horiz[(y - 2) * w..(y - 1) * w];
            let r_m1 = &horiz[(y - 1) * w..y * w];
            let r_0 = &horiz[y * w..(y + 1) * w];
            let r_p1 = &horiz[(y + 1) * w..(y + 2) * w];
            let r_p2 = &horiz[(y + 2) * w..(y + 3) * w];
            for (x, value) in tentative[y * w..(y + 1) * w].iter_mut().enumerate() {
                let sum = r_m2[x] + 2.0 * r_m1[x] + 3.0 * r_0[x] + 2.0 * r_p1[x] + r_p2[x];
                *value += sum * row_inv_w[x % 6];
            }
        }
        tentative
    }

    fn sites(&self, color: usize, f: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut plane = self.plane();
        for y in 0..self.h {
            let r = (self.top + y) % 6;
            let row_base = y * self.w;
            for x in 0..self.w {
                if self.cfa.color(r, x % 6) == color {
                    let i = row_base + x;
                    plane[i] = f(i);
                }
            }
        }
        plane
    }

    /// 5×5 盒式和（半宽 `GUIDE = 2`），工作区边上 2 行 2 列留 0。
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

#[allow(dead_code)]
fn _assert_tiny_used() -> f32 {
    TINY
}
