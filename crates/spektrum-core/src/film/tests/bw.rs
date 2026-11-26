//! 黑白负片与黑白可变反差相纸（胶片模型规格第 22 节，D-39）：胶片包、镜头滤镜的 TTL 等效、号数插值与中灰
//! 锁定、单色颗粒与中性输出、离散误差，以及 GPU 对 f64 参考的逐级对比（阈值同第 6.3 节，第 22.9 节）。

use std::sync::Arc;

use super::data;
use super::gpu::{
    LinearImage, MAX_C_ERROR, MAX_LOG_H_ERROR, check_values, code, run_negative_probe,
    run_print_probe, run_stages, state, sweep_input,
};
use crate::film::bw::{self, BW_FILTER_COUNT, BwFilter, GRADE_TABLE_POINTS, middle_gray_density};
use crate::film::jh;
use crate::film::model::{curve_at, curve_x};
use crate::film::reference::{self, FilmParams, Trace};
use crate::film::spectral::{self, COUNT, Spectrum};
use crate::film::{
    Densitometry, FilmLibrary, Frame, NEGATIVE_FORMAT, NegativeStage, PrintStage, SceneLight,
    StockKind,
};
use crate::pipeline::Size;
use crate::testing::gpu::{self as test_gpu, f32_bytes};

/// 输出的码值误差（第 6.1 节的量法）。
const MAX_CODE_ERROR: f64 = 0.1;
/// 相纸密度 D_g 的绝对误差（第 22.9 节）。
const MAX_PAPER_DENSITY_ERROR: f64 = 1e-4;
/// 离散误差（第 22.9 节）：净银密度曲线、号数表各自 ≤ 0.05 个码值。
const MAX_DISCRETIZATION_CODES: f64 = 0.05;

fn bw_params(filter: BwFilter, grade: f64) -> FilmParams {
    FilmParams {
        bw_filter: filter,
        bw_grade: grade,
        ..FilmParams::pixel_only()
    }
}

