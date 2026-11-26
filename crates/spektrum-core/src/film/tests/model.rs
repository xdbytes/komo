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
use crate::film::{
    FilmLibrary, FilmModel, FilmStock, Frame, MIDDLE_GRAY, PRINT_LIGHT_KELVIN, SceneLight,
};
use crate::input_transform::reference::mat_vec;
use crate::pipeline::Size;

/// 第一对的正常曝光点：负片染料量（规格 11.2 记的 0.85、0.67、0.89）。
#[test]
fn normal_exposure_dye_amounts() {
    let model = data::first_pair();
    let c = curve_lookup(&model.negative_curve, [model.log_h_ref; 3]);
    eprintln!("Portra 400 正常曝光点 c = {c:?}");
    for (value, expected) in c.iter().zip([0.85, 0.67, 0.89]) {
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
    let pair = |negative, paper| cache.pair(negative, paper).unwrap();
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
        let x = stock.exposure.unwrap().log_h_ref;
        let gamma: [f64; 3] = std::array::from_fn(|k| {
            let at = |dx: f64| curve_lookup(&curve, [x + dx; 3])[k];
            ((at(0.005) - at(-0.005)) / 0.01).abs()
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
                for row in &spatial_params.dir_matrix {
                    let gain: f64 = (0..3).map(|i| row[i] * gamma[i]).sum();
                    let error: f64 = (0..3)
                        .map(|i| {
                            let r = TAU * spatial_params.scatter_um[i] / px_um * f;
                            let optical = 1.0 / (1.0 + r * r);
                            let exact = (-2.0 * PI * PI * sigma[i] * sigma[i] * f * f).exp();
                            // σ 不到 2 px 的直接卷积和连续高斯的差来自像素采样本身，不是截断或降采样。
                            let exact = if sigma[i] < 2.0 { response[i] } else { exact };
                            row[i] * gamma[i] * optical * (response[i] - exact)
                        })
                        .sum();
                    stock_worst = stock_worst.max(100.0 * (error / (1.0 - gain)).abs());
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

/// 规格第 21 节（D-39）：反转片递减特性曲线反向续接反解、DIR 正号物理方向（均匀灰阶不变、边缘锐化、
/// 色彩增饱和）以及离散误差测试。
#[test]
fn reversal_curve_inversion_dir_and_discretization() {
    let stock = data::synthetic_reversal();
    let model = data::synthetic_reversal_model();
    assert!(model.is_direct_scan());
    assert_eq!(model.dir_sign, 1.0);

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
        let lh = reference::negative_exposure(model, SceneLight::Matched, 0.0, [gray; 3]);
        let c0 = reference::develop_uniform_patch(model, 0.0, lh);
        for s_dir in [0.5, 1.0, 2.0] {
            let c = reference::develop_uniform_patch(model, s_dir, lh);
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
    let params_no_dir = reference::FilmParams {
        halation: 0.0,
        dir: 0.0,
        grain: 0.0,
        ..Default::default()
    };
    let params_dir = reference::FilmParams {
        dir: 1.0,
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

    // 4. DIR 层间色彩增强（IIE）方向：纯红块开启 DIR 后，青染料减少（红更透）、品红/黄染料增加（绿蓝吸收更强）。
    let lh_red = reference::negative_exposure(model, SceneLight::Matched, 0.0, [0.50, 0.05, 0.05]);
    let c_red_0 = reference::develop_uniform_patch(model, 0.0, lh_red);
    let c_red_1 = reference::develop_uniform_patch(model, 1.0, lh_red);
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
