//! 建表和自动平衡（第 11–15 节），以及表的离散误差（第 6.4 节）。

use std::sync::Arc;

use super::data;
use super::gpu::code;
use crate::display_encode::reference::uniform01;
use crate::film::jh::Colorimetry;
use crate::film::model as internals;
use crate::film::model_cache::ModelCache;
use crate::film::reference::{self, curve_lookup, scan};
use crate::film::spatial;
use crate::film::spectral::{self, COUNT, Spectrum};
use crate::film::{FilmLibrary, FilmModel, FilmStock, Frame, MIDDLE_GRAY, PRINT_LIGHT_KELVIN};
use crate::input_transform::reference::mat_vec;
use crate::pipeline::Size;

/// 第一对的正常曝光点：负片染料量（Phase 2 修订 D-31 带 C-41 色罩抵消后约 0.845、0.730、0.943）。
#[test]
fn normal_exposure_dye_amounts() {
    let model = data::first_pair();
    let c = curve_lookup(&model.negative_curve, [model.log_h_ref; 3]);
    eprintln!("Portra 400 正常曝光点 c = {c:?}");
    for (value, expected) in c.iter().zip([0.845, 0.730, 0.943]) {
        assert!((value - expected).abs() < 0.005, "{c:?}");
    }
    assert_eq!(model.negative_curve.range, [-3.440111, 0.559856]);
    assert_eq!(
        model.optical().unwrap().paper_curve.range,
        [-2.999935, -0.149504]
    );
}

/// 负片的三条染料量曲线都单调上升，左端是 0（对齐最小密度，第 11.2 节）。相纸不要求单调
/// （Endura 的红、绿在最高密度之后回落，第 14 节）。VISION3 250D 读出的蓝特性曲线在趾部有 12 小段
/// 往下走（最多 1.6 × 10⁻⁴ 个密度，数字化的噪声，照原样），黄染料量在那里回落 5 × 10⁻⁵，所以允许
/// 回落 10⁻⁴。
#[test]
fn negative_dye_curves_rise_from_zero() {
    for stock in [data::portra(), data::vision3()] {
        let curve = internals::dye_curve(stock).unwrap();
        for j in 0..3 {
            assert!(curve.values[0][j].abs() < 1e-12, "{} 左端", stock.id);
            for pair in curve.values.windows(2) {
                assert!(
                    pair[1][j] >= pair[0][j] - 1e-4,
                    "{} 第 {j} 层不单调",
                    stock.id
                );
            }
        }
    }
}

/// 反解满足规格 11.2 的方程：随便取几个点，代回去残差 < 10⁻¹⁰。
#[test]
fn inversion_satisfies_the_characteristic_curves() {
    for stock in [data::portra(), data::endura()] {
        let curve = internals::dye_curve(stock).unwrap();
        let products = spectral::products(stock.densitometry.responses().unwrap());
        let base = stock.dmin.unwrap_or([0.0; COUNT]);
        let base_density = internals::integral_densities(&products, &base);
        let minimum = stock
            .characteristic
            .clone()
            .map(|c| c.iter().map(|p| p[1]).fold(f64::MAX, f64::min));
        for n in [1, 700, 2048, 3333, 4095] {
            let x = internals::curve_x(curve.range, n);
            let density = internals::integral_densities(
                &products,
                &internals::spectral_density(&base, &stock.dye, curve.values[n]),
            );
            for k in 0..3 {
                let target = internals::curve_at(&stock.characteristic[k], x) - minimum[k];
                assert!(
                    (density[k] - base_density[k] - target).abs() < 1e-10,
                    "{} 第 {n} 点通道 {k}",
                    stock.id
                );
            }
        }
    }
}

/// 自动平衡（第 13.3 节）：正常曝光的中灰印出来是 (0.18, 0.18, 0.18)；片基白是 (1, 1, 1)（第 15 节）。
/// 扫描表的范围从相纸染料量的最小值开始（Endura 是 3 × 10⁻⁷ 到 5 × 10⁻⁷，三层的最低点不在同一个
/// lg H′ 上，反解不出正好的 0），所以表上最亮的是 1 − 10⁻⁶ 左右；精确的片基白正好是 1。
#[test]
fn auto_balance_prints_middle_gray() {
    let model = data::first_pair();
    let out = reference::trace(model, &Default::default(), [MIDDLE_GRAY; 3]).rgb;
    for v in out {
        assert!((v.log10() - MIDDLE_GRAY.log10()).abs() < 1e-11, "{out:?}");
    }
    let white = scan(model, [0.0; 3]).rgb;
    for v in white {
        assert!((v - 1.0).abs() < 2e-6, "{white:?}");
    }
    let exact = Exact::new(model, data::portra(), data::endura()).view([0.0; 3]);
    for v in exact {
        assert!((v - 1.0).abs() < 1e-12, "{exact:?}");
    }
    eprintln!(
        "第一对的自动平衡 b = {:?}",
        model.optical().unwrap().balance
    );
}

/// 换一对（VISION3 250D 印到 Endura）也能建表、平衡。
#[test]
fn vision3_builds() {
    let model = FilmModel::build(data::vision3(), data::endura()).unwrap();
    let out = reference::trace(&model, &Default::default(), [MIDDLE_GRAY; 3]).rgb;
    assert!(
        out.iter().all(|v| (v - MIDDLE_GRAY).abs() < 1e-10),
        "{out:?}"
    );
}

/// 负片、相纸、反转片放反了：报错。
#[test]
fn kinds_are_checked() {
    assert!(FilmModel::build(data::endura(), data::endura()).is_err());
    assert!(FilmModel::build(data::portra(), data::portra()).is_err());
    assert!(FilmModel::build(data::synthetic_reversal(), data::endura()).is_err());
    assert!(FilmModel::build_reversal(data::portra()).is_err());
    assert!(FilmModel::build_reversal(data::endura()).is_err());
}

// ---------------------------------------------------------------------------
// 第 7.1 节 建好的表留在胶片库里
// ---------------------------------------------------------------------------

fn cache_library() -> FilmLibrary {
    FilmLibrary::new([
        data::portra().clone(),
        data::vision3().clone(),
        data::endura().clone(),
        data::portra_endura().clone(),
    ])
    .unwrap()
}

/// 库里的模型和直接建的逐位相同（走缓存不改变任何一张表），再要一次给的是同一份。
#[test]
fn library_models_equal_fresh_builds() {
    let library = cache_library();
    for (negative, paper) in [
        (data::portra(), data::endura()),
        (data::vision3(), data::endura()),
        (data::portra(), data::portra_endura()),
    ] {
        let resolved = library.resolve(&negative.id, &paper.id);
        let cached = library.model(&resolved).unwrap();
        assert_eq!(*cached, FilmModel::build(negative, paper).unwrap());
        assert!(Arc::ptr_eq(&cached, &library.model(&resolved).unwrap()));
    }
}

/// 换负片时沿用相纸的表，换相纸时沿用负片的表；库的副本共用同一份缓存。
#[test]
fn library_models_share_tables() {
    let library = cache_library();
    let get = |negative: &FilmStock, paper: &FilmStock| {
        let resolved = library.resolve(&negative.id, &paper.id);
        library.model(&resolved).unwrap()
    };
    let base = get(data::portra(), data::endura());
    let other_negative = get(data::vision3(), data::endura());
    assert!(Arc::ptr_eq(&base.scan, &other_negative.scan));
    assert!(Arc::ptr_eq(
        &base.optical().unwrap().paper_curve,
        &other_negative.optical().unwrap().paper_curve
    ));
    let other_paper = get(data::portra(), data::portra_endura());
    assert!(Arc::ptr_eq(&base.exposure, &other_paper.exposure));
    assert!(Arc::ptr_eq(
        &base.negative_curve,
        &other_paper.negative_curve
    ));
    assert!(!Arc::ptr_eq(&base.scan, &other_paper.scan));

    let copy = library.clone();
    let resolved = copy.resolve(&data::portra().id, &data::endura().id);
    assert!(Arc::ptr_eq(&base, &copy.model(&resolved).unwrap()));
}

/// 几个线程同时要同一对，只建一份。
#[test]
fn library_models_build_once_across_threads() {
    let library = cache_library();
    let resolved = library.resolve(&data::portra().id, &data::endura().id);
    let models: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| library.model(&resolved).unwrap()))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(models.iter().all(|m| Arc::ptr_eq(m, &models[0])));
    assert_eq!(library.cached_pairs(), 1);
}

