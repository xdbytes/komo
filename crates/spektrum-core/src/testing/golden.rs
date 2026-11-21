//! 金样图：固定输入的渲染结果存成 8 位 RGB PNG 放进仓库，测试时带容差比对。
//!
//! - 位置：`crates/spektrum-core/testdata/golden/<名字>.png`。
//! - 金样图一律由 f64 参考实现生成，CPU 参考和 GPU 的输出都和它比。
//! - 比对不过时，实际输出和差异图写到 `target/<profile>/golden-out/`，路径打印在失败信息里。
//! - 重新生成只能显式运行 `cargo update-golden`（别名见 `.cargo/config.toml`），
//!   它跑的是标了 `#[ignore]` 的 `update_golden` 测试，平时的 `cargo test` 和 CI 都不会跑。

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

/// 8 位 RGB 图，按行优先。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgb8Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 3]>,
}

/// 比对容差。
#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// 每个通道允许的最大码值差。
    pub max_abs_diff: u8,
    /// 允许不一致的通道采样占全部采样的比例上限。
    pub max_mismatch_fraction: f64,
}

/// 一次比对的统计。
#[derive(Clone, Copy, Debug)]
pub struct Comparison {
    pub max_abs_diff: u8,
    pub mismatched: usize,
    pub total: usize,
}

impl Comparison {
    pub fn mismatch_fraction(&self) -> f64 {
        self.mismatched as f64 / self.total as f64
    }

    pub fn within(&self, tolerance: Tolerance) -> bool {
        self.max_abs_diff <= tolerance.max_abs_diff
            && self.mismatch_fraction() <= tolerance.max_mismatch_fraction
    }
}

pub fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/golden")
        .join(format!("{name}.png"))
}

/// 失败时输出的目录：测试程序在 `target/<profile>/deps/`，这里取 `target/<profile>/golden-out/`。
fn output_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("取不到测试程序路径");
    let profile_dir = exe
        .parent()
        .and_then(Path::parent)
        .expect("测试程序不在 target/<profile>/deps/ 下");
    profile_dir.join("golden-out")
}

pub fn compare(expected: &Rgb8Image, actual: &Rgb8Image) -> Comparison {
    assert_eq!(
        (expected.width, expected.height),
        (actual.width, actual.height),
        "尺寸不同"
    );
    let mut max_abs_diff = 0;
    let mut mismatched = 0;
    for (e, a) in expected.pixels.iter().zip(&actual.pixels) {
        for k in 0..3 {
            let diff = e[k].abs_diff(a[k]);
            max_abs_diff = max_abs_diff.max(diff);
            mismatched += usize::from(diff != 0);
        }
    }
    Comparison {
        max_abs_diff,
        mismatched,
        total: expected.pixels.len() * 3,
    }
}

/// 和金样图 `name` 比对，`label` 说明比的是谁（例如 “GPU”）。超出容差时写出实际输出和差异图并 panic。
pub fn assert_matches(name: &str, label: &str, actual: &Rgb8Image, tolerance: Tolerance) {
    let path = golden_path(name);
    let expected = read_png(&path).unwrap_or_else(|error| {
        panic!(
            "读不了金样图 {}：{error}。第一次生成请运行 cargo update-golden",
            path.display()
        )
    });
    let comparison = compare(&expected, actual);
    eprintln!(
        "金样图 {name} / {label}：最大差 {}，不一致 {}/{}（{:.4}%），容差 ≤{}、≤{:.4}%",
        comparison.max_abs_diff,
        comparison.mismatched,
        comparison.total,
        comparison.mismatch_fraction() * 100.0,
        tolerance.max_abs_diff,
        tolerance.max_mismatch_fraction * 100.0,
    );
    if comparison.within(tolerance) {
        return;
    }

    let dir = output_dir();
    std::fs::create_dir_all(&dir).expect("建不了 golden-out 目录");
    let slug = label.to_lowercase().replace(' ', "-");
    let actual_path = dir.join(format!("{name}.{slug}.actual.png"));
    let diff_path = dir.join(format!("{name}.{slug}.diff.png"));
    write_png(&actual_path, actual).expect("写实际输出失败");
    write_png(&diff_path, &diff_image(&expected, actual)).expect("写差异图失败");
    panic!(
        "{label} 的输出和金样图 {} 不符（最大差 {}，不一致比例 {:.4}%）。\n实际输出：{}\n差异图（每差 1 个码值亮 64）：{}\n如果这次改动本来就要改变输出，先确认差异图，再运行 cargo update-golden。",
        path.display(),
        comparison.max_abs_diff,
        comparison.mismatch_fraction() * 100.0,
        actual_path.display(),
        diff_path.display(),
    );
}

