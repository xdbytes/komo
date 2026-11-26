//! 真相机的 DNG 走整条胶片流水线（路线图 M3 验收：用一组 DNG 测试照片固定金样图）。
//!
//! 测试数据在 `testdata/dng/`（项目所有者 2026-11-23 定：raw.pixls.us 的三张 CC0 样张——Canon 5D Mark III
//! 经 Adobe DNG Converter 的无损 DNG、Galaxy S23、iPhone 12 Pro ProRAW；放缩小的解码结果，不放原 DNG）。
//! 由桌面的 DNG 解码（`spektrum-raw` 的 `update_core_dng_fixtures`）生成：同名 PNG 是相机原生的线性 RGB
//! （16 位，未白平衡），TOML 是 DNG 的相机色彩标签原样。这里按 DNG 第 6 章构造色彩说明
//! （[`SourceColorSpace::from_camera`]，D-24），和外壳一样先恢复高光（输入转换规格 4.6），再走
//! 输入转换 → 胶片 → 显示编码。

use serde::Deserialize;

use super::tests::{
    CHAIN_TOLERANCE, MAX_QA02_CODES, default_pair, qa02, qa02_for_stock, reference_for,
    reference_for_model, render, scheduler_for,
};
use crate::film::FilmParams;
use crate::film::tests::data as film_data;
use crate::film::tests::gpu::state;
use crate::input_transform::reference::Mat3;
use crate::input_transform::tests::CodeImage;
use crate::input_transform::{CameraColor, Illuminant, SourceColorSpace};
use crate::pipeline::Size;
use crate::schedule::{Phase, RequestClock};
use crate::testing::golden::{self, Rgb8Image};
use crate::testing::gpu::{self as test_gpu};

/// 三张样张的名字（`testdata/dng/<名字>.png`、`.toml`）。
const SAMPLES: [&str; 3] = ["canon-5d3", "galaxy-s23", "iphone-12-pro"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IlluminantTags {
    light_source: Option<u16>,
    xy: Option<[f64; 2]>,
}

/// 相机色彩标签的 TOML 写法（和 `spektrum-raw/src/fixtures.rs` 的 `ColorTags` 一致）。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ColorTags {
    calibration_illuminant_1: Option<IlluminantTags>,
    calibration_illuminant_2: Option<IlluminantTags>,
    color_matrix_1: Option<Mat3>,
    color_matrix_2: Option<Mat3>,
    forward_matrix_1: Option<Mat3>,
    forward_matrix_2: Option<Mat3>,
    camera_calibration_1: Option<Mat3>,
    camera_calibration_2: Option<Mat3>,
    camera_calibration_signature: Option<String>,
    profile_calibration_signature: Option<String>,
    analog_balance: Option<[f64; 3]>,
    as_shot_neutral: Option<[f64; 3]>,
    as_shot_white_xy: Option<[f64; 2]>,
    baseline_exposure: f64,
    baseline_exposure_offset: f64,
}

#[derive(Deserialize)]
struct Fixture {
    source: toml::Table,
    color: ColorTags,
}

fn illuminant(tags: Option<IlluminantTags>) -> Option<Illuminant> {
    tags.map(|tags| match (tags.light_source, tags.xy) {
        (Some(code), None) => Illuminant::LightSource(code),
        (None, Some(xy)) => Illuminant::Xy(xy),
        _ => panic!("标定光源要么是 light_source，要么是 xy"),
    })
}

/// 一张样张：16 位码值和按相机色彩标签构造的色彩说明。
struct Sample {
    photo: CodeImage,
    color_space: SourceColorSpace,
    camera: String,
}

fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/dng")
}