/// 配对的份数有上限，最久没用的先丢；丢了的再要一次照样建得出来。
#[test]
fn cached_pairs_are_bounded() {
    let cache = ModelCache::new(1);
    let pair = |negative, paper| {
        cache
            .pair(negative, paper, crate::film::PrintSurface::Clean)
            .unwrap()
    };
    let first = pair(data::portra(), data::endura());
    let second = pair(data::vision3(), data::endura());
    // 用一下第一对，让第二对变成最久没用的，再挤进第三对。
    assert!(Arc::ptr_eq(&first, &pair(data::portra(), data::endura())));
    pair(data::portra(), data::portra_endura());
    assert_eq!(cache.pair_count(), 2);
    assert!(Arc::ptr_eq(&first, &pair(data::portra(), data::endura())));
    let rebuilt = pair(data::vision3(), data::endura());
    assert!(!Arc::ptr_eq(&second, &rebuilt));
    assert_eq!(second, rebuilt);
}

// ---------------------------------------------------------------------------
// 第 6.4 节 离散误差：表对“不用表、逐点做光谱积分和反解”
// ---------------------------------------------------------------------------

/// 离散误差的阈值（第 6.4 节，按第 6.1 节的量法，10 位码值）。
const MAX_CURVE_DISCRETIZATION: f64 = 0.05;
const MAX_PRINT_DISCRETIZATION: f64 = 0.25;
const MAX_SCAN_DISCRETIZATION: f64 = 0.25;

/// 精确的 L2–L5（不用表）：逐点反解、逐点光谱积分。
struct Exact<'a> {
    model: &'a FilmModel,
    negative: &'a FilmStock,
    paper: &'a FilmStock,
    status_m: [Spectrum; 3],
    status_a: [Spectrum; 3],
    print_weights: [Spectrum; 3],
    view_weights: [Spectrum; 3],
}

impl<'a> Exact<'a> {
    fn new(model: &'a FilmModel, negative: &'a FilmStock, paper: &'a FilmStock) -> Self {
        let light = spectral::blackbody(PRINT_LIGHT_KELVIN);
        let print_weights = std::array::from_fn(|k| {
            let raw: Spectrum =
                std::array::from_fn(|i| 10f64.powf(paper.sensitivity[k][i]) * light[i]);
            let total: f64 = raw.iter().sum();
            raw.map(|w| w / total)
        });
        let d65 = spectral::d65();
        let cmf = spectral::cmf();
        let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
        Self {
            model,
            negative,
            paper,
            status_m: spectral::products(negative.densitometry.responses().unwrap()),
            status_a: spectral::products(paper.densitometry.responses().unwrap()),
            print_weights,
            view_weights: std::array::from_fn(|k| {
                std::array::from_fn(|i| d65[i] * cmf[i][k] / norm)
            }),
        }
    }

    /// 每层在自己的 lg H 上反解，取自己那一层（第 11.1、11.2 节），从表的值开始。
    fn develop(
        &self,
        stock: &FilmStock,
        products: &[Spectrum; 3],
        log_h: [f64; 3],
        table: [f64; 3],
    ) -> [f64; 3] {
        let base = stock.dmin.unwrap_or([0.0; COUNT]);
        let x0 = stock
            .characteristic
            .iter()
            .map(|c| c[0][0])
            .fold(f64::MIN, f64::max);
        let x1 = stock
            .characteristic
            .iter()
            .map(|c| c[c.len() - 1][0])
            .fold(f64::MAX, f64::min);
        let minimum = stock
            .characteristic
            .clone()
            .map(|c| c.iter().map(|p| p[1]).fold(f64::MAX, f64::min));
        std::array::from_fn(|j| {
            let x = log_h[j].clamp(x0, x1);
            let target = std::array::from_fn(|k| {
                internals::curve_at(&stock.characteristic[k], x) - minimum[k]
            });
            internals::invert(products, &stock.dye, &base, target, table).unwrap()[j]
        })
    }

    fn print(&self, c: [f64; 3]) -> [f64; 3] {
        let base = self.negative.dmin.unwrap();
        let density = internals::spectral_density(&base, &self.negative.dye, c);
        let offsets = reference::print_offsets(self.model, &Default::default());
        std::array::from_fn(|k| {
            let s: f64 = (0..COUNT)
                .map(|i| self.print_weights[k][i] * 10f64.powf(-density[i]))
                .sum();
            s.log10() + offsets[k]
        })
    }

    fn view(&self, p: [f64; 3]) -> [f64; 3] {
        let density = internals::spectral_density(&[0.0; COUNT], &self.paper.dye, p);
        let xyz: [f64; 3] = std::array::from_fn(|k| {
            (0..COUNT)
                .map(|i| self.view_weights[k][i] * 10f64.powf(-density[i]))
                .sum()
        });
        let rgb = mat_vec(&self.model.xyz_to_rgb, xyz);
        std::array::from_fn(|k| rgb[k] / self.model.white_rgb[k])
    }

    /// 从负片三层 lg H 走到输出；`tables` 依次是：染料量曲线、印放表、扫描表用表（true）还是精确算。
    fn output(&self, log_h: [f64; 3], tables: [bool; 3]) -> [f64; 3] {
        let model = self.model;
        let c_table = curve_lookup(&model.negative_curve, log_h);
        let c = if tables[0] {
            c_table
        } else {
            self.develop(self.negative, &self.status_m, log_h, c_table)
        };
        let log_h_print = if tables[1] {
            reference::print_exposure(
                model,
                reference::print_offsets(model, &Default::default()),
                c,
            )
        } else {
            self.print(c)
        };
        let p_table = curve_lookup(&model.optical().unwrap().paper_curve, log_h_print);
        let p = if tables[0] {
            p_table
        } else {
            self.develop(self.paper, &self.status_a, log_h_print, p_table)
        };
        if tables[2] {
            scan(model, p).rgb
        } else {
            self.view(p)
        }
    }
}

/// 测试集（第 6.4 节的缩小版）：`grays` 级灰阶（lg H −4 到 1）和 `colors` 个随机的三层曝光（中心在
/// 正常曝光点 −2.0 到 +1.0 lg，每层再各加 ±0.6）。
fn exposures(log_h_ref: f64, grays: usize, colors: usize) -> Vec<[f64; 3]> {
    let mut out: Vec<[f64; 3]> = (0..grays)
        .map(|i| [-4.0 + 5.0 * i as f64 / (grays - 1) as f64; 3])
        .collect();
    for n in 0..colors as u32 {
        let center = log_h_ref - 2.0 + 3.0 * uniform01(n * 4);
        out.push(std::array::from_fn(|k| {
            center - 0.6 + 1.2 * uniform01(n * 4 + 1 + k as u32)
        }));
    }
    out
}

fn worst_code_difference(exact: &Exact<'_>, set: &[[f64; 3]], tables: [bool; 3]) -> f64 {
    set.iter()
        .map(|&log_h| {
            let a = exact.output(log_h, [false; 3]);
            let b = exact.output(log_h, tables);
            (0..3)
                .map(|k| (code(a[k]) - code(b[k])).abs())
                .fold(0.0, f64::max)
        })
        .fold(0.0, f64::max)
}

fn check_discretization(grays: usize, colors: usize) {
    let model = data::first_pair();
    let exact = Exact::new(model, data::portra(), data::endura());
    let set = exposures(model.log_h_ref, grays, colors);
    for (label, tables, limit) in [
        (
            "染料量曲线 4096 点",
            [true, false, false],
            MAX_CURVE_DISCRETIZATION,
        ),
        ("印放表 33³", [false, true, false], MAX_PRINT_DISCRETIZATION),
        (
            "扫描表 65³（lg XYZ）",
            [false, false, true],
            MAX_SCAN_DISCRETIZATION,
        ),
        ("三张表都用", [true, true, true], 1.0),
    ] {
        let worst = worst_code_difference(&exact, &set, tables);
        eprintln!(
            "离散误差 {label}（{grays} 级灰阶 + {colors} 个颜色）：最大 {worst:.3} 个码值，阈值 {limit}"
        );
        assert!(worst <= limit, "{label}");
    }
}

/// 离散误差（第 6.4 节）：平时跑缩小的测试集。
#[test]
fn discretization_errors() {
    check_discretization(201, 1500);
}

/// 离散误差，规格第 6.4 节的测试集大小（6001 级灰阶、20 万个颜色）。慢，平时不跑：
/// `cargo test -p spektrum-core --release --lib -- --ignored discretization_full --nocapture`。
#[test]
#[ignore = "测量，慢"]
fn discretization_full() {
    check_discretization(6001, 200_000);
}

/// D65 下反射率 1 的颜色就是片基白（光谱重建和扫描用同一个白，第 4.1、15 节）。
#[test]
fn white_points_agree() {
    let model = data::first_pair();
    let colorimetry = Colorimetry::new();
    let rgb = mat_vec(&model.xyz_to_rgb, colorimetry.white_xyz);
    assert_eq!(rgb, model.white_rgb);
}

