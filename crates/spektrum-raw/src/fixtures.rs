//! 引擎金样图用的 DNG 测试数据（路线图 M3 验收，需求第 11 节：项目所有者 2026-11-23 定）。
//!
//! 三张 raw.pixls.us 的 CC0 样张，用本 crate 解码成相机原生的线性 RGB（未白平衡），按 f × f 的块
//! 平均缩小到长边不超过 [`LONG_EDGE`]，存成 16 位 PNG；DNG 的相机色彩标签原样存成 TOML。都写进
//! `crates/spektrum-core/testdata/dng/`，引擎的测试读它们（引擎不读 DNG，D-03、D-24）。缩小后的图
//! 不带任何元数据（原图里的 GPS 不会进仓库），原 DNG 不进仓库。
//!
//! 重新生成（要原 DNG，平时不跑）：
//! `SPEKTRUM_DNG_DIR=<放 DNG 的目录> cargo test -p spektrum-raw --release -- --ignored update_core_dng_fixtures`
//! 测试数据变了，引擎的 DNG 金样图跟着重新生成（`cargo update-golden`），提交说明写明原因（QA-04）。

use std::path::{Path, PathBuf};

use serde::Serialize;
use spektrum_core::input_transform::{CameraColor, Illuminant};

use crate::decode_file_unrecovered;

/// 缩小后长边的上限（像素）。
const LONG_EDGE: u32 = 512;

/// 一张样张：数据的名字、原文件名、SHA-256、raw.pixls.us 上的地址和编号。
struct Sample {
    name: &'static str,
    file: &'static str,
    sha256: &'static str,
    url: &'static str,
    id: u32,
}

/// 2026-11-23 在 raw.pixls.us 的仓库列表（`json/getrepository.php?set=all`）里核对过：三张的许可都是
/// CC0 1.0，SHA-256 和这里的一致。
const SAMPLES: [Sample; 3] = [
    Sample {
        name: "canon-5d3",
        file: "5G4A9394-compressed-lossless.DNG",
        sha256: "3118116735d4f6dd01fd9d6a80ee9aac52a2c2debdc6dcd112bd5e3059044a55",
        url: "https://raw.pixls.us/data/Adobe%20DNG%20Converter/Canon%20EOS%205D%20Mark%20III/5G4A9394-compressed-lossless.DNG",
        id: 1024,
    },
    Sample {
        name: "galaxy-s23",
        file: "20230715_154550.dng",
        sha256: "873184113210f9c4f684ad1eccea587a973b2c4d4ca88036b6962a1f6ca513bb",
        url: "https://raw.pixls.us/data/Samsung/Galaxy%20S23/20230715_154550.dng",
        id: 6734,
    },
    Sample {
        name: "iphone-12-pro",
        file: "IMG_1361.DNG",
        sha256: "e91e77a4533ed7cce551d83330676ea5c47dd5e55fb38adda7819366afdbdfc2",
        url: "https://raw.pixls.us/data/Apple/iPhone%2012%20Pro/IMG_1361.DNG",
        id: 4264,
    },
];

/// TOML 里的一个标定光源：EXIF LightSource 代码，或者 IlluminantData 的色度。
#[derive(Serialize)]
struct IlluminantTags {
    #[serde(skip_serializing_if = "Option::is_none")]
    light_source: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    xy: Option<[f64; 2]>,
}