fn load(name: &'static str) -> Sample {
    let text = std::fs::read_to_string(dir().join(format!("{name}.toml"))).unwrap();
    let fixture: Fixture = toml::from_str(&text).unwrap();
    let c = fixture.color;
    let camera = CameraColor {
        calibration_illuminant: [
            illuminant(c.calibration_illuminant_1),
            illuminant(c.calibration_illuminant_2),
        ],
        color_matrix: [c.color_matrix_1, c.color_matrix_2],
        forward_matrix: [c.forward_matrix_1, c.forward_matrix_2],
        camera_calibration: [c.camera_calibration_1, c.camera_calibration_2],
        camera_calibration_signature: c.camera_calibration_signature,
        profile_calibration_signature: c.profile_calibration_signature,
        analog_balance: c.analog_balance,
        as_shot_neutral: c.as_shot_neutral,
        as_shot_white_xy: c.as_shot_white_xy,
        baseline_exposure: c.baseline_exposure,
        baseline_exposure_offset: c.baseline_exposure_offset,
    };
    let color_space = SourceColorSpace::from_camera(&camera).unwrap();

    let file = std::fs::File::open(dir().join(format!("{name}.png"))).unwrap();
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap();
    let info = reader.info();
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgb, png::BitDepth::Sixteen),
        "{name}.png 应该是 16 位 RGB"
    );
    let size = Size::new(info.width, info.height);
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut buffer).unwrap();
    let codes = buffer[..frame.buffer_size()]
        .as_chunks::<6>()
        .0
        .iter()
        .map(|p| {
            [
                u16::from_be_bytes([p[0], p[1]]),
                u16::from_be_bytes([p[2], p[3]]),
                u16::from_be_bytes([p[4], p[5]]),
            ]
        })
        .collect();
    let camera_name = fixture.source["camera"].as_str().unwrap().to_string();
    Sample {
        photo: CodeImage::new(size, codes).recover_highlights(&camera),
        color_space,
        camera: camera_name,
    }
}

/// 金样图的渲染尺寸：测试数据的一半（拖动后松手补全的那种缩小）。
fn render_size(photo: &CodeImage) -> Size {
    Size::new(photo.size.width / 2, photo.size.height / 2)
}

fn golden_name(name: &str) -> String {
    format!("film_dng_{name}")
}

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

/// 三张都能读、都能按 DNG 第 6 章构造出色彩说明。
#[test]
fn samples_load() {
    for name in SAMPLES {
        let sample = load(name);
        eprintln!(
            "DNG 测试数据 {name}（{}）：{}×{}",
            sample.camera, sample.photo.size.width, sample.photo.size.height
        );
        assert!(sample.photo.size.width.max(sample.photo.size.height) <= 512);
    }
}

/// QA-02（D-22）：真相机的数据，输入转换 → 胶片的输出和 f64 参考，按第 6.1 节的量法。
#[test]
fn qa02_on_camera_data() {
    let gpu = gpu_or_skip!();
    for name in SAMPLES {
        let sample = load(name);
        let size = render_size(&sample.photo);
        let worst = qa02(
            gpu,
            &sample.photo,
            &sample.color_space,
            size,
            &FilmParams::default(),
        );
        eprintln!(
            "QA-02 {name}（{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}，QA-02 是 1",
            gpu.info.name
        );
        assert!(worst <= MAX_QA02_CODES, "{name}");
    }
}

fn reference(sample: &Sample) -> Rgb8Image {
    reference_for(
        &sample.photo,
        &sample.color_space,
        render_size(&sample.photo),
        &FilmParams::default(),
    )
}

#[test]
fn golden_cpu_reference() {
    // 先建好默认一对的模型，三张共用。
    let _ = default_pair();
    for name in SAMPLES {
        let sample = load(name);
        golden::assert_matches(
            &golden_name(name),
            "CPU 参考",
            &reference(&sample),
            CHAIN_TOLERANCE,
        );
    }
}

/// 经渲染调度在 GPU 上跑整条链（显示编码到 sRGB），和金样图比。
#[test]
fn golden_gpu() {
    let gpu = gpu_or_skip!();
    for name in SAMPLES {
        let sample = load(name);
        let mut scheduler = scheduler_for(gpu, &sample.photo, &sample.color_space);
        let clock = RequestClock::new();
        let (_, actual) = render(
            gpu,
            &mut scheduler,
            &clock,
            Phase::Settled,
            state(&FilmParams::default()),
            render_size(&sample.photo),
        );
        golden::assert_matches(&golden_name(name), "GPU", &actual, CHAIN_TOLERANCE);
    }
}

/// 重新生成金样图。平时不跑；要跑用 `cargo update-golden`。
#[test]
#[ignore = "只在有意改变输出时运行：cargo update-golden"]
fn update_golden() {
    for name in SAMPLES {
        let sample = load(name);
        golden::update(&golden_name(name), &reference(&sample));
    }
}