/// 规格 19.3：化学扩散的算法误差（对不截断的高斯）在引擎 MTF 里合多少百分点。全部负片 × 几个渲染宽度和
/// 画幅；MTF 的线性化公式同 19.3。
#[test]
fn dir_blur_error_in_engine_mtf_is_small() {
    use std::f64::consts::{PI, TAU};

    const MAX_POINTS: f64 = 0.2;
    /// 测正弦的一行：两头去掉 `MARGIN`，中间 `WINDOW` 个像素上频率是 1 / WINDOW 的整数倍。
    const WINDOW: usize = 1200;

    let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut camera_films: Vec<FilmStock> = std::fs::read_dir(&films)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().is_some_and(|e| e == "toml") && !path.ends_with("stocks.toml")
        })
        .map(|path| FilmStock::from_toml(&std::fs::read_to_string(path).unwrap()).unwrap())
        .filter(|stock| stock.spatial.is_some())
        .collect();
    camera_films.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(camera_films.len(), 26, "23 款彩色 + 3 款黑白（第 22 节）");

    let mut worst = (0.0f64, String::new());
    for stock in &camera_films {
        let spatial_params = stock.spatial.unwrap();
        let curve = if stock.kind.is_bw_negative() {
            crate::film::bw::bw_density_curve(stock)
        } else {
            internals::dye_curve(stock).unwrap()
        };
        let is_rev = stock.kind.is_reversal();
        let c_max = internals::max_dye_amounts(&curve);
        let x = stock.exposure.unwrap().log_h_ref;
        let beta: [f64; 3] = std::array::from_fn(|k| {
            let r_at = |dx: f64| {
                let c = curve_lookup(&curve, [x + dx; 3])[k];
                if is_rev {
                    (1.0 - c / c_max[k]).clamp(0.0, 1.0)
                } else {
                    (c / c_max[k]).clamp(0.0, 1.0)
                }
            };
            ((r_at(0.005) - r_at(-0.005)) / 0.01).abs()
        });
        let mut stock_worst = 0.0f64;
        for (width, frame) in [
            (1536, Frame::F135),
            (2560, Frame::F135),
            (6000, Frame::F135),
            (8192, Frame::F135),
            (11_648, Frame::F135),
            (8192, Frame::F6x6),
            (2560, Frame::F6x9),
            (2560, Frame::Half),
            (8192, Frame::Half),
            (1536, Frame::Super16),
            (2560, Frame::Super16),
            (8192, Frame::Super16),
        ] {
            let px_um = spatial::pixel_um(Size::new(width, 1), frame);
            let sigma = spatial_params.dir_sigma_um.map(|s| s / px_um);
            let blur = spatial::DirBlur::new(sigma);
            let margin = blur.halo() + 8;
            let n = WINDOW + 2 * margin;
            for i in (2..=WINDOW / 2).step_by(WINDOW / 50) {
                let f = i as f64 / WINDOW as f64;
                let src: Vec<[f64; 3]> = (0..n).map(|x| [(TAU * f * x as f64).cos(); 3]).collect();
                let out = spatial::dir_blur(&src, Size::new(n as u32, 1), &blur);
                let response: [f64; 3] = std::array::from_fn(|k| {
                    (margin..margin + WINDOW)
                        .map(|x| out[x][k] * (TAU * f * x as f64).cos())
                        .sum::<f64>()
                        * 2.0
                        / WINDOW as f64
                        * if i == WINDOW / 2 { 0.5 } else { 1.0 }
                });
                // 第 24.2 节解耦 DIR：只有对角项 A_jj 经化学扩散，且不再出现全局分母 1 - gain。
                for (j, row) in spatial_params.dir_matrix.iter().enumerate() {
                    let r = TAU * spatial_params.scatter_um[j] / px_um * f;
                    let optical = 1.0 / (1.0 + r * r);
                    let exact = (-2.0 * PI * PI * sigma[j] * sigma[j] * f * f).exp();
                    // σ 不到 2 px 的直接卷积和连续高斯的差来自像素采样本身，不是截断或降采样。
                    let exact = if sigma[j] < 2.0 { response[j] } else { exact };
                    let error = row[j] * beta[j] * optical * (response[j] - exact);
                    stock_worst = stock_worst.max(100.0 * error.abs());
                }
            }
        }
        eprintln!(
            "{}：化学扩散的误差在引擎 MTF 里最大 {stock_worst:.3} 个百分点",
            stock.id
        );
        if stock_worst > worst.0 {
            worst = (stock_worst, stock.id.clone());
        }
    }
    eprintln!("最大 {:.3}（{}），阈值 {MAX_POINTS}", worst.0, worst.1);
    assert!(worst.0 <= MAX_POINTS);
}

/// 规格第 21.1 节（2026-12-04 修订 D-39）：反转片三层锚点只是曝光轴上的逐层平移（相当于镜头前一片 CC
/// 滤镜）——染料量曲线（特性曲线形状、Dmin、Dmax）一点不变，L1 的第 k 层 lg H 正好多 δ_k；大面积中灰上
/// DIR 和沿错开的中灰建的前向中性补偿严格抵消；仓库里的反转片包 0 档中灰输出 (0.18, 0.18, 0.18)。
#[test]
fn reversal_layer_shift_is_exposure_axis_translation() {
    let shifted = data::synthetic_reversal();
    let delta = shifted.exposure.unwrap().layer_shift;
    assert_ne!(delta, [0.0; 3], "合成反转片要带三层平移");
    let mut plain = shifted.clone();
    plain.exposure.as_mut().unwrap().layer_shift = [0.0; 3];
    let m_shift = data::synthetic_reversal_model();
    let m_plain = FilmModel::build_reversal(&plain).unwrap();

    // 1. 染料量曲线逐位相同：曲线形状、最高和最低密度都不随锚点动。
    assert_eq!(m_shift.negative_curve.range, m_plain.negative_curve.range);
    assert_eq!(m_shift.negative_curve.values, m_plain.negative_curve.values);
    assert_eq!(m_shift.c_max, m_plain.c_max);
    // 片基白（c = 0，Dmin）和最暗处（c = c_max，Dmax）扫出来一样。
    for c in [[0.0; 3], m_plain.c_max] {
        assert_eq!(scan(m_shift, c).rgb, scan(&m_plain, c).rgb);
    }

    // 2. L1：任意颜色第 k 层的 lg H 正好多 δ_k（锚点 = log_h_ref + δ_k）。
    assert_eq!(
        m_shift.log_h_anchors(),
        std::array::from_fn(|k| m_shift.log_h_ref + delta[k])
    );
    for x in [[0.18; 3], [0.02, 0.3, 0.7], [1.5, 0.4, 0.05]] {
        let a = reference::negative_exposure(m_shift, 0.3, x);
        let b = reference::negative_exposure(&m_plain, 0.3, x);
        for k in 0..3 {
            assert!(
                (a[k] - b[k] - delta[k]).abs() < 1e-12,
                "{x:?} 第 {k} 层：{} − {} ≠ {}",
                a[k],
                b[k],
                delta[k]
            );
        }
    }

    // 3. 大面积中灰（−3 到 +3 档）：走 DIR 的冲洗等于直接查染料量曲线（补偿表只有 4096 点的插值微差）。
    let mut worst = 0.0f64;
    for n in 0..=24 {
        let stops = -3.0 + 0.25 * f64::from(n);
        let lh = reference::negative_exposure(m_shift, 0.0, [MIDDLE_GRAY * stops.exp2(); 3]);
        let developed = reference::develop_uniform_patch(m_shift, lh);
        let direct = curve_lookup(&m_shift.negative_curve, lh);
        for k in 0..3 {
            worst = worst.max((developed[k] - direct[k]).abs());
        }
    }
    eprintln!("三层错开时大面积中灰的 DIR 残差：最大 {worst:.2e}（阈值 1e-6）");
    assert!(worst < 1e-6);

    // 4. 仓库里的反转片包：0 档 18% 灰在片基白归一下输出 (0.18, 0.18, 0.18)（D65 视觉中性、亮度 0.18）。
    //    锚点写 6 位小数，输出差在 10⁻⁵ 以内。
    for model in [data::velvia50_model(), data::provia100f_model()] {
        assert_ne!(model.layer_shift, [0.0; 3], "{}", model.negative);
        let lh = reference::negative_exposure(model, 0.0, [MIDDLE_GRAY; 3]);
        let rgb = scan(model, reference::develop_uniform_patch(model, lh)).rgb;
        eprintln!("{} 中灰 RGB {rgb:.7?}", model.negative);
        for v in rgb {
            assert!(
                (v - MIDDLE_GRAY).abs() < 1e-5,
                "{}：{rgb:?}",
                model.negative
            );
        }
    }
}