/// 相机色彩标签的 TOML 写法：每组标定拆成 `_1`、`_2` 两个键（TOML 的数组里不能有空）。
/// 引擎的测试按同样的键读（`crates/spektrum-core/src/chain/dng.rs`）。
#[derive(Serialize)]
struct ColorTags {
    #[serde(skip_serializing_if = "Option::is_none")]
    calibration_illuminant_1: Option<IlluminantTags>,
    #[serde(skip_serializing_if = "Option::is_none")]
    calibration_illuminant_2: Option<IlluminantTags>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color_matrix_1: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color_matrix_2: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    forward_matrix_1: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    forward_matrix_2: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera_calibration_1: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera_calibration_2: Option<[[f64; 3]; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    camera_calibration_signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_calibration_signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    analog_balance: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    as_shot_neutral: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    as_shot_white_xy: Option<[f64; 2]>,
    baseline_exposure: f64,
    baseline_exposure_offset: f64,
}

#[derive(Serialize)]
struct SourceInfo {
    url: String,
    raw_pixls_id: u32,
    file: String,
    sha256: String,
    license: String,
    camera: String,
    /// 解码后（默认裁切、转正方向以后）的尺寸。
    decoded_size: [u32; 2],
    /// 缩小的倍数 f：每 f × f 个像素平均成一个。
    factor: u32,
}

#[derive(Serialize)]
struct Fixture {
    source: SourceInfo,
    color: ColorTags,
}

fn illuminant(value: &Option<Illuminant>) -> Option<IlluminantTags> {
    value.as_ref().map(|illuminant| match illuminant {
        Illuminant::LightSource(code) => IlluminantTags {
            light_source: Some(*code),
            xy: None,
        },
        Illuminant::Xy(xy) => IlluminantTags {
            light_source: None,
            xy: Some(*xy),
        },
        Illuminant::Spectrum { .. } => {
            panic!("IlluminantData 给光谱的样张还没有 TOML 写法")
        }
    })
}

fn color_tags(camera: &CameraColor) -> ColorTags {
    ColorTags {
        calibration_illuminant_1: illuminant(&camera.calibration_illuminant[0]),
        calibration_illuminant_2: illuminant(&camera.calibration_illuminant[1]),
        color_matrix_1: camera.color_matrix[0],
        color_matrix_2: camera.color_matrix[1],
        forward_matrix_1: camera.forward_matrix[0],
        forward_matrix_2: camera.forward_matrix[1],
        camera_calibration_1: camera.camera_calibration[0],
        camera_calibration_2: camera.camera_calibration[1],
        camera_calibration_signature: camera.camera_calibration_signature.clone(),
        profile_calibration_signature: camera.profile_calibration_signature.clone(),
        analog_balance: camera.analog_balance,
        as_shot_neutral: camera.as_shot_neutral,
        as_shot_white_xy: camera.as_shot_white_xy,
        baseline_exposure: camera.baseline_exposure,
        baseline_exposure_offset: camera.baseline_exposure_offset,
    }
}

/// 在 `dir` 和它的子目录里找名叫 `file` 的文件。
fn find(dir: &Path, file: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find(&path, file) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|name| name == file) {
            return Some(path);
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
#[ignore = "要原 DNG：设 SPEKTRUM_DNG_DIR"]
fn update_core_dng_fixtures() {
    let dir = PathBuf::from(std::env::var("SPEKTRUM_DNG_DIR").expect("设 SPEKTRUM_DNG_DIR"));
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spektrum-core/testdata/dng");
    std::fs::create_dir_all(&out).unwrap();
    for sample in &SAMPLES {
        let path = find(&dir, sample.file)
            .unwrap_or_else(|| panic!("{} 里找不到 {}", dir.display(), sample.file));
        assert_eq!(
            sha256_hex(&std::fs::read(&path).unwrap()),
            sample.sha256,
            "{} 不是 raw.pixls.us 上的那一份",
            path.display()
        );
        // 恢复之前的码值：引擎的测试自己做高光恢复（`chain/dng.rs`）。
        let photo = decode_file_unrecovered(&path, u32::MAX).unwrap();
        let (width, height) = (photo.width as usize, photo.height as usize);
        let factor = photo.width.max(photo.height).div_ceil(LONG_EDGE) as usize;
        let (small_w, small_h) = (width / factor, height / factor);
        let code = |x: usize, y: usize, k: usize| {
            let offset = (y * width + x) * 8 + k * 2;
            u16::from_ne_bytes([photo.pixels[offset], photo.pixels[offset + 1]])
        };
        let mut samples = Vec::with_capacity(small_w * small_h * 6);
        for y in 0..small_h {
            for x in 0..small_w {
                for k in 0..3 {
                    let mut sum = 0u64;
                    for dy in 0..factor {
                        for dx in 0..factor {
                            sum += u64::from(code(x * factor + dx, y * factor + dy, k));
                        }
                    }
                    let count = (factor * factor) as u64;
                    let average = ((sum + count / 2) / count) as u16;
                    samples.extend_from_slice(&average.to_be_bytes());
                }
            }
        }
        let png_path = out.join(format!("{}.png", sample.name));
        let file = std::fs::File::create(&png_path).unwrap();
        let mut encoder = png::Encoder::new(
            std::io::BufWriter::new(file),
            small_w as u32,
            small_h as u32,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&samples).unwrap();
        writer.finish().unwrap();

        let fixture = Fixture {
            source: SourceInfo {
                url: sample.url.to_string(),
                raw_pixls_id: sample.id,
                file: sample.file.to_string(),
                sha256: sample.sha256.to_string(),
                license: "CC0 1.0（https://creativecommons.org/publicdomain/zero/1.0/）"
                    .to_string(),
                camera: photo.camera_name.trim().to_string(),
                decoded_size: [photo.width, photo.height],
                factor: factor as u32,
            },
            color: color_tags(&photo.camera),
        };
        let text = format!(
            "# 由 spektrum-raw 的 update_core_dng_fixtures 生成，不要手改（见 crates/spektrum-raw/src/fixtures.rs）。\n# 同名 PNG：相机原生的线性 RGB（未白平衡，0 是黑电平、65535 是白电平），每 {factor} × {factor} 个像素平均成一个。\n\n{}",
            toml::to_string(&fixture).unwrap()
        );
        std::fs::write(out.join(format!("{}.toml", sample.name)), text).unwrap();
        eprintln!(
            "{}：{}×{} → {}×{}（÷{factor}），跳过的操作 {:?}",
            sample.name, width, height, small_w, small_h, photo.skipped
        );
    }
}