const REVERSAL_DNG_SAMPLE: &str = "canon-5d3";
const REVERSAL_DNG_GOLDEN: &str = "film_reversal_dng_canon-5d3_provia";

fn reversal_dng_reference(sample: &Sample) -> Rgb8Image {
    reference_for_model(
        &sample.photo,
        &sample.color_space,
        render_size(&sample.photo),
        film_data::provia100f_model(),
        &FilmParams::default(),
    )
}

/// 反转片（D-39）真相机 DNG 端到端 QA-02 精度验收。
#[test]
fn reversal_qa02_on_camera_data() {
    let gpu = gpu_or_skip!();
    let sample = load(REVERSAL_DNG_SAMPLE);
    let size = render_size(&sample.photo);
    let params = FilmParams::default();
    let model = film_data::provia100f_model();
    let mut st = state(&params);
    st.film.stock = model.negative.clone();
    let worst = qa02_for_stock(
        gpu,
        &sample.photo,
        &sample.color_space,
        size,
        model,
        &st,
        &params,
    );
    eprintln!(
        "QA-02 反转片 DNG {REVERSAL_DNG_SAMPLE} Provia 100F（{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
        gpu.info.name
    );
    assert!(worst <= MAX_QA02_CODES);
}

#[test]
fn reversal_golden_cpu_reference() {
    let sample = load(REVERSAL_DNG_SAMPLE);
    golden::assert_matches(
        REVERSAL_DNG_GOLDEN,
        "CPU 参考",
        &reversal_dng_reference(&sample),
        CHAIN_TOLERANCE,
    );
}

#[test]
fn reversal_golden_gpu() {
    let gpu = gpu_or_skip!();
    let sample = load(REVERSAL_DNG_SAMPLE);
    let mut scheduler = scheduler_for(gpu, &sample.photo, &sample.color_space);
    let clock = RequestClock::new();
    let mut st = state(&FilmParams::default());
    st.film.stock = film_data::provia100f_model().negative.clone();
    let (_, actual) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        st,
        render_size(&sample.photo),
    );
    golden::assert_matches(REVERSAL_DNG_GOLDEN, "GPU", &actual, CHAIN_TOLERANCE);
}

/// 生成/更新真相机 DNG 反转片金样图（不触碰原有负片金样图）。
#[test]
#[ignore = "只在有意改变反转片输出时运行"]
fn update_golden_reversal() {
    let sample = load(REVERSAL_DNG_SAMPLE);
    golden::update(REVERSAL_DNG_GOLDEN, &reversal_dng_reference(&sample));
}

const BW_DNG_SAMPLE: &str = "canon-5d3";
const BW_DNG_GOLDEN: &str = "film_bw_dng_canon-5d3_tmax100_yellow";

/// 黑白（第 22.9 节）：T-Max 100、黄镜，印到 Multigrade FB Warmtone 2 号。
fn bw_dng_params() -> FilmParams {
    FilmParams {
        bw_filter: crate::film::BwFilter::Yellow,
        bw_grade: 2.0,
        ..FilmParams::default()
    }
}

fn bw_dng_state() -> crate::edit::EditState {
    let model = film_data::t_max_fb_model();
    let mut st = state(&bw_dng_params());
    st.film.stock = model.negative.clone();
    st.print.bw_paper = model.bw().unwrap().paper.clone();
    st
}

fn bw_dng_reference(sample: &Sample) -> Rgb8Image {
    reference_for_model(
        &sample.photo,
        &sample.color_space,
        render_size(&sample.photo),
        film_data::t_max_fb_model(),
        &bw_dng_params(),
    )
}

#[test]
fn bw_qa02_on_camera_data() {
    let gpu = gpu_or_skip!();
    let sample = load(BW_DNG_SAMPLE);
    let size = render_size(&sample.photo);
    let worst = qa02_for_stock(
        gpu,
        &sample.photo,
        &sample.color_space,
        size,
        film_data::t_max_fb_model(),
        &bw_dng_state(),
        &bw_dng_params(),
    );
    eprintln!(
        "QA-02 黑白 DNG {BW_DNG_SAMPLE} T-Max 100 黄镜（{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
        gpu.info.name
    );
    assert!(worst <= MAX_QA02_CODES);
}