/// 规格第 21 节（D-39）：反转片递减特性曲线反向续接反解、DIR 正号物理方向（均匀灰阶不变、边缘锐化、
/// 色彩增饱和）以及离散误差测试。
#[test]
fn reversal_curve_inversion_dir_and_discretization() {
    let stock = data::synthetic_reversal();
    let model = data::synthetic_reversal_model();
    assert!(model.is_direct_scan());

    // 1. 递减染料量曲线：右端（高曝光）是 0，从左到右单调递减，任意点代回 Status A 残差 < 1e-10。
    let curve = &model.negative_curve;
    let last = curve.values.len() - 1;
    for j in 0..3 {
        assert!(
            curve.values[last][j].abs() < 1e-12,
            "高曝光端应为 0：{}",
            curve.values[last][j]
        );
        assert!(curve.values[0][j] > 2.5, "低曝光端应达高密度");
        for pair in curve.values.windows(2) {
            assert!(
                pair[1][j] <= pair[0][j] + 1e-12,
                "反转片染料量曲线应单调递减：{pair:?}"
            );
        }
    }
    let products = spectral::products(stock.densitometry.responses().unwrap());
    let base = stock.dmin.unwrap_or([0.0; COUNT]);
    let base_density = internals::integral_densities(&products, &base);
    let minimum = stock
        .characteristic
        .clone()
        .map(|c| c.iter().map(|p| p[1]).fold(f64::MAX, f64::min));
    for n in [0, 500, 2048, 3500, 4095] {
        let x = internals::curve_x(curve.range, n);
        let density = internals::integral_densities(
            &products,
            &internals::spectral_density(&base, &stock.dye, curve.values[n]),
        );
        for k in 0..3 {
            let target = internals::curve_at(&stock.characteristic[k], x) - minimum[k];
            assert!(
                (density[k] - base_density[k] - target).abs() < 1e-10,
                "反转片第 {n} 点通道 {k} 残差超限"
            );
        }
    }

    // 2. DIR 均匀灰阶不变性（s_dir = 0, 0.5, 1.0, 2.0）。
    for stops in [-2.0f64, -1.0, 0.0, 1.0, 2.0] {
        let gray = MIDDLE_GRAY * stops.exp2();
        let lh = reference::negative_exposure(model, 0.0, [gray; 3]);
        let c0 = reference::develop_uniform_patch_dir(model, 0.0, lh, None);
        for s_dir in [0.5, 1.0, 2.0] {
            let c = reference::develop_uniform_patch_dir(model, s_dir, lh, None);
            for k in 0..3 {
                assert!(
                    (c[k] - c0[k]).abs() < 1e-5,
                    "反转片均匀灰阶 DIR 不应漂移：stops={stops} s_dir={s_dir} ch={k}"
                );
            }
        }
    }

    // 3. DIR 边缘锐化方向（规格 21.3）：亮暗阶跃边界上，亮侧染料更少（更透亮），暗侧染料更多（更暗）。
    // 宽度 4096 px（135 画幅 8.79 μm/px），使 σ_dir = 28 μm 约合 3.2 px 形成明显化学扩散。
    let width = 4096u32;
    let mid = (width / 2) as usize;
    let step_pixels: Vec<[f64; 3]> = (0..width)
        .map(|x| if x < width / 2 { [0.04; 3] } else { [0.60; 3] })
        .collect();
    let params_no_dir = reference::FilmParams::pixel_only();
    let params_dir = reference::FilmParams {
        no_dir: false,
        ..params_no_dir
    };
    let img_no_dir =
        reference::apply_image(model, &params_no_dir, Size::new(width, 1), &step_pixels);
    let img_dir = reference::apply_image(model, &params_dir, Size::new(width, 1), &step_pixels);
    // 边缘两侧（暗侧 mid - 2，亮侧 mid + 1）：开启 DIR 应使暗侧更暗、亮侧更亮。
    assert!(
        img_dir[mid - 2][1] < img_no_dir[mid - 2][1] - 1e-3,
        "反转片 DIR 暗侧应明显更暗：dir={} no_dir={}",
        img_dir[mid - 2][1],
        img_no_dir[mid - 2][1]
    );
    assert!(
        img_dir[mid + 1][1] > img_no_dir[mid + 1][1] + 1e-3,
        "反转片 DIR 亮侧应明显更亮：dir={} no_dir={}",
        img_dir[mid + 1][1],
        img_no_dir[mid + 1][1]
    );

    // 4. DIR 层间色彩增强（IIE）方向（规格 21.3）：一层曝光多、另两层一样少的纯色块，开启 DIR 后曝光多的那层
    //    染料减少（更透），另两层染料增加。方向是层曝光的性质，所以按层曝光造纯色（三原色、五档）。
    for (hi, lo) in [
        (0.5, 0.05),
        (0.5, 0.02),
        (0.4, 0.1),
        (0.18, 0.05),
        (1.0, 0.18),
    ] {
        let h = reference::negative_exposure(model, 0.0, [hi; 3]);
        let l = reference::negative_exposure(model, 0.0, [lo; 3]);
        for j in 0..3 {
            let lh: [f64; 3] = std::array::from_fn(|k| if k == j { h[k] } else { l[k] });
            let c0 = reference::develop_uniform_patch_dir(model, 0.0, lh, None);
            let c1 = reference::develop_uniform_patch(model, lh);
            for k in 0..3 {
                assert!(
                    (c1[k] < c0[k]) == (k == j),
                    "第 {j} 层曝光多（{hi}/{lo}）：第 {k} 层染料 {c0:?} -> {c1:?}"
                );
            }
        }
    }
    //    RGB 纯红块：开启 DIR 后青染料减少（红更透），品红、黄染料增加（绿、蓝吸收更强）。
    let lh_red = reference::negative_exposure(model, 0.0, [0.50, 0.05, 0.05]);
    let c_red_0 = reference::develop_uniform_patch_dir(model, 0.0, lh_red, None);
    let c_red_1 = reference::develop_uniform_patch(model, lh_red);
    assert!(
        c_red_1[0] < c_red_0[0],
        "纯红块青染料应减少：{c_red_0:?} -> {c_red_1:?}"
    );
    assert!(
        c_red_1[1] > c_red_0[1],
        "纯红块品红染料应增加：{c_red_0:?} -> {c_red_1:?}"
    );
    assert!(
        c_red_1[2] > c_red_0[2],
        "纯红块黄染料应增加：{c_red_0:?} -> {c_red_1:?}"
    );

    // 5. 反转片离散误差（4096 点曲线表 + 65³ 透射扫描表 vs 逐点精确反解和光谱积分）。
    let d65 = spectral::d65();
    let cmf = spectral::cmf();
    let norm: f64 = (0..COUNT).map(|i| d65[i] * cmf[i][1]).sum();
    let view_weights: [Spectrum; 3] =
        std::array::from_fn(|k| std::array::from_fn(|i| d65[i] * cmf[i][k] / norm));
    let exact_view = |c: [f64; 3]| -> [f64; 3] {
        let density = internals::spectral_density(&base, &stock.dye, c);
        let xyz: [f64; 3] = std::array::from_fn(|k| {
            (0..COUNT)
                .map(|i| view_weights[k][i] * 10f64.powf(-density[i]))
                .sum()
        });
        let rgb = mat_vec(&model.xyz_to_rgb, xyz);
        std::array::from_fn(|k| rgb[k] / model.white_rgb[k])
    };
    let [x0, x1] = curve.range;
    let exact_develop = |log_h: [f64; 3], init: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|j| {
            let x = log_h[j].clamp(x0, x1);
            let target = std::array::from_fn(|k| {
                internals::curve_at(&stock.characteristic[k], x) - minimum[k]
            });
            internals::invert(&products, &stock.dye, &base, target, init).unwrap()[j]
        })
    };
    let set = exposures(model.log_h_ref, 201, 1500);
    let mut worst_curve = 0.0f64;
    let mut worst_scan = 0.0f64;
    let mut worst_both = 0.0f64;
    for &lh in &set {
        let c_tab = curve_lookup(curve, lh);
        let c_ex = exact_develop(lh, c_tab);
        let rgb_ex = exact_view(c_ex);
        let rgb_curve = exact_view(c_tab);
        let rgb_scan = scan(model, c_ex).rgb;
        let rgb_both = scan(model, c_tab).rgb;
        for k in 0..3 {
            let ce = code(rgb_ex[k]);
            worst_curve = worst_curve.max((ce - code(rgb_curve[k])).abs());
            worst_scan = worst_scan.max((ce - code(rgb_scan[k])).abs());
            worst_both = worst_both.max((ce - code(rgb_both[k])).abs());
        }
    }
    eprintln!(
        "反转片离散误差：曲线={worst_curve:.3}（≤ {MAX_CURVE_DISCRETIZATION}），扫描表={worst_scan:.3}（≤ {MAX_SCAN_DISCRETIZATION}），总计={worst_both:.3}（≤ 1.0）"
    );
    assert!(worst_curve <= MAX_CURVE_DISCRETIZATION);
    assert!(worst_scan <= MAX_SCAN_DISCRETIZATION);
    assert!(worst_both <= 1.0);
}