#[test]
fn bw_packs_parse() {
    for stock in [data::tri_x(), data::t_max_100()] {
        assert_eq!(stock.kind, StockKind::BwNegative);
        assert_eq!(stock.densitometry, Densitometry::Visual);
        assert!(stock.filters.is_some() && stock.grades.is_empty());
        assert_eq!(stock.sensitivity[0], stock.sensitivity[1]);
        assert_eq!(stock.sensitivity[0], stock.sensitivity[2]);
        assert_eq!(stock.characteristic[0], stock.characteristic[2]);
        let sp = stock.spatial.unwrap();
        assert_eq!(sp.dir_matrix[0][1], 0.0);
        assert_eq!(sp.dir_matrix[0][0], sp.dir_matrix[2][2]);
        let g = stock.granularity.as_ref().unwrap();
        assert_eq!(g.curves[0], g.curves[1]);
    }
    assert!((data::tri_x().exposure.unwrap().log_h_ref - (8.125f64 / 400.0).log10()).abs() < 1e-15);
    for paper in [data::multigrade_rc(), data::multigrade_fb()] {
        assert_eq!(paper.kind, StockKind::BwPaper);
        let grades: Vec<f64> = paper.grades.iter().map(|g| g.grade).collect();
        assert_eq!(grades, [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    }
}

/// 第 22.2 节 TTL 等效：平坦的反射率在任何滤镜下曝光不变；彩色物体按滤镜拉开明暗。
#[test]
fn filters_keep_middle_gray_and_move_colors() {
    let model = data::tri_x_rc_model();
    let gray =
        |f| reference::negative_exposure_filtered(model, SceneLight::Matched, 0.0, f, [0.18; 3])[0];
    let reference_gray = gray(BwFilter::None);
    assert!(
        (reference_gray - model.log_h_ref).abs() < 1e-12,
        "{reference_gray}"
    );
    for filter in BwFilter::ALL {
        let d = (gray(filter) - reference_gray).abs();
        eprintln!("中灰 lg H 随滤镜 {filter:?} 的变化：{d:.2e}");
        assert!(d < 1e-12);
    }
    // 输出亮度（R = G = B）：蓝天、红花、绿叶。
    let out = |f, rgb: [f64; 3]| reference::trace(model, &bw_params(f, 2.0), rgb).rgb[0];
    let sky = [0.10, 0.20, 0.55];
    let red = [0.45, 0.05, 0.03];
    let leaf = [0.06, 0.20, 0.04];
    let s: Vec<f64> = [
        BwFilter::None,
        BwFilter::Yellow,
        BwFilter::Orange,
        BwFilter::Red,
    ]
    .map(|f| out(f, sky))
    .to_vec();
    let r: Vec<f64> = [
        BwFilter::None,
        BwFilter::Yellow,
        BwFilter::Orange,
        BwFilter::Red,
    ]
    .map(|f| out(f, red))
    .to_vec();
    eprintln!("蓝天：无/黄/橙/红 {s:?}；红花：{r:?}");
    assert!(
        s.windows(2).all(|w| w[1] < w[0]),
        "蓝天在 黄、橙、红 下依次变暗"
    );
    assert!(
        r.windows(2).all(|w| w[1] > w[0]),
        "红花在 黄、橙、红 下依次变亮"
    );
    let (leaf_none, leaf_green) = (out(BwFilter::None, leaf), out(BwFilter::Green, leaf));
    eprintln!("绿叶：无 {leaf_none:.4}，绿 {leaf_green:.4}");
    assert!(leaf_green > leaf_none, "绿叶在绿镜下变亮");
    for filter in BwFilter::ALL {
        let ff = bw::filter_factor(data::tri_x(), filter);
        eprintln!("Tri-X 滤镜因数 {filter:?}：{ff:.3}");
    }
}

/// 第 4.5、22.2 节：场景光源下的黑白曝光表。匹配胶片（和直接选 D55，黑白负片的标定光源）就是第 22.2 节
/// 的表，逐位不变；别的光源下按亮度对齐、滤镜按日光下的滤镜因数补，中灰的 lg H 偏移是
/// lg[(Y_film / Y_s) · Σ W_s τ_f S / Σ W_film τ_f S]，挂滤镜和不挂的差正好是 lg(FF_日光 / FF_光源)。
#[test]
fn scene_light_composes_with_filters() {
    let stock = data::tri_x();
    let film = stock.exposure.unwrap().illuminant;
    let tau = BwFilter::ALL.map(|f| bw::filter_transmittance(stock, f));
    let s = &stock.sensitivity[0];
    let film_light = film.spectrum();
    // 第 22.2 节的式子（没有场景光源那一项）。
    let mut expected = Vec::new();
    for t in &tau {
        let raw: Spectrum = std::array::from_fn(|i| film_light[i] * t[i] * 10f64.powf(s[i]));
        let total: f64 = raw.iter().sum();
        let weights = raw.map(|w| w / total);
        expected.extend(jh::coefficients().iter().map(|&c| {
            let f = jh::reflectance(c);
            let v: f64 = weights.iter().zip(&f).map(|(w, f)| w * f).sum();
            [v, v, v, 0.0]
        }));
    }
    let tables = |light| bw::bw_exposure_tables(film, s, &tau, light);
    assert_eq!(tables(SceneLight::Matched), expected);
    assert_eq!(tables(SceneLight::D55), expected);

    let model = data::tri_x_rc_model();
    let cmf = spectral::cmf();
    let luminance = |w: &Spectrum| (0..COUNT).map(|i| w[i] * cmf[i][1]).sum::<f64>();
    let filtered = |w: &Spectrum, t: &Spectrum| {
        (0..COUNT)
            .map(|i| w[i] * t[i] * 10f64.powf(s[i]))
            .sum::<f64>()
    };
    for light in [SceneLight::Blackbody3200, SceneLight::A, SceneLight::D65] {
        let scene = light.spectrum(film);
        let mut shifts = [0.0; BW_FILTER_COUNT];
        for filter in BwFilter::ALL {
            let t = &tau[filter.index()];
            let gray =
                |l| reference::negative_exposure_filtered(model, l, 0.0, filter, [0.18; 3])[0];
            let shift = gray(light) - gray(SceneLight::Matched);
            let direct = (luminance(&film_light) / luminance(&scene) * filtered(&scene, t)
                / filtered(&film_light, t))
            .log10();
            eprintln!(
                "Tri-X {} {filter:?}：中灰 lg H 偏移 {shift:+.4}（直接积分 {direct:+.4}）",
                light.id()
            );
            assert!((shift - direct).abs() < 1e-9, "{shift} {direct}");
            shifts[filter.index()] = shift;
        }
        // 灯光偏红：按日光的滤镜因数补，红镜下比不挂滤镜多曝光、黄镜也多，D65 反过来。
        let red_minus_none = shifts[BwFilter::Red.index()] - shifts[BwFilter::None.index()];
        if light == SceneLight::D65 {
            assert!(red_minus_none < 0.0, "{red_minus_none}");
        } else {
            assert!(red_minus_none > 0.0, "{red_minus_none}");
        }
    }
}

/// 第 22.7 节：任何号数下正常曝光点的中灰都印成 0.18；印放曝光照常移动；输出 R = G = B。
#[test]
fn grades_lock_middle_gray() {
    for model in [data::tri_x_rc_model(), data::t_max_fb_model()] {
        let mut worst = 0.0f64;
        for step in 0..=120 {
            let grade = -1.0 + 0.05 * f64::from(step);
            let rgb = reference::trace(model, &bw_params(BwFilter::Red, grade), [0.18; 3]).rgb;
            assert!(rgb[0] == rgb[1] && rgb[1] == rgb[2]);
            worst = worst.max((rgb[0] - 0.18).abs());
        }
        eprintln!("{}：号数 −1…5 中灰的最大偏差 {worst:.2e}", model.negative);
        assert!(worst < 1e-12);
        let brighter = reference::trace(
            model,
            &FilmParams {
                print_exposure: -1.0,
                ..bw_params(BwFilter::None, 2.0)
            },
            [0.18; 3],
        )
        .rgb[0];
        assert!(brighter > 0.18, "印放曝光少一档，相纸变亮");
    }
}

/// 第 22.7 节：Multigrade V RC 上中灰附近的反差随号数单调上升（±1 档负片曝光印出来的 lg 亮度差）。
#[test]
fn contrast_rises_with_grade() {
    let model = data::tri_x_rc_model();
    let mut previous = 0.0;
    for grade in [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0] {
        let lum = |ev: f64| {
            reference::trace(
                model,
                &bw_params(BwFilter::None, grade),
                [0.18 * ev.exp2(); 3],
            )
            .rgb[0]
        };
        let contrast = (lum(1.0) / lum(-1.0)).log10();
        eprintln!("号数 {grade}：±1 档的 lg 亮度差 {contrast:.4}");
        assert!(contrast > previous);
        previous = contrast;
    }
}

/// 第 22.6 节：整幅参考里单色颗粒三个通道逐位相同，输出 R = G = B。
#[test]
fn grain_is_monochrome_and_output_neutral() {
    let model = data::tri_x_rc_model();
    let size = Size::new(48, 32);
    let pixels: Vec<[f64; 3]> = (0..size.pixels())
        .map(|i| {
            let t = (i % 48) as f64 / 47.0;
            [0.05 + 0.6 * t, 0.12, 0.4 - 0.3 * t]
        })
        .collect();
    let params = FilmParams {
        bw_filter: BwFilter::Orange,
        bw_grade: 3.5,
        ..FilmParams::default()
    };
    let neg = reference::trace_negative_image(model, &params, size, &pixels);
    assert!(neg.c_out.iter().all(|c| c[0] == c[1] && c[1] == c[2]));
    let out = reference::apply_image(model, &params, size, &pixels);
    assert!(out.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
}

/// 第 22.9 节：净银密度曲线和号数表的离散误差（对直接按折线算，码值）。
#[test]
fn discretization_errors() {
    let model = data::tri_x_rc_model();
    let stock = data::tri_x();
    let points = &stock.characteristic[0];
    let base = points.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
    let mut worst_d = 0.0f64;
    for n in 0..20000 {
        let x = curve_x(model.negative_curve.range, 0)
            + (n as f64 + 0.37) / 20000.0
                * (model.negative_curve.range[1] - model.negative_curve.range[0]);
        let exact = curve_at(points, x) - base;
        let table = reference::curve_lookup(&model.negative_curve, [x; 3])[0];
        // 负片密度差经相纸（2 号）放大后的码值。
        let offsets = reference::print_offsets(model, &bw_params(BwFilter::None, 2.0));
        let a = reference::bw_print(model, offsets, exact).reflectance;
        let b = reference::bw_print(model, offsets, table).reflectance;
        worst_d = worst_d.max((code(a) - code(b)).abs());
    }
    let paper = data::multigrade_rc();
    let table = &model.bw().unwrap().table;
    let mid = middle_gray_density();
    let aligned: Vec<(Vec<[f64; 2]>, f64)> = paper
        .grades
        .iter()
        .map(|g| {
            let lo = g.curve.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
            let c: Vec<[f64; 2]> = g.curve.iter().map(|p| [p[0], p[1] - lo]).collect();
            let x = c
                .windows(2)
                .find(|w| w[0][1] <= mid && mid <= w[1][1] && w[1][1] > w[0][1])
                .map(|w| w[0][0] + (mid - w[0][1]) / (w[1][1] - w[0][1]) * (w[1][0] - w[0][0]))
                .unwrap();
            (c, x)
        })
        .collect();
    let mut worst_g = 0.0f64;
    let [lo, hi] = table.range;
    for k in 0..aligned.len() {
        for n in 0..(2 * GRADE_TABLE_POINTS) {
            let u = lo + (n as f64 + 0.41) / (2 * GRADE_TABLE_POINTS) as f64 * (hi - lo);
            let exact = curve_at(&aligned[k].0, u + aligned[k].1);
            let t = if k + 1 < aligned.len() { 0.0 } else { 1.0 };
            let kk = if k + 1 < aligned.len() { k } else { k - 1 };
            let approx = table.density(kk, t, u);
            worst_g = worst_g.max((code(10f64.powf(-exact)) - code(10f64.powf(-approx))).abs());
        }
    }
    eprintln!(
        "离散误差：净银密度曲线 {worst_d:.4}、号数表 {worst_g:.4} 个码值，阈值 {MAX_DISCRETIZATION_CODES}"
    );
    assert!(worst_d <= MAX_DISCRETIZATION_CODES && worst_g <= MAX_DISCRETIZATION_CODES);
}

/// 缓存：黑白一对用独立的号数表缓存，trim 后能重建。
#[test]
fn library_resolves_bw_papers_separately() {
    let lib = FilmLibrary::new([
        data::portra().clone(),
        data::portra_endura().clone(),
        data::tri_x().clone(),
        data::multigrade_rc().clone(),
        data::multigrade_fb().clone(),
    ])
    .unwrap();
    let mut state = crate::edit::EditState::default();
    state.film.stock = "kodak-tri-x-400".into();
    state.print.paper = "kodak-portra-endura".into();
    state.print.bw_paper = "ilford-multigrade-fb-warmtone".into();
    let resolved = lib.resolve_state(&state);
    assert_eq!(resolved.paper.id, "ilford-multigrade-fb-warmtone");
    assert!(resolved.missing.is_empty());
    state.print.bw_paper = "kodak-portra-endura".into();
    let resolved = lib.resolve_state(&state);
    assert_eq!(
        resolved.paper.id, "ilford-multigrade-v-rc",
        "种类不对按默认黑白相纸"
    );
    assert_eq!(resolved.missing, ["kodak-portra-endura"]);
    let model = lib.model(&resolved).unwrap();
    assert!(model.bw().is_some());
    state.print.bw_paper = "ilford-multigrade-fb-warmtone".into();
    lib.model(&lib.resolve_state(&state)).unwrap();
    assert_eq!((lib.cached_bw_papers(), lib.cached_papers()), (2, 0));
    lib.trim_caches(Some("kodak-tri-x-400"), Some("ilford-multigrade-v-rc"));
    assert_eq!((lib.cached_bw_papers(), lib.cached_pairs()), (1, 1));
    lib.trim_caches(None, None);
    assert_eq!((lib.cached_bw_papers(), lib.cached_negatives()), (0, 0));
    assert!(lib.model(&resolved).unwrap().bw().is_some());
    // 有黑白负片没有黑白相纸：报错。
    assert!(
        FilmLibrary::new([
            data::portra().clone(),
            data::portra_endura().clone(),
            data::tri_x().clone(),
        ])
        .is_err()
    );
}

fn bw_library() -> Arc<FilmLibrary> {
    Arc::new(
        FilmLibrary::new([
            data::portra().clone(),
            data::portra_endura().clone(),
            data::tri_x().clone(),
            data::t_max_100().clone(),
            data::multigrade_rc().clone(),
            data::multigrade_fb().clone(),
        ])
        .unwrap(),
    )
}

/// GPU 对 f64 参考（第 22.9 节）：L1（五种滤镜）、L2、相纸密度探针、逐像素输出，含空间效果与颗粒的整幅；
/// 负片输出三个通道逐位相同，印放输出 R = G = B 逐位相同。
#[test]
fn bw_stages_match_reference() {
    let Some(gpu) = test_gpu::gpu() else {
        return;
    };
    let lib = bw_library();
    let mut negative = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib.clone());
    let input = sweep_input();
    for (stock, filter, grade, paper) in [
        (
            "kodak-tri-x-400",
            BwFilter::None,
            2.0,
            "ilford-multigrade-v-rc",
        ),
        (
            "kodak-tri-x-400",
            BwFilter::Red,
            4.0,
            "ilford-multigrade-v-rc",
        ),
        (
            "kodak-t-max-100",
            BwFilter::Yellow,
            -1.0,
            "ilford-multigrade-fb-warmtone",
        ),
        (
            "kodak-t-max-100",
            BwFilter::Green,
            3.5,
            "ilford-multigrade-v-rc",
        ),
        (
            "kodak-tri-x-400",
            BwFilter::Orange,
            0.5,
            "ilford-multigrade-fb-warmtone",
        ),
    ] {
        let params = FilmParams {
            exposure: 0.3,
            print_exposure: -0.4,
            ..bw_params(filter, grade)
        };
        let mut st = state(&params);
        st.film.stock = stock.into();
        st.print.bw_paper = paper.into();
        let (c_tex, out) = run_stages(gpu, &mut negative, &mut print, &st, &input);
        let model = print.model().expect("装好了").clone();
        assert!(model.bw().is_some());
        let traces: Vec<Trace> = input
            .values
            .iter()
            .map(|&x| reference::trace(&model, &params, x))
            .collect();
        let [lo, hi] = model.negative_curve.range;
        let label = format!("{stock} {filter:?} {grade} {paper}");
        let probe_l1 = run_negative_probe(gpu, &negative, &input, "probe_l1", false);
        check_values(
            gpu,
            &probe_l1,
            &input,
            &traces,
            &format!("黑白 L1 lg H（夹到范围）{label}"),
            MAX_LOG_H_ERROR,
            |t| t.log_h,
            |a, b| (a.clamp(lo, hi) - b.clamp(lo, hi)).abs(),
        );
        let probe_l2 = run_negative_probe(gpu, &negative, &input, "probe_l2", true);
        check_values(
            gpu,
            &probe_l2,
            &input,
            &traces,
            &format!("黑白 L2 净银密度 {label}"),
            MAX_C_ERROR,
            |t| t.c,
            |a, b| (a - b).abs(),
        );
        let pure_d = gpu.upload_texture(
            NEGATIVE_FORMAT,
            input.size.width,
            input.size.height,
            &f32_bytes(
                &traces
                    .iter()
                    .map(|t| [t.c[0] as f32, t.c[0] as f32, t.c[0] as f32, 1.0])
                    .collect::<Vec<_>>(),
            ),
        );
        let probe = run_print_probe(gpu, &print, &pure_d, input.size, "probe_bw_density");
        let worst = probe
            .iter()
            .zip(&traces)
            .map(|(g, t)| (f64::from(g[1]) - t.p[0]).abs())
            .fold(0.0f64, f64::max);
        eprintln!(
            "黑白相纸密度 {label}（{}）：最大误差 {worst:.3e}，阈值 {MAX_PAPER_DENSITY_ERROR:.0e}",
            gpu.info.name
        );
        assert!(worst <= MAX_PAPER_DENSITY_ERROR);
        let c = gpu.read_rgba32f(&c_tex);
        assert!(
            c.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
            "负片三个通道逐位相同"
        );
        // 负片环节的散射总是开着（pixel_only 只关光晕、DIR、颗粒），整幅输出和 apply_image 比。
        let expected = reference::apply_image(&model, &params, input.size, &input.values);
        let mut worst = 0.0f64;
        for (pixel, rgb) in out.iter().zip(&expected) {
            assert!(
                pixel[0] == pixel[1] && pixel[1] == pixel[2],
                "R = G = B 逐位相同"
            );
            worst = worst.max((code(rgb[0]) - code(f64::from(pixel[0]))).abs());
        }
        eprintln!("黑白输出 {label}：最大差 {worst:.4} 个码值，阈值 {MAX_CODE_ERROR}");
        assert!(worst <= MAX_CODE_ERROR);
    }

    // 含散射、光晕、邻接效应（直接卷积和低分辨率格子）与单色颗粒的整幅。
    for (magnify, frame) in [(1.0, Frame::F135), (12.0, Frame::F6x7)] {
        let mut tri_x = data::tri_x().clone();
        let sp = tri_x.spatial.as_mut().unwrap();
        sp.scatter_um = sp.scatter_um.map(|v| v * magnify);
        sp.dir_sigma_um = sp.dir_sigma_um.map(|v| v * magnify);
        let lib = Arc::new(
            FilmLibrary::new([
                data::portra().clone(),
                data::portra_endura().clone(),
                tri_x,
                data::multigrade_rc().clone(),
            ])
            .unwrap(),
        );
        let mut neg_s = NegativeStage::new(&gpu.device, lib.clone());
        let mut prt_s = PrintStage::new(&gpu.device, lib);
        let size = Size::new(384, 256);
        let pixels: Vec<[f32; 3]> = (0..size.pixels())
            .map(|i| {
                let (x, y) = ((i % 384) as u32, (i / 384) as u32);
                if (40..90).contains(&x) && (40..90).contains(&y) {
                    [6.0, 5.0, 4.0]
                } else if (150..260).contains(&x) {
                    if ((x / 9) + (y / 9)) % 2 == 0 {
                        [0.8, 0.5, 0.2]
                    } else {
                        [0.02, 0.05, 0.3]
                    }
                } else {
                    [0.18, 0.2, 0.35]
                }
            })
            .collect();
        let img = LinearImage::from_f32(size, pixels);
        let params = FilmParams {
            exposure: 0.2,
            halation: 1.5,
            dir: 1.2,
            grain: 1.0,
            frame,
            bw_filter: BwFilter::Red,
            bw_grade: 3.0,
            ..FilmParams::default()
        };
        let mut st = state(&params);
        st.film.stock = "kodak-tri-x-400".into();
        let (c_tex, out) = run_stages(gpu, &mut neg_s, &mut prt_s, &st, &img);
        let m = prt_s.model().expect("装好了").clone();
        let ref_neg = reference::trace_negative_image(&m, &params, size, &img.values);
        let c_gpu = gpu.read_rgba32f(&c_tex);
        assert!(c_gpu.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
        let c_err = c_gpu
            .iter()
            .zip(&ref_neg.c_out)
            .map(|(g, r)| (f64::from(g[0]) - r[0]).abs())
            .fold(0.0f64, f64::max);
        let ref_rgb = reference::apply_image(&m, &params, size, &img.values);
        let code_err = out
            .iter()
            .zip(&ref_rgb)
            .map(|(g, r)| (code(r[0]) - code(f64::from(g[0]))).abs())
            .fold(0.0f64, f64::max);
        eprintln!(
            "黑白空间+邻接+单色颗粒（放大 {magnify} 倍，{}）：d′ 最大误差 {c_err:.3e}（阈值 2.0e-4），输出 {code_err:.4} 个码值（阈值 {MAX_CODE_ERROR}）",
            gpu.info.name
        );
        assert!(c_err <= 2e-4 && code_err <= MAX_CODE_ERROR);
        assert!(out.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
    }
}