#[test]
fn bw_golden_cpu_reference() {
    let sample = load(BW_DNG_SAMPLE);
    golden::assert_matches(
        BW_DNG_GOLDEN,
        "CPU 参考",
        &bw_dng_reference(&sample),
        CHAIN_TOLERANCE,
    );
}

#[test]
fn bw_golden_gpu() {
    let gpu = gpu_or_skip!();
    let sample = load(BW_DNG_SAMPLE);
    let mut scheduler = scheduler_for(gpu, &sample.photo, &sample.color_space);
    let clock = RequestClock::new();
    let (_, actual) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        bw_dng_state(),
        render_size(&sample.photo),
    );
    golden::assert_matches(BW_DNG_GOLDEN, "GPU", &actual, CHAIN_TOLERANCE);
}

/// 生成/更新真相机 DNG 黑白金样图（不触碰原有金样图）。
#[test]
#[ignore = "只在有意改变黑白输出时运行"]
fn update_golden_bw() {
    let sample = load(BW_DNG_SAMPLE);
    golden::update(BW_DNG_GOLDEN, &bw_dng_reference(&sample));
}

const DIRECT_SCAN_DNG_SAMPLE: &str = "canon-5d3";
const DIRECT_SCAN_DNG_GOLDEN: &str = "film_direct_scan_dng_canon-5d3_portra400_std";

fn direct_scan_dng_state() -> crate::edit::EditState {
    let model = film_data::portra_direct_scan_standard();
    let mut st = state(&FilmParams::default());
    st.film.stock = model.negative.clone();
    st.print.paper = crate::film::DIRECT_SCAN_STANDARD_ID.into();
    st
}

fn direct_scan_dng_reference(sample: &Sample) -> Rgb8Image {
    reference_for_model(
        &sample.photo,
        &sample.color_space,
        render_size(&sample.photo),
        film_data::portra_direct_scan_standard(),
        &FilmParams::default(),
    )
}

/// 彩色负片底片直扫（Phase 1）真相机 DNG 端到端 QA-02 精度验收。
#[test]
fn direct_neg_scan_qa02_on_camera_data() {
    let gpu = gpu_or_skip!();
    let sample = load(DIRECT_SCAN_DNG_SAMPLE);
    let size = render_size(&sample.photo);
    let worst = qa02_for_stock(
        gpu,
        &sample.photo,
        &sample.color_space,
        size,
        film_data::portra_direct_scan_standard(),
        &direct_scan_dng_state(),
        &FilmParams::default(),
    );
    eprintln!(
        "QA-02 底片直扫 DNG {DIRECT_SCAN_DNG_SAMPLE} Portra 400 标准直扫（{}）：最大差 {worst:.4} 个 10 位码值，分配 {MAX_QA02_CODES}",
        gpu.info.name
    );
    assert!(worst <= MAX_QA02_CODES);
}

#[test]
fn direct_neg_scan_golden_cpu_reference() {
    let sample = load(DIRECT_SCAN_DNG_SAMPLE);
    golden::assert_matches(
        DIRECT_SCAN_DNG_GOLDEN,
        "CPU 参考",
        &direct_scan_dng_reference(&sample),
        CHAIN_TOLERANCE,
    );
}

#[test]
fn direct_neg_scan_golden_gpu() {
    let gpu = gpu_or_skip!();
    let sample = load(DIRECT_SCAN_DNG_SAMPLE);
    let mut scheduler = scheduler_for(gpu, &sample.photo, &sample.color_space);
    let clock = RequestClock::new();
    let (_, actual) = render(
        gpu,
        &mut scheduler,
        &clock,
        Phase::Settled,
        direct_scan_dng_state(),
        render_size(&sample.photo),
    );
    golden::assert_matches(DIRECT_SCAN_DNG_GOLDEN, "GPU", &actual, CHAIN_TOLERANCE);
}

/// 生成/更新真相机 DNG 底片直扫金样图。
#[test]
#[ignore = "只在有意改变底片直扫输出时运行"]
fn update_golden_direct_neg_scan() {
    let sample = load(DIRECT_SCAN_DNG_SAMPLE);
    golden::update(DIRECT_SCAN_DNG_GOLDEN, &direct_scan_dng_reference(&sample));
}