/// 规格第 21.6 节：反转片温和 SDR 高光肩部滚降的数学性质（拐点 0.82 以下逐位不变、C² 连续、
/// 严格单调且 < 1.0、f(1.0) ≈ 0.9473）。
#[test]
fn reversal_shoulder_properties() {
    use crate::film::{REVERSAL_SHOULDER_HEADROOM, REVERSAL_SHOULDER_KNEE, reversal_shoulder};

    // 拐点以下逐位不变（包括负值与 0.18 中灰）。
    for x in [
        -0.25,
        0.0,
        0.18,
        0.5,
        0.819_999_999_999,
        REVERSAL_SHOULDER_KNEE,
    ] {
        let out = reversal_shoulder([x, x, x]);
        assert_eq!(out[0].to_bits(), x.to_bits(), "x={x} 应逐位不变");
    }
    // f(1.0) = 0.82 + 0.18 / sqrt(2) ≈ 0.94727922。
    let at_one = reversal_shoulder([1.0; 3])[0];
    let expected_one = REVERSAL_SHOULDER_KNEE + REVERSAL_SHOULDER_HEADROOM / 2f64.sqrt();
    assert!((at_one - expected_one).abs() < 1e-14);
    assert!(at_one > 0.94 && at_one < 0.95);

    // 拐点右侧一阶导数为 1、二阶导数为 0（C² 连续：f(k+u) = k + u − u³/(2h²) + …），且全范围严格递增、< 1.0。
    let h = 1e-5;
    let y0 = reversal_shoulder([REVERSAL_SHOULDER_KNEE; 3])[0];
    let y1 = reversal_shoulder([REVERSAL_SHOULDER_KNEE + h; 3])[0];
    let y2 = reversal_shoulder([REVERSAL_SHOULDER_KNEE + 2.0 * h; 3])[0];
    let slope = (y1 - y0) / h;
    let curv = (y2 - 2.0 * y1 + y0) / (h * h);
    let expected_curv = -3.0 * h / (REVERSAL_SHOULDER_HEADROOM * REVERSAL_SHOULDER_HEADROOM);
    assert!((slope - 1.0).abs() < 1e-6, "一阶导数应为 1：{slope}");
    assert!(
        (curv - expected_curv).abs() < 1e-4 && curv.abs() < 1e-3,
        "二阶导数趋于 0：实测 {curv}，解析近似 {expected_curv}"
    );

    let mut prev = y0;
    for &x in &[0.85, 0.9, 1.0, 1.5, 3.0, 10.0, 100.0] {
        let v = reversal_shoulder([x; 3])[0];
        assert!(
            v > prev && v < 1.0,
            "应严格单调且 < 1：x={x} prev={prev} v={v}"
        );
        prev = v;
    }
}

/// 规格第 23 节：彩色负片底片直扫的物理性质（未曝光片基精确归 0、中灰精确归 0.18、
/// 33³ 去串色表离散误差 ≤ 0.05 个 10 位码值、印放曝光/CMY 方向一致、标准与柔顺对比、
/// P0-5 低密度颗粒防偏置包络确保 c = 0 零漂移）。
#[test]
fn direct_neg_scan_properties_and_discretization() {
    use crate::film::direct_scan::{self, DirectScanProfile};
    use crate::film::{FilmParams, MIDDLE_GRAY};

    let stock = data::portra();
    let m_std = data::portra_direct_scan_standard();
    let m_soft = data::portra_direct_scan_soft();
    let dns_std = m_std.direct_neg_scan().unwrap();

    // 1. 中性单位增益验证：单位密度 (1, 1, 1) 精确满足 D_scan = (1, 1, 1)，其余中性密度受 22 nm
    //    窄带多色 Beer–Lambert 微弯影响偏差在 2e-3 以内。
    let channels = direct_scan::scanner_channels();
    let ref_dyes = direct_scan::reference_dyes();
    let zero = [0.0; COUNT];
    let u_one = internals::invert(channels, ref_dyes, &zero, [1.0; 3], [1.0; 3]).unwrap();
    for k in 0..3 {
        assert!(
            (u_one[k] - 1.0).abs() < 1e-11,
            "单位中性增益偏移：u={u_one:?}"
        );
    }
    for d in [0.25, 0.75, 1.5] {
        let u = internals::invert(channels, ref_dyes, &zero, [d; 3], [d; 3]).unwrap();
        for k in 0..3 {
            assert!((u[k] - d).abs() < 6e-3, "中性增益偏差过大：d={d} u={u:?}");
        }
    }

    // 2. c = 0（未曝光片基）精确归 0，0 档中灰精确归 0.18（标准与柔顺均成立）。
    for model in [m_std, m_soft] {
        let offsets = reference::print_offsets(model, &FilmParams::default());
        let at_zero = reference::print_pixel(model, offsets, [0.0; 3]);
        for ch in at_zero {
            assert!(ch.abs() < 1e-12, "未曝光片基应归 0：{at_zero:?}");
        }
        let mid = reference::trace(model, &FilmParams::default(), [MIDDLE_GRAY; 3]).rgb;
        for ch in mid {
            assert!((ch - MIDDLE_GRAY).abs() < 1e-12, "中灰应为 0.18：{mid:?}");
        }
    }

    // 3. 暗房参数方向一致：print_exposure > 0 变暗，cyan/magenta/yellow > 0 使对应 R/G/B 变亮。
    let p_dark = FilmParams {
        print_exposure: 1.0,
        ..Default::default()
    };
    let dark = reference::trace(m_std, &p_dark, [MIDDLE_GRAY; 3]).rgb;
    assert!(dark[1] < MIDDLE_GRAY - 0.05, "印放曝光 +1 应变暗：{dark:?}");
    for (k, filters) in [
        (0, [20.0, 0.0, 0.0]),
        (1, [0.0, 20.0, 0.0]),
        (2, [0.0, 0.0, 20.0]),
    ] {
        let p = FilmParams {
            filters,
            ..Default::default()
        };
        let shifted = reference::trace(m_std, &p, [MIDDLE_GRAY; 3]).rgb;
        assert!(
            shifted[k] > MIDDLE_GRAY + 0.05,
            "滤色通道 {k} 增大应使对应通道变亮：{shifted:?}"
        );
    }

    // 4. 标准反差 > 柔顺反差：−2 EV 暗部标准更深，+2 EV 亮部标准更亮。
    let dark_std = reference::trace(m_std, &FilmParams::default(), [MIDDLE_GRAY * 0.25; 3]).rgb[1];
    let dark_soft =
        reference::trace(m_soft, &FilmParams::default(), [MIDDLE_GRAY * 0.25; 3]).rgb[1];
    let hi_std = reference::trace(m_std, &FilmParams::default(), [MIDDLE_GRAY * 4.0; 3]).rgb[1];
    let hi_soft = reference::trace(m_soft, &FilmParams::default(), [MIDDLE_GRAY * 4.0; 3]).rgb[1];
    assert!(
        dark_std < dark_soft,
        "标准暗部应更扎实：{dark_std} vs {dark_soft}"
    );
    assert!(
        hi_std > hi_soft,
        "标准亮部反差应高于柔顺：{hi_std} vs {hi_soft}"
    );

    // 5. 33³ 去串色表离散误差（相对逐点精确光谱牛顿反解）≤ 0.05 个 10 位码值。
    let offsets = reference::print_offsets(m_std, &FilmParams::default());
    let set = exposures(m_std.log_h_ref, 307, 600);
    let mut worst_code = 0.0f64;
    for &lh in &set {
        let c = curve_lookup(&m_std.negative_curve, lh);
        let u_exact = direct_scan::unmix_exact(stock, c).unwrap();
        let u_lut = reference::direct_neg_unmix(m_std, c);
        let rgb_exact = dns_std.tone_map(offsets, u_exact);
        let rgb_lut = dns_std.tone_map(offsets, u_lut);
        for k in 0..3 {
            worst_code = worst_code.max((code(rgb_exact[k]) - code(rgb_lut[k])).abs());
        }
    }
    eprintln!("底片直扫 33³ 去串色表离散误差：{worst_code:.4} 个 10 位码值（阈值 0.05）");
    assert!(worst_code <= 0.05);

    // 6. P0-5 防偏置验证：全黑输入（c = 0）开启颗粒后，经底片直扫输出仍严格为 0（零截断色偏）。
    let dark_size = Size::new(64, 64);
    let black = vec![[0.0; 3]; dark_size.pixels() as usize];
    let p_grain = FilmParams {
        grain: 1.0,
        ..FilmParams::pixel_only()
    };
    let out_black = reference::apply_image(m_std, &p_grain, dark_size, &black);
    let max_black = out_black
        .iter()
        .flat_map(|px| px.iter().copied())
        .fold(0.0f64, f64::max);
    assert!(
        max_black < 1e-12,
        "P0-5：全黑输入经低密度颗粒包络 + 底片直扫应严格为 0，实测 {max_black}"
    );
    // 500T 在 −3 EV 极暗灰下开启颗粒与关闭颗粒的均值差极小（无偏蓝雾化）。
    let m_500t =
        FilmModel::build_direct_neg_scan(data::vision3_500t(), DirectScanProfile::Standard)
            .unwrap();
    let shadow_gray = vec![[MIDDLE_GRAY * (-3.0f64).exp2(); 3]; dark_size.pixels() as usize];
    let p_no_grain = FilmParams {
        grain: 0.0,
        ..p_grain
    };
    let out_nog = reference::apply_image(&m_500t, &p_no_grain, dark_size, &shadow_gray);
    let out_g = reference::apply_image(&m_500t, &p_grain, dark_size, &shadow_gray);
    let mean = |img: &[[f64; 3]]| -> [f64; 3] {
        let n = img.len() as f64;
        std::array::from_fn(|k| img.iter().map(|p| p[k]).sum::<f64>() / n)
    };
    let mg = mean(&out_g);
    let mn = mean(&out_nog);
    for k in 0..3 {
        assert!(
            (mg[k] - mn[k]).abs() < 0.002,
            "P0-5：500T −3EV 暗部颗粒均值偏移过大：grain={mg:?} no_grain={mn:?}"
        );
    }
}

