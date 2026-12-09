//! 密度计的标准光谱响应：Status A、Status M（决定记录 D-26）。
//!
//! 胶片模型的 L2、L4 用它们把手册特性曲线的积分密度（负片 Status M、相纸 Status A）换成染料量
//! （`docs/specs/film-model.md` 第 11.2、11.3、14 节）。
//!
//! 出处：ANSI/NAPM IT2.18-1996（美国照原样采用的 ISO 5-3:1995）表 3（Status A）、表 4（Status M）：
//! 10 nm 一个的 log10 光谱乘积 Π = S·s（第 6 节），峰值归一到 5.000，表外按表注的斜率线性外推。
//! 取自 law.resource.org 公开的全文 `aimm.it2.18.1996.pdf`（29 页，SHA-256
//! 6357992b5a498402a23e9ca60c65e02deb58848fb7bb84f24e5f5011972d2b39，2026-11-23），表 3 在 PDF
//! 第 16 页、表 4 在第 17 页；照录时把页面图像和 PDF 的文字层逐个对过，77 个数全部一致，不要手改。
//! 当作标准规定的常数使用、写明出处，风险自担（D-26，同 D-25）。
//!
//! 5 nm 的值（规格 11.3）：在 log10 上线性插值，即相邻两个 10 nm 值的 log10 的平均；表外的外推
//! 本来就是 log10 上线性的，和插值一致。

/// 一个通道的光谱乘积表。
#[derive(Clone, Copy, Debug)]
pub struct Response {
    /// 第一个值的波长（nm）。
    pub start: u32,
    /// log10 光谱乘积，从 `start` 起每 10 nm 一个。
    pub values: &'static [f64],
    /// 表外短波一侧的斜率（每 nm）：往短波每 nm 减这么多。
    pub short_slope: f64,
    /// 表外长波一侧的斜率（每 nm，负数）：往长波每 nm 加这么多。
    pub long_slope: f64,
}

/// 表的波长间隔（nm）。
pub const TABLE_STEP: f64 = 10.0;

impl Response {
    /// 表里最后一个值的波长（nm）。
    pub fn end(&self) -> f64 {
        f64::from(self.start) + TABLE_STEP * (self.values.len() - 1) as f64
    }

    /// 规格 11.3：波长 `lambda`（nm）上的 log10 光谱乘积。表内在 log10 上线性插值，表外按表注的
    /// 斜率线性外推。
    pub fn log_product(&self, lambda: f64) -> f64 {
        let start = f64::from(self.start);
        let end = self.end();
        let last = self.values.len() - 1;
        if lambda < start {
            return self.values[0] - self.short_slope * (start - lambda);
        }
        if lambda > end {
            return self.values[last] + self.long_slope * (lambda - end);
        }
        let position = (lambda - start) / TABLE_STEP;
        let index = (position.floor() as usize).min(last - 1);
        let t = position - index as f64;
        self.values[index] * (1.0 - t) + self.values[index + 1] * t
    }

    /// 光谱乘积 Π(λ) = 10^(log10 光谱乘积)。
    pub fn product(&self, lambda: f64) -> f64 {
        10f64.powf(self.log_product(lambda))
    }
}

/// 规格 11.2：积分（透射）密度 D = −lg( Σ Π(λ) · 10^(−D(λ)) / Σ Π(λ) )。`product` 是一个通道的
/// 光谱乘积在光谱网格上的值，`density` 是同一网格上的光谱密度。
pub fn integral_density(product: &[f64], density: &[f64]) -> f64 {
    assert_eq!(product.len(), density.len(), "光谱乘积和光谱密度的网格不同");
    let mut transmitted = 0.0;
    let mut total = 0.0;
    for (&weight, &d) in product.iter().zip(density) {
        transmitted += weight * 10f64.powf(-d);
        total += weight;
    }
    -(transmitted / total).log10()
}