/// 重写金样图，打印和旧图相比变了多少。
pub fn update(name: &str, image: &Rgb8Image) {
    let path = golden_path(name);
    match read_png(&path) {
        Ok(old) if (old.width, old.height) == (image.width, image.height) => {
            let comparison = compare(&old, image);
            eprintln!(
                "金样图 {name}：和旧图相比最大差 {}，不一致 {}/{}",
                comparison.max_abs_diff, comparison.mismatched, comparison.total
            );
        }
        Ok(old) => eprintln!(
            "金样图 {name}：尺寸从 {}×{} 改为 {}×{}",
            old.width, old.height, image.width, image.height
        ),
        Err(_) => eprintln!("金样图 {name}：新建"),
    }
    std::fs::create_dir_all(path.parent().expect("金样图路径有上级目录"))
        .expect("建不了金样图目录");
    write_png(&path, image).expect("写金样图失败");
    eprintln!("已写入 {}", path.display());
}

fn diff_image(expected: &Rgb8Image, actual: &Rgb8Image) -> Rgb8Image {
    let pixels = expected
        .pixels
        .iter()
        .zip(&actual.pixels)
        .map(|(e, a)| [0, 1, 2].map(|k| e[k].abs_diff(a[k]).saturating_mul(64)))
        .collect();
    Rgb8Image {
        width: expected.width,
        height: expected.height,
        pixels,
    }
}

pub fn read_png(path: &Path) -> Result<Rgb8Image, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut reader = png::Decoder::new(BufReader::new(file))
        .read_info()
        .map_err(|error| error.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or("PNG 尺寸太大".to_string())?;
    let mut buffer = vec![0; size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| error.to_string())?;
    if info.color_type != png::ColorType::Rgb || info.bit_depth != png::BitDepth::Eight {
        return Err(format!(
            "金样图必须是 8 位 RGB，实际是 {:?} {:?}",
            info.color_type, info.bit_depth
        ));
    }
    let row = info.width as usize * 3;
    let pixels = buffer
        .chunks_exact(info.line_size)
        .take(info.height as usize)
        .flat_map(|line| line[..row].as_chunks::<3>().0.iter().copied())
        .collect();
    Ok(Rgb8Image {
        width: info.width,
        height: info.height,
        pixels,
    })
}

pub fn write_png(path: &Path, image: &Rgb8Image) -> Result<(), String> {
    let file = File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    let bytes: Vec<u8> = image.pixels.iter().flatten().copied().collect();
    writer
        .write_image_data(&bytes)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{Rgb8Image, Tolerance, compare, read_png, write_png};

    #[test]
    fn png_round_trip_and_compare() {
        let image = Rgb8Image {
            width: 3,
            height: 2,
            pixels: vec![
                [0, 1, 2],
                [3, 4, 5],
                [6, 7, 8],
                [9, 10, 11],
                [250, 251, 252],
                [255; 3],
            ],
        };
        let dir = std::env::temp_dir().join(format!("spektrum-golden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("round-trip.png");
        write_png(&path, &image).unwrap();
        let back = read_png(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back, image);

        let mut changed = image.clone();
        changed.pixels[4][1] += 2;
        let comparison = compare(&image, &changed);
        assert_eq!(comparison.max_abs_diff, 2);
        assert_eq!(comparison.mismatched, 1);
        let tolerance = Tolerance {
            max_abs_diff: 1,
            max_mismatch_fraction: 1.0,
        };
        assert!(!comparison.within(tolerance));
    }
}