/// 规格第 24.2–24.3 节（Phase 2）：DIR 前向中性补偿严格灰阶不变性，
/// 以及富士第 4 青感捐助层在全部场景光源下的曝光精度与红层抑制物理方向。
#[test]
fn dir_neutral_comp_and_fuji_donor_properties() {
    use crate::film::DonorSpatial;
    use crate::film::bw::BwFilter;

    // 1. 构造含第 4 青感捐助层（峰值 490 nm）的合成负片。
    let mut donor_stock = data::portra().clone();
    donor_stock.id = "test-fuji-donor".into();
    let cl_sens: Spectrum = std::array::from_fn(|i| {
        let lam = 380.0 + 5.0 * i as f64;
        let d = (lam - 490.0) / 22.0;
        0.3 - 0.5 * d * d
    });
    donor_stock.donor_sensitivity = Some(cl_sens);
    donor_stock.spatial.as_mut().unwrap().donor = Some(DonorSpatial {
        weights: [0.25, 0.0, 0.0],
    });
    let mut no_donor_stock = donor_stock.clone();
    no_donor_stock.donor_sensitivity = None;
    no_donor_stock.spatial.as_mut().unwrap().donor = None;

    let m_donor = FilmModel::build(&donor_stock, data::endura()).unwrap();
    let m_nodonor = FilmModel::build(&no_donor_stock, data::endura()).unwrap();
    assert!(m_donor.has_donor);
    assert!(!m_nodonor.has_donor);

    // 2. 前向中性补偿：负片、反转片与含第 4 层负片在均匀灰阶上，任意 s_dir 染料量精确不变（< 1e-6，
    //    仅含 4096 点中性补偿表的二阶插值微差）。
    let m_rev = FilmModel::build_reversal(data::synthetic_reversal()).unwrap();
    for model in [&m_donor, &m_nodonor, &m_rev] {
        for stops in [-2.5f64, -1.0, 0.0, 1.0, 2.5] {
            let gray = MIDDLE_GRAY * stops.exp2();
            let lh4 =
                reference::negative_exposure_with_donor(model, 0.0, BwFilter::None, [gray; 3]);
            let lh = [lh4[0], lh4[1], lh4[2]];
            let lh_cl = model.has_donor.then_some(lh4[3]);
            let c0 = reference::develop_uniform_patch_dir(model, 0.0, lh, lh_cl);
            for s_dir in [0.5, 1.0, 1.8, 2.0] {
                let c = reference::develop_uniform_patch_dir(model, s_dir, lh, lh_cl);
                for k in 0..3 {
                    assert!(
                        (c[k] - c0[k]).abs() < 1e-6,
                        "前向中性补偿应精确保持均匀灰阶不变：{} stops={stops} s_dir={s_dir} ch={k} diff={}",
                        model.negative,
                        (c[k] - c0[k]).abs()
                    );
                }
            }
        }
    }

    // 3. 第 4 青感捐助层的中灰曝光与直接光谱积分一致（≤ 1e-9 lg H）：平坦的反射率给出正常曝光点。
    let lh_gray_cl =
        reference::negative_exposure_with_donor(&m_donor, 0.0, BwFilter::None, [MIDDLE_GRAY; 3])[3];
    assert!(
        (lh_gray_cl - m_donor.log_h_ref).abs() < 1e-9,
        "第 4 层中灰 lg H 应在正常曝光点：{lh_gray_cl} vs {}",
        m_donor.log_h_ref
    );

    // 4. 第 4 层物理方向：青绿色块中 CL 强曝光抑制红层显影，使青染料量明显下降；绿/蓝层几乎不受影响。
    let cyan_patch = [0.05, 0.45, 0.40];
    let lh4_c = reference::negative_exposure_with_donor(&m_donor, 0.0, BwFilter::None, cyan_patch);
    let lh_c = [lh4_c[0], lh4_c[1], lh4_c[2]];
    let lh_cl_c = lh4_c[3];
    assert!(
        lh_cl_c > lh_c[0] + 0.3,
        "青绿色块中第 4 青感层曝光应明显高于红层：lh={lh_c:?} lh_cl={lh_cl_c}"
    );
    let c_with_donor = reference::develop_uniform_patch_with_donor(&m_donor, lh_c, Some(lh_cl_c));
    let c_without_donor = reference::develop_uniform_patch(&m_nodonor, lh_c);
    assert!(
        c_with_donor[0] < c_without_donor[0] - 0.005,
        "第 4 层应对青绿色块的红层产生明显抑制：{c_without_donor:?} -> {c_with_donor:?}"
    );
    assert!((c_with_donor[1] - c_without_donor[1]).abs() < 1e-12);
    assert!((c_with_donor[2] - c_without_donor[2]).abs() < 1e-12);
}

/// 规格第 24.2 节：δ = 0（负片）时，沿中灰查表建的补偿表和直接按节点值算的
/// `N_j = Σ_k A_jk a_k + B_j a_G` 在 1e-12 内一致，均匀中灰上 DIR 抑制仍为零。
#[test]
fn neutral_comp_with_zero_shift_matches_node_values() {
    let model = data::first_pair();
    assert_eq!(model.layer_shift, [0.0; 3]);
    let mut spatial = model.spatial;
    spatial.donor = Some(crate::film::DonorSpatial {
        weights: [0.25, 0.0, 0.0],
    });
    let comp = internals::neutral_comp_curve(
        &model.negative_curve,
        model.c_max,
        false,
        &spatial,
        [0.0; 3],
    );
    let mut max_diff = 0.0_f64;
    for (node, n_j) in model.negative_curve.values.iter().zip(&comp.values) {
        let a: [f64; 3] = std::array::from_fn(|k| (node[k] / model.c_max[k]).clamp(0.0, 1.0));
        for j in 0..3 {
            let direct = (0..3).map(|k| spatial.dir_matrix[j][k] * a[k]).sum::<f64>()
                + spatial.donor.unwrap().weights[j] * a[1];
            max_diff = max_diff.max((n_j[j] - direct).abs());
        }
    }
    eprintln!("δ = 0 补偿表对节点值最大差 {max_diff:e}（阈值 1e-12）");
    assert!(max_diff < 1e-12, "{max_diff:e}");

    for stops in [-2.5f64, 0.0, 2.5] {
        let lh = [model.log_h_ref + stops * std::f64::consts::LOG10_2; 3];
        let c0 = reference::develop_uniform_patch_dir(model, 0.0, lh, None);
        let c1 = reference::develop_uniform_patch_dir(model, 1.0, lh, None);
        for k in 0..3 {
            assert!(
                (c1[k] - c0[k]).abs() < 1e-6,
                "stops={stops} ch={k}: {c0:?} {c1:?}"
            );
        }
    }
}