/// Status A（IT2.18 表 3），顺序是红、绿、蓝。相纸（反射）的特性曲线用它（E-4070）。
pub const STATUS_A: [Response; 3] = [
    Response {
        start: 600,
        values: &[
            2.568, 4.638, 5.000, 4.871, 4.604, 4.286, 3.900, 3.551, 3.165, 2.776, 2.383, 1.970,
            1.551, 1.141, 0.741, 0.341,
        ],
        short_slope: 0.270,
        long_slope: -0.040,
    },
    Response {
        start: 500,
        values: &[
            1.650, 3.822, 4.782, 5.000, 4.906, 4.644, 4.221, 3.609, 2.766, 1.579,
        ],
        short_slope: 0.220,
        long_slope: -0.170,
    },
    Response {
        start: 420,
        values: &[
            3.602, 4.819, 5.000, 4.912, 4.620, 4.040, 2.989, 1.566, 0.165,
        ],
        short_slope: 0.380,
        long_slope: -0.140,
    },
];

/// Status M（IT2.18 表 4），顺序是红、绿、蓝。彩色负片的特性曲线用它（E-4050、H-1-5207）。
pub const STATUS_M: [Response; 3] = [
    Response {
        start: 620,
        values: &[
            2.109, 4.479, 5.000, 4.899, 4.578, 4.252, 3.875, 3.491, 3.099, 2.687, 2.269, 1.859,
            1.449, 1.054, 0.654, 0.254,
        ],
        short_slope: 0.260,
        long_slope: -0.040,
    },
    Response {
        start: 470,
        values: &[
            1.152, 2.207, 3.156, 3.804, 4.272, 4.626, 4.872, 5.000, 4.995, 4.818, 4.458, 3.915,
            3.172, 2.239, 1.070,
        ],
        short_slope: 0.106,
        long_slope: -0.120,
    },
    Response {
        start: 410,
        values: &[
            2.103, 4.111, 4.632, 4.871, 5.000, 4.955, 4.743, 4.343, 3.743, 2.990, 1.852,
        ],
        short_slope: 0.250,
        long_slope: -0.220,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// 照录的个数：表 3 是 16 + 10 + 9，表 4 是 16 + 15 + 11，共 77 个（D-26）。每个通道的峰值是 5.000。
    #[test]
    fn tables_as_published() {
        let count: usize = STATUS_A
            .iter()
            .chain(&STATUS_M)
            .map(|r| r.values.len())
            .sum();
        assert_eq!(count, 77);
        for response in STATUS_A.iter().chain(&STATUS_M) {
            let peak = response.values.iter().copied().fold(f64::MIN, f64::max);
            assert_eq!(peak, 5.0);
        }
    }

    /// 规格 11.3：表上的值原样，5 nm 是两个 log10 值的平均，表外按斜率。
    #[test]
    fn five_nm_values_interpolate_in_log() {
        let red = &STATUS_M[0];
        assert_eq!(red.log_product(640.0), 5.0);
        assert!((red.log_product(645.0) - (5.000 + 4.899) / 2.0).abs() < 1e-12);
        assert!((red.log_product(615.0) - (2.109 - 0.260 * 5.0)).abs() < 1e-12);
        assert!((red.log_product(780.0) - (0.254 - 0.040 * 10.0)).abs() < 1e-12);
        let blue = &STATUS_A[2];
        assert_eq!(blue.end(), 500.0);
        assert!((blue.log_product(380.0) - (3.602 - 0.380 * 40.0)).abs() < 1e-12);
    }

    /// 平坦的光谱密度 d：任何通道的积分密度都是 d。
    #[test]
    fn flat_density_integrates_to_itself() {
        let grid: Vec<f64> = (0..81).map(|i| 380.0 + 5.0 * f64::from(i)).collect();
        for response in STATUS_A.iter().chain(&STATUS_M) {
            let product: Vec<f64> = grid.iter().map(|&l| response.product(l)).collect();
            let d = integral_density(&product, &vec![0.7; grid.len()]);
            assert!((d - 0.7).abs() < 1e-12, "{d}");
        }
    }
}