/// 规格第 25.1 节（Phase 3）：VISION 2383 电影正片 LAD (1.09/1.06/1.03) 定时、5400 K 氙灯放映白适应、
/// 暖白清片基与青冷暗部、UV 截止 3 通道窄带加法印片灯及离散误差。
#[test]
fn vision_2383_lad_timing_and_xenon_adaptation() {
    use crate::densitometry::STATUS_A;
    use crate::film::model::additive_printer_light;
    use crate::film::{
        PRINT_FILM_LAD_GROSS, PRINT_FILM_UV_CUTOFF_NM, integral_densities, print_film_lad_dyes,
        spectral, spectral_density,
    };

    // 1. UV 截止 3 通道窄带加法印片灯：400 nm 以下严格归零，红/绿/蓝峰彼此分离
    for ch in 0..3 {
        let light = additive_printer_light(ch);
        for (i, &val) in light.iter().enumerate() {
            if spectral::lambda(i) < PRINT_FILM_UV_CUTOFF_NM {
                assert_eq!(
                    val,
                    0.0,
                    "通道 {ch} 在 {} nm 应 UV 截止",
                    spectral::lambda(i)
                );
            }
        }
        let peak_idx = light
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let peak_nm = spectral::lambda(peak_idx);
        let expected_range = match ch {
            0 => 675.0..=705.0,
            1 => 540.0..=565.0,
            _ => 450.0..=475.0,
        };
        assert!(
            expected_range.contains(&peak_nm),
            "加法灯通道 {ch} 峰值 {peak_nm} nm 不在预期区间 {expected_range:?}"
        );
    }

    // 2. VISION3 250D → VISION 2383：0 EV 中灰精确命中 gross Status A LAD (1.09, 1.06, 1.03)
    let stock_2383 = data::vision_2383();
    let model = data::vision3_2383_model();
    let p_lad = print_film_lad_dyes(stock_2383).unwrap();
    let tr_mid = reference::trace(model, &crate::film::FilmParams::default(), [MIDDLE_GRAY; 3]);
    let mins: [f64; 3] = std::array::from_fn(|k| {
        stock_2383.characteristic[k]
            .iter()
            .map(|p| p[1])
            .fold(f64::MAX, f64::min)
    });
    let products = spectral::products(&STATUS_A);
    let base = stock_2383.dmin.unwrap_or([0.0; spectral::COUNT]);
    let d_net = integral_densities(
        &products,
        &spectral_density(&base, &stock_2383.dye, tr_mid.p),
    );
    for k in 0..3 {
        let gross = d_net[k] + mins[k];
        assert!(
            (gross - PRINT_FILM_LAD_GROSS[k]).abs() < 1e-4,
            "2383 通道 {k} gross Status A = {gross:.6}，目标 {}",
            PRINT_FILM_LAD_GROSS[k]
        );
        assert!(
            (tr_mid.p[k] - p_lad[k]).abs() < 1e-6,
            "2383 通道 {k} 染料量偏差过大"
        );
    }

    // 3. 5400 K 氙灯 Bradford 白适应：LAD 灰片严格中性，清片基暖白 max = 1.0，深暗部青冷
    let mid_rgb = tr_mid.rgb;
    assert!(
        (mid_rgb[0] - mid_rgb[1]).abs() < 2e-4 && (mid_rgb[1] - mid_rgb[2]).abs() < 2e-4,
        "2383 LAD 灰片应严格中性：{mid_rgb:?}"
    );
    assert!(
        (mid_rgb[1] - 0.11).abs() < 0.015,
        "2383 LAD 灰片亮度应约 0.11：{mid_rgb:?}"
    );
    let clear_rgb = reference::scan(model, [0.0; 3]).rgb;
    let clear_max = clear_rgb[0].max(clear_rgb[1]).max(clear_rgb[2]);
    assert!(
        (clear_max - 1.0).abs() < 1e-4,
        "清片基最大通道应为 1.0：{clear_rgb:?}"
    );
    assert!(
        clear_rgb[0] > clear_rgb[2] + 0.08,
        "清片基高光应呈暖白（R > B）：{clear_rgb:?}"
    );
    let dark_rgb = reference::scan(model, p_lad.map(|v| v * 2.2)).rgb;
    assert!(
        dark_rgb[2] > dark_rgb[0],
        "深暗部应呈电影青冷反差（B > R）：{dark_rgb:?}"
    );
}

/// 规格第 25.2 节（Phase 3）：实体反射相纸表面质感（Clean / Glossy / Lustre / Matte），
/// 覆盖彩色相纸与黑白相纸的物理单调性、Clean 逐位不变及 65³ 扫描表离散误差检验。
#[test]
fn print_surface_optics_and_discretization() {
    use crate::film::PrintSurface;

    // 1. 彩色反射相纸：Clean 与 build() 逐位一致；光泽 → 绒面 → 哑光 纸白单调微敛、深暗部单调抬黑
    let m_default = data::default_pair();
    let m_clean =
        FilmModel::build_with_surface(data::portra(), data::supra_endura(), PrintSurface::Clean)
            .unwrap();
    assert_eq!(*m_default, m_clean, "Clean 纸面必须与默认建表逐位一致");

    let mut white_luma = Vec::new();
    let mut black_luma = Vec::new();
    for surface in PrintSurface::ALL {
        let m =
            FilmModel::build_with_surface(data::portra(), data::supra_endura(), surface).unwrap();
        let w = reference::scan(&m, [0.0; 3]).rgb;
        let b = reference::scan(&m, [3.0; 3]).rgb;
        white_luma.push(reference::luminance(w));
        black_luma.push(reference::luminance(b));
        // 核对与精确反射率公式在片基与高密度端一致
        let expected_w = surface.apply_reflectance(1.0);
        assert!(
            (w[1] - expected_w).abs() < 2e-3,
            "彩色相纸 {:?} 纸白偏差：实测 {:?} 预期 {expected_w}",
            surface,
            w
        );
        if surface != PrintSurface::Clean {
            assert!(
                b[1] >= surface.flare() - 1e-4,
                "彩色相纸 {:?} 暗部应不低于眩光底噪：{b:?}",
                surface
            );
        }
    }
    for i in 0..3 {
        assert!(
            white_luma[i] > white_luma[i + 1],
            "纸白应单调微敛：{white_luma:?}"
        );
        assert!(
            black_luma[i] < black_luma[i + 1],
            "暗部眩光应单调抬黑：{black_luma:?}"
        );
    }

    // 2. 彩色 Matte 扫描表离散误差 ≤ 0.25 个 10 位码值
    let m_matte = data::portra_supra_matte_model();
    let paper = data::supra_endura();
    let d65 = spectral::d65();
    let cmf = spectral::cmf();
    let norm: f64 = (0..spectral::COUNT).map(|i| d65[i] * cmf[i][1]).sum();
    let mut worst_code = 0.0f64;
    for r in 0..=10 {
        for g in 0..=10 {
            for b in 0..=10 {
                let p = [
                    m_matte.scan.range[0][1] * r as f64 / 10.0,
                    m_matte.scan.range[1][1] * g as f64 / 10.0,
                    m_matte.scan.range[2][1] * b as f64 / 10.0,
                ];
                let lut_rgb = reference::scan(m_matte, p).rgb;
                let exact_xyz: [f64; 3] = std::array::from_fn(|k| {
                    (0..spectral::COUNT)
                        .map(|i| {
                            let rho0 = 10f64.powf(
                                -(p[0] * paper.dye[0][i]
                                    + p[1] * paper.dye[1][i]
                                    + p[2] * paper.dye[2][i]),
                            );
                            d65[i] * cmf[i][k] * PrintSurface::Matte.apply_reflectance(rho0) / norm
                        })
                        .sum()
                });
                let exact_rgb_raw =
                    crate::input_transform::reference::mat_vec(&m_matte.xyz_to_rgb, exact_xyz);
                let exact_rgb: [f64; 3] =
                    std::array::from_fn(|k| exact_rgb_raw[k] / m_matte.white_rgb[k]);
                for k in 0..3 {
                    let srgb = |v: f64| {
                        let v = v.clamp(0.0, 1.0);
                        if v <= 0.0031308 {
                            12.92 * v
                        } else {
                            1.055 * v.powf(1.0 / 2.4) - 0.055
                        }
                    };
                    worst_code =
                        worst_code.max((srgb(lut_rgb[k]) - srgb(exact_rgb[k])).abs() * 1023.0);
                }
            }
        }
    }
    eprintln!("Matte 65³ 扫描表离散误差：{worst_code:.4} 个 10 位码值（阈值 0.25）");
    assert!(worst_code <= 0.25);

    // 3. 黑白反射相纸：Clean 逐位不变，Matte 柔和抬黑与纸白微敛且 R = G = B 逐位成立
    let bw_clean = data::tri_x_rc_model();
    let bw_matte = data::tri_x_rc_matte_model();
    let params = crate::film::FilmParams::default();
    let off_clean = reference::print_offsets(bw_clean, &params);
    let off_matte = reference::print_offsets(bw_matte, &params);
    assert_eq!(off_clean, off_matte, "黑白切换纸面不改中灰自动平衡");
    let black_clean = reference::bw_print(bw_clean, off_clean, 0.0).reflectance;
    let black_matte = reference::bw_print(bw_matte, off_matte, 0.0).reflectance;
    assert!(
        black_matte > black_clean + 0.02,
        "黑白哑光纸应明显柔和抬黑：{black_clean} -> {black_matte}"
    );
    let high_clean = reference::bw_print(bw_clean, off_clean, 3.0).reflectance;
    let high_matte = reference::bw_print(bw_matte, off_matte, 3.0).reflectance;
    assert!(
        high_matte < high_clean - 0.03,
        "黑白哑光纸白应微敛：{high_clean} -> {high_matte}"
    );
}

/// D-42：验证 `table3_with_threads` 与 `direct_scan::unmix_table_with_threads` 在单线程串行退路
/// （`threads <= 1`，单线程 wasm32 走此路）与多线程并行（`threads = 4`）下的全部节点逐位相同。
#[test]
fn lut3_serial_fallback_matches_parallel_bitwise() {
    let assert_lut_bitwise_eq = |a: &crate::film::Lut3, b: &crate::film::Lut3, label: &str| {
        assert_eq!(a.size, b.size, "{label} size");
        assert_eq!(a.range, b.range, "{label} range");
        assert_eq!(a.nodes.len(), b.nodes.len(), "{label} len");
        for (idx, (na, nb)) in a.nodes.iter().zip(&b.nodes).enumerate() {
            for ch in 0..3 {
                assert_eq!(
                    na[ch].to_bits(),
                    nb[ch].to_bits(),
                    "{label} 节点 {idx} 通道 {ch} 串行与并行不逐位相同"
                );
            }
        }
    };

    // 1. `film/model.rs` 的 `table3_with_threads`（33³ 印放权重模拟与 17³ 扫描模拟）
    let portra = data::portra();
    let paper = data::supra_endura();
    let range = [[0.0, 2.5], [0.0, 2.2], [0.0, 2.8]];
    let light = spectral::blackbody(PRINT_LIGHT_KELVIN);
    let weights: [Spectrum; 3] = std::array::from_fn(|k| {
        let raw: Spectrum = std::array::from_fn(|i| 10f64.powf(paper.sensitivity[k][i]) * light[i]);
        let total: f64 = raw.iter().sum();
        raw.map(|w| w / total)
    });
    let base = portra.dmin.unwrap();
    let base_trans: Spectrum = std::array::from_fn(|i| 10f64.powf(-base[i]));
    let node_fn = |trans: &Spectrum| -> [f64; 3] {
        std::array::from_fn(|k| {
            let sum: f64 = (0..COUNT)
                .map(|i| weights[k][i] * base_trans[i] * trans[i])
                .sum();
            sum.log10()
        })
    };
    let parallel = internals::table3_with_threads(
        crate::film::PRINT_TABLE_SIZE,
        range,
        &portra.dye,
        node_fn,
        4,
    );
    for serial_threads in [0, 1] {
        let serial = internals::table3_with_threads(
            crate::film::PRINT_TABLE_SIZE,
            range,
            &portra.dye,
            node_fn,
            serial_threads,
        );
        assert_lut_bitwise_eq(&serial, &parallel, "table3");
    }

    // 2. `film/direct_scan.rs` 的 `unmix_table_with_threads`（33³ 底片直扫去串色表）
    let neg_curve = internals::dye_curve(portra).unwrap();
    let unmix_range = std::array::from_fn(|j| {
        let mut hi = 0.0f64;
        for row in &neg_curve.values {
            hi = hi.max(row[j]);
        }
        [0.0, hi]
    });
    let unmix_parallel =
        crate::film::direct_scan::unmix_table_with_threads(portra, unmix_range, 4).unwrap();
    for serial_threads in [0, 1] {
        let unmix_serial =
            crate::film::direct_scan::unmix_table_with_threads(portra, unmix_range, serial_threads)
                .unwrap();
        assert_lut_bitwise_eq(&unmix_serial, &unmix_parallel, "direct_scan::unmix_table");
    }
}

/// D-42：验证 `FilmLibrary::add_stocks` 就地增补保留缓存，以及二进制 LUT 缓存导出/注入
/// （含光学印放、纸面质感、反转片、底片直扫）与冷建在 GPU `f32` 域逐位一致，损坏字节安全拒绝。
#[test]
fn library_in_place_add_and_binary_cache_roundtrip() {
    use crate::edit::EditState;
    use crate::film::{DIRECT_SCAN_STANDARD_ID, PrintSurface};

    let lib_a =
        Arc::new(FilmLibrary::new([data::portra().clone(), data::endura().clone()]).unwrap());
    let r0 = lib_a.resolve(&data::portra().id, &data::endura().id);
    let m0 = lib_a.model(&r0).unwrap();

    // 就地增补反转片与第二款相纸，不丢失已建模型且同一 Arc 立即可见。
    let count = lib_a
        .add_stocks([
            data::synthetic_reversal().clone(),
            data::portra_endura().clone(),
        ])
        .unwrap();
    assert_eq!(count, 4);
    assert!(Arc::ptr_eq(&m0, &lib_a.model(&r0).unwrap()));
    assert!(lib_a.get(&data::synthetic_reversal().id).is_some());

    let mut optical_state = EditState::default();
    optical_state.film.stock = data::portra().id.clone();
    optical_state.print.paper = data::endura().id.clone();
    optical_state.print.surface = PrintSurface::Matte;

    let mut rev_state = EditState::default();
    rev_state.film.stock = data::synthetic_reversal().id.clone();

    let mut direct_state = EditState::default();
    direct_state.film.stock = data::portra().id.clone();
    direct_state.print.paper = DIRECT_SCAN_STANDARD_ID.to_string();

    // 在 lib_a 中建表并导出全部条目（按 key 去重）
    let mut exported: Vec<(String, Vec<u8>)> = Vec::new();
    for st in [&optical_state, &rev_state, &direct_state] {
        let all_keys = lib_a.cache_keys_for_state(st);
        let _ = lib_a.model(&lib_a.resolve_state(st)).unwrap();
        assert!(lib_a.is_state_cached(st));
        for key in all_keys {
            if exported.iter().any(|(k, _)| k == &key) {
                continue;
            }
            let blob = lib_a
                .export_cache_entry(&key)
                .unwrap_or_else(|| panic!("应导出缓存项：{key}"));
            exported.push((key, blob));
        }
    }

    // 在全新空 lib_b 中导入缓存，不应再缺失任何键
    let lib_b = FilmLibrary::new([
        data::portra().clone(),
        data::endura().clone(),
        data::synthetic_reversal().clone(),
        data::portra_endura().clone(),
    ])
    .unwrap();
    for (key, blob) in &exported {
        assert!(
            !lib_b.import_cache_entry(key, &blob[..blob.len() - 4]),
            "截断数据应拒绝"
        );
        assert!(
            lib_b.import_cache_entry(key, blob),
            "合法缓存应成功导入：{key}"
        );
    }
    for st in [&optical_state, &rev_state, &direct_state] {
        assert!(lib_b.is_state_cached(st), "导入后应全命中内存缓存");
        let ma = lib_a.model(&lib_a.resolve_state(st)).unwrap();
        let mb = lib_b.model(&lib_b.resolve_state(st)).unwrap();
        // GPU 域（f32）逐位相同
        assert_eq!(ma.negative_curve.range, mb.negative_curve.range);
        for (a, b) in ma
            .negative_curve
            .values
            .iter()
            .zip(&mb.negative_curve.values)
        {
            for ch in 0..3 {
                assert_eq!((a[ch] as f32).to_bits(), (b[ch] as f32).to_bits());
            }
        }
        assert_eq!(ma.scan.size, mb.scan.size);
        for (a, b) in ma.scan.nodes.iter().zip(&mb.scan.nodes) {
            for ch in 0..3 {
                assert_eq!((a[ch] as f32).to_bits(), (b[ch] as f32).to_bits());
            }
        }
        if let (Some(oa), Some(ob)) = (ma.optical(), mb.optical()) {
            assert_eq!(oa.balance, ob.balance);
            for (a, b) in oa.print.nodes.iter().zip(&ob.print.nodes) {
                for ch in 0..3 {
                    assert_eq!((a[ch] as f32).to_bits(), (b[ch] as f32).to_bits());
                }
            }
        }
    }
}
