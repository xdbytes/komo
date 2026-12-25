//! 编辑状态的测试：TOML 读写往返、格式版本检查、撤销和重做。

use super::{
    Border, BorderStyle, Composition, DateStamp, DateStampMode, EditState, FORMAT_VERSION,
    FileError, Film, Grain, GrainRoughness, History, PaperBorderTone, Print, Tone, ToneCurve,
    from_toml, to_toml,
};
use crate::film::{
    BwFilter, DEFAULT_BW_PAPER, DEFAULT_PAPER, DIRECT_SCAN_SOFT_ID, DIRECT_SCAN_STANDARD_ID,
    PrintSurface,
};
use crate::pipeline::Size;

/// 第 14 版格式的样本，和 `to_toml` 的输出逐字相同（胶片日期印记 `[date_stamp]`，CAM-04 / D-48）。
///
/// 这个测试守住文件格式：改了字段名、节名、排列，它就会失败。那时要么改回去，要么把
/// `FORMAT_VERSION` 加一、写迁移（规则见 `file.rs` 开头），再换上新版本的样本。
/// 旧版本的样本不要删，改成“能读、读出来是什么”的迁移测试。
const FORMAT_14_SAMPLE: &str = "\
format = 14
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
base_exposure = 1.25
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0

[curve]
rgb = [[0.0, 0.05], [0.25, 0.2], [0.75, 0.82], [1.0, 0.96]]
r = [[0.0, 0.0], [0.5, 0.54], [1.0, 1.0]]
g = [[0.0, 0.0], [1.0, 1.0]]
b = [[0.0, 0.02], [1.0, 0.98]]

[border]
style = \"paper\"
width = 1.25
paper_tone = \"white\"
inner_black = false

[composition]
crop = [0.1, 0.15, 0.9, 0.85]
mirror_x = true
quarter_turns = 1
straighten_degrees = -2.5
aspect = [65, 24]

[date_stamp]
mode = \"date_time\"
";

/// 第 13 版（无损构图 `[composition]`）的样本：缺省 `[date_stamp]` 自动取 `mode = "off"`。
const FORMAT_13_SAMPLE: &str = "\
format = 13
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
base_exposure = 1.25
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0

[curve]
rgb = [[0.0, 0.05], [0.25, 0.2], [0.75, 0.82], [1.0, 0.96]]
r = [[0.0, 0.0], [0.5, 0.54], [1.0, 1.0]]
g = [[0.0, 0.0], [1.0, 1.0]]
b = [[0.0, 0.02], [1.0, 0.98]]

[border]
style = \"paper\"
width = 1.25
paper_tone = \"white\"
inner_black = false

[composition]
crop = [0.1, 0.15, 0.9, 0.85]
mirror_x = true
quarter_turns = 1
straighten_degrees = -2.5
aspect = [65, 24]
";

/// 第 12 版（四通道色调曲线 `[curve]`）的样本：缺省 `[composition]` 自动取默认完整原图。
const FORMAT_12_SAMPLE: &str = "\
format = 12
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
base_exposure = 1.25
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0

[curve]
rgb = [[0.0, 0.05], [0.25, 0.2], [0.75, 0.82], [1.0, 0.96]]
r = [[0.0, 0.0], [0.5, 0.54], [1.0, 1.0]]
g = [[0.0, 0.0], [1.0, 1.0]]
b = [[0.0, 0.02], [1.0, 0.98]]

[border]
style = \"paper\"
width = 1.25
paper_tone = \"white\"
inner_black = false
";

/// 第 11 版（自动测光归零基准 `[film] base_exposure`，D-36）的样本：缺省 `[curve]` 自动取默认恒等直线。
const FORMAT_11_SAMPLE: &str = "\
format = 11
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
base_exposure = 1.25
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0

[border]
style = \"paper\"
width = 1.25
paper_tone = \"white\"
inner_black = false
";

/// 第 10 版（胶片边框 `[border]`，`docs/specs/border.md`）的样本：缺省 `base_exposure` 自动取 `0.0`。
const FORMAT_10_SAMPLE: &str = "\
format = 10
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0

[border]
style = \"paper\"
width = 1.25
paper_tone = \"white\"
inner_black = false
";

/// 第 9 版（基础调参：色温、色调、0–100 的光晕、`[tone]`，D-43）的样本：缺省 `[border]` 自动取默认值（无边框）。
const FORMAT_9_SAMPLE: &str = "\
format = 9
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
exposure = 0.5
temperature = 35.0
tint = -12.0
halation = 40.0
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0

[tone]
contrast = 20.0
highlights = -45.0
shadows = 30.0
saturation = -10.0
color_depth = 60.0
";

/// 第 8 版（Phase 3：反射相纸表面质感 `print.surface`）的样本：`light`、`dir` 静默去掉，光晕倍率 1.25
/// 换成 31.25，色温、色调和 `[tone]` 取默认值（film-data.md 第 5.7 节）。
const FORMAT_8_SAMPLE: &str = "\
format = 8
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
light = \"D55\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
surface = \"lustre\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 7 版（Phase 1：内置底片直扫编号 + 默认相纸 Supra Endura）的样本：缺省 `surface` 自动取 `clean`。
const FORMAT_7_SAMPLE: &str = "\
format = 7
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"super16\"
light = \"D55\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"direct-scan-standard\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 6 版（第 3 批：半格、Super 16、场景光源）的样本：读进来原样保留旧 `paper = "kodak-portra-endura"`。
const FORMAT_6_SAMPLE: &str = "\
format = 6
app = \"0.1.0\"

[film]
stock = \"kodak-tri-x-400\"
frame = \"super16\"
light = \"D55\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"kodak-portra-endura\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 5 版（阶段 3 黑白）的样本：缺省的场景光源取匹配胶片。
const FORMAT_5_SAMPLE: &str = "\
format = 5
app = \"0.1.0\"

[film]
stock = \"kodak-tri-x-400\"
frame = \"6x7\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0
bw_filter = \"red\"

[print]
paper = \"kodak-portra-endura\"
bw_paper = \"ilford-multigrade-fb-warmtone\"
bw_grade = 3.5
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 4 版（120 画幅）的样本：缺省的黑白三项取默认值（无滤镜、默认黑白相纸、2 号），场景光源取匹配胶片。
const FORMAT_4_SAMPLE: &str = "\
format = 4
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
frame = \"6x7\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0

[print]
paper = \"kodak-portra-endura\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 3 版（M4）的样本：缺省的画幅取 135。
const FORMAT_3_SAMPLE: &str = "\
format = 3
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
exposure = 0.5
halation = 1.25
dir = 0.75
grain = 1.0

[print]
paper = \"kodak-portra-endura\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 2 版（M3）的样本：缺省的 `halation` 取第 9 版的默认值 25、`grain` 取 1.0，保留原 `paper`。
const FORMAT_2_SAMPLE: &str = "\
format = 2
app = \"0.1.0\"

[film]
stock = \"kodak-portra-400\"
exposure = 0.5

[print]
paper = \"kodak-endura-premier\"
exposure = -1.0
cyan = 0.0
magenta = 10.0
yellow = -5.0
";

/// 第 1 版（M2）的样本：读的时候 `[exposure] ev` 搬到 `[film] exposure`（D-21）。
const FORMAT_1_SAMPLE: &str = "\
format = 1
app = \"0.1.0\"

[exposure]
ev = 0.5
";

fn with_ev(ev: f64) -> EditState {
    EditState {
        film: Film {
            exposure: ev,
            ..Film::default()
        },
        ..EditState::default()
    }
}

fn sample_14() -> EditState {
    let mut state = sample_13();
    state.date_stamp = DateStamp {
        mode: DateStampMode::DateTime,
    };
    state
}

fn sample_13() -> EditState {
    let mut state = sample_12();
    state.composition = Composition {
        crop: [0.1, 0.15, 0.9, 0.85],
        mirror_x: true,
        quarter_turns: 1,
        straighten_degrees: -2.5,
        aspect: Some(Size::new(65, 24)),
    };
    state
}

fn sample_12() -> EditState {
    let mut state = sample_11();
    state.curve = ToneCurve {
        rgb: vec![[0.0, 0.05], [0.25, 0.2], [0.75, 0.82], [1.0, 0.96]],
        r: vec![[0.0, 0.0], [0.5, 0.54], [1.0, 1.0]],
        g: vec![[0.0, 0.0], [1.0, 1.0]],
        b: vec![[0.0, 0.02], [1.0, 0.98]],
    };
    state
}

fn sample_11() -> EditState {
    let mut state = sample_10();
    state.film.base_exposure = 1.25;
    state
}

fn sample_10() -> EditState {
    let mut state = sample_9();
    state.border = Border {
        style: BorderStyle::Paper,
        width: 1.25,
        paper_tone: PaperBorderTone::White,
        inner_black: false,
    };
    state
}

fn sample_9() -> EditState {
    let mut state = sample_8();
    state.film.temperature = 35.0;
    state.film.tint = -12.0;
    state.film.halation = 40.0;
    state.tone = Tone {
        contrast: 20.0,
        highlights: -45.0,
        shadows: 30.0,
        saturation: -10.0,
        color_depth: 60.0,
    };
    state
}

fn sample_8() -> EditState {
    let mut state = sample_7();
    state.print.surface = PrintSurface::Lustre;
    state
}

fn sample_7() -> EditState {
    let mut state = sample_6();
    state.film.stock = "kodak-portra-400".to_string();
    state.print.paper = DIRECT_SCAN_STANDARD_ID.to_string();
    state
}

fn sample_6() -> EditState {
    sample_5()
}

fn sample_5() -> EditState {
    let mut state = sample_4();
    state.film.stock = "kodak-tri-x-400".to_string();
    state.film.bw_filter = BwFilter::Red;
    state.print.bw_paper = "ilford-multigrade-fb-warmtone".to_string();
    state.print.bw_grade = 3.5;
    state
}

fn sample_4() -> EditState {
    sample_3()
}

fn sample_3() -> EditState {
    EditState {
        film: Film {
            stock: "kodak-portra-400".to_string(),
            base_exposure: 0.0,
            exposure: 0.5,
            temperature: 0.0,
            tint: 0.0,
            // 第 3–8 版写的是倍率 1.25，读成第 9 版乘 25（film-data.md 第 5.7 节）。
            halation: 31.25,
            bw_filter: BwFilter::None,
        },
        print: Print {
            paper: "kodak-portra-endura".to_string(),
            bw_paper: DEFAULT_BW_PAPER.to_string(),
            bw_grade: 2.0,
            surface: PrintSurface::Clean,
            exposure: -1.0,
            cyan: 0.0,
            magenta: 10.0,
            yellow: -5.0,
        },
        tone: Tone::default(),
        curve: ToneCurve::default(),
        border: Border::default(),
        composition: Composition::default(),
        date_stamp: DateStamp::default(),
        grain: Grain::default(),
        vignette: super::Vignette::Off,
    }
}

fn sample_2() -> EditState {
    EditState {
        film: Film {
            stock: "kodak-portra-400".to_string(),
            base_exposure: 0.0,
            exposure: 0.5,
            temperature: 0.0,
            tint: 0.0,
            // 第 2 版没有光晕：取第 9 版的默认值 25。
            halation: 25.0,
            bw_filter: BwFilter::None,
        },
        print: Print {
            paper: "kodak-endura-premier".to_string(),
            bw_paper: DEFAULT_BW_PAPER.to_string(),
            bw_grade: 2.0,
            surface: PrintSurface::Clean,
            exposure: -1.0,
            cyan: 0.0,
            magenta: 10.0,
            yellow: -5.0,
        },
        tone: Tone::default(),
        curve: ToneCurve::default(),
        border: Border::default(),
        composition: Composition::default(),
        date_stamp: DateStamp::default(),
        grain: Grain::default(),
        vignette: super::Vignette::Off,
    }
}

/// 读回来的 f64 要和写出去的逐位相同（−0 和 0 也要分清）。
fn assert_same_bits(written: &EditState, read: &EditState) {
    assert_eq!(
        written.film.exposure.to_bits(),
        read.film.exposure.to_bits(),
        "写出 {:?}，读回 {:?}",
        written.film.exposure,
        read.film.exposure
    );
}

// ---------------------------------------------------------------------------
// 读写往返
// ---------------------------------------------------------------------------

#[test]
fn format_19_sample_is_what_we_write() {
    assert_eq!(FORMAT_VERSION, 19, "格式版本变了：换上新版本的样本");
    assert_eq!(DEFAULT_PAPER, "kodak-portra-endura");
    assert_eq!(Grain::default().roughness, GrainRoughness::Weak);
    let text = to_toml(&sample_14(), "0.1.0").unwrap();
    let expected = format!(
        "{}\n[grain]\nroughness = \"weak\"\n",
        FORMAT_14_SAMPLE
            .replacen("format = 14", "format = 19", 1)
            .replacen("\n\n[film]", "\nvignette = \"off\"\n\n[film]", 1)
            .replacen("frame = \"super16\"\n", "", 1)
            .replacen("grain = 1.0\n", "", 1)
    );
    assert_eq!(text, expected);
    for roughness in GrainRoughness::ALL {
        let grain = Grain { roughness };
        let state = EditState {
            grain,
            ..sample_14()
        };
        let decoded = from_toml(&to_toml(&state, "test").unwrap()).unwrap().state;
        assert_eq!(decoded, state);
        assert_eq!(
            EditState::default()
                .apply_style(&decoded.stripped_for_style_copy())
                .grain,
            grain
        );
    }
    // 第 16 版起严格拒绝已移除的 film.frame / film.grain 与未知颗粒枚举值；第 18 版起拒绝 grain.size。
    assert!(from_toml("format = 16\n[film]\nframe = \"135\"\n").is_err());
    assert!(from_toml("format = 16\n[film]\ngrain = 1.0\n").is_err());
    assert!(from_toml("format = 16\n[grain]\nroughness = \"ultra\"\n").is_err());
    assert!(from_toml("format = 18\n[grain]\nsize = \"small\"\n").is_err());
    assert!(from_toml("format = 16\nvignette = \"max\"").is_err());

    // v15 旧配方静默丢弃旧 film.frame / film.grain，并默认回落 Weak。
    let v15 = FORMAT_14_SAMPLE
        .replacen("format = 14", "format = 15", 1)
        .replacen("\n\n[film]", "\nvignette = \"medium\"\n\n[film]", 1)
        .replacen("grain = 1.0", "grain = 1.85", 1);
    let loaded_v15 = from_toml(&v15).unwrap();
    assert_eq!(loaded_v15.format, 15);
    assert_eq!(loaded_v15.state.grain, Grain::default());
    assert_eq!(loaded_v15.state.vignette, super::Vignette::Medium);

    // 自由比例（aspect = None）写出时省略 aspect 键，读回保持 None。
    let mut free = sample_14();
    free.composition.aspect = None;
    free.date_stamp.mode = DateStampMode::Date;
    let free_toml = to_toml(&free, "0.1.0").unwrap();
    assert!(!free_toml.contains("aspect ="), "{free_toml}");
    assert!(free_toml.contains("mode = \"date\""), "{free_toml}");
    assert_eq!(from_toml(&free_toml).unwrap().state, free);
}

#[test]
fn restored_pro_160c_keeps_its_id_and_custom_paper() {
    let mut state = sample_14();
    state.film.stock = "fujicolor-pro-160c".into();
    state.print.paper = "kodak-ultra-endura".into();
    let saved = to_toml(&state, "0.3.3").unwrap();
    assert_eq!(from_toml(&saved).unwrap().state, state);
}

#[test]
fn retired_stock_ids_migrate_automatically() {
    for (retired, target) in [
        ("fujicolor-c200", "fujicolor-superia-xtra-400"),
        ("kodak-ektachrome-e100vs", "kodak-ektachrome-e100"),
        ("kodak-double-x-5222", "kodak-tri-x-400"),
        ("fujicolor-pro-160s", "fujicolor-pro-400h"),
        ("kodak-portra-800", "kodak-portra-400"),
        ("kodak-vision3-50d", "kodak-vision3-500t"),
        ("kodak-vision3-200t", "kodak-vision3-500t"),
        ("kodak-vision3-250d", "kodak-vision3-500t"),
    ] {
        let mut original = sample_14();
        original.film.stock = retired.into();
        let toml_text = to_toml(&original, "0.3.3").unwrap();
        assert!(toml_text.contains(retired));
        let loaded = from_toml(&toml_text).unwrap();
        original.film.stock = target.into();
        assert_eq!(loaded.state, original, "{retired} → {target}");
        assert_eq!(crate::film::canonical_stock_id(target), target);
        let written = to_toml(&loaded.state, "0.3.3").unwrap();
        assert!(
            written.contains(&format!("stock = \"{target}\"")),
            "写出应使用保留型号：{written}"
        );
    }
}

/// 第 17 版的迁移（film-data.md 第 5.13 节，D-54）：相纸等于旧推荐的换成新推荐，其他原样保留。
#[test]
fn format_16_recommended_papers_migrate() {
    let load = |format: u32, stock: &str, paper: &str| {
        let text = format!(
            "format = {format}\n[film]\nstock = \"{stock}\"\n[print]\npaper = \"{paper}\"\n"
        );
        let loaded = from_toml(&text).unwrap();
        assert_eq!(loaded.format, format);
        loaded.state
    };
    let (portra, supra, premier, ever_beauty) = (
        "kodak-portra-endura",
        "kodak-supra-endura",
        "kodak-endura-premier",
        "fujicolor-ever-beauty-type-ii",
    );
    let vision = "kodak-vision-2383";
    // 1. 彩色负片，相纸是这卷的旧推荐：换成新推荐。已退役的型号先归一再查。
    for (stock, old, new) in [
        ("kodak-portra-160", supra, portra),
        ("kodak-portra-400", supra, portra),
        ("kodak-portra-800", supra, portra),
        ("fujicolor-pro-400h", supra, ever_beauty),
        ("fujicolor-pro-160s", supra, ever_beauty),
        ("kodak-ektar-100", premier, supra),
        ("kodak-gold-200", premier, supra),
        ("kodak-ultramax-400", premier, supra),
        ("kodak-pro-image-100", premier, supra),
        ("fujicolor-pro-160c", premier, ever_beauty),
        ("fujicolor-superia-xtra-400", premier, ever_beauty),
        ("fujicolor-c200", premier, ever_beauty),
        ("kodak-vision3-500t", vision, vision),
        ("fujifilm-reala-500d", vision, vision),
        ("fujifilm-eterna-vivid-160", vision, vision),
    ] {
        for format in [2, 9, 16] {
            assert_eq!(load(format, stock, old).print.paper, new, "{stock}");
        }
        // 新文件里写明的相纸不动。
        assert_eq!(load(17, stock, old).print.paper, old, "{stock}");
    }
    // 2. 不是彩色负片：旧的库默认换成新的库默认。
    for stock in ["fujichrome-velvia-50", "kodak-tri-x-400", "acme-future-100"] {
        assert_eq!(load(16, stock, supra).print.paper, portra, "{stock}");
        assert_eq!(load(16, stock, premier).print.paper, premier, "{stock}");
    }
    // 3. 其他情况原样保留：手选的相纸、2383、直扫。
    for (stock, paper) in [
        ("kodak-portra-400", premier),
        ("kodak-portra-400", vision),
        ("kodak-portra-400", DIRECT_SCAN_STANDARD_ID),
        ("kodak-ektar-100", supra),
        ("fujicolor-superia-xtra-400", supra),
        ("kodak-vision3-500t", supra),
        ("kodak-gold-200", DIRECT_SCAN_SOFT_ID),
    ] {
        assert_eq!(load(16, stock, paper).print.paper, paper, "{stock}");
    }
}

#[test]
fn retired_cinema_pair_migrates_both_ids() {
    let text = "format = 16\n[film]\nstock = \"kodak-vision3-200t\"\n[print]\npaper = \"kodak-vision-premier-2393\"\n";
    let state = from_toml(text).unwrap().state;
    assert_eq!(state.film.stock, "kodak-vision3-500t");
    assert_eq!(state.print.paper, "kodak-vision-2383");
    let saved = to_toml(&state, "0.4.0").unwrap();
    assert!(!saved.contains("2393"));
    assert_eq!(from_toml(&saved).unwrap().state, state);
}

#[test]
fn format_14_sample_reads_back_and_migrates_v13() {
    let loaded = from_toml(FORMAT_14_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_14());
    assert_eq!(loaded.format, 14);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));

    // v13 旧配方自动迁移：完整保留构图/曲线/边框/调色，日期印记默认关闭。
    let v13 = from_toml(FORMAT_13_SAMPLE).unwrap();
    assert_eq!(v13.format, 13);
    assert_eq!(v13.state, sample_13());
    assert_eq!(v13.state.date_stamp, DateStamp::default());

    // 未知日期模式报错（不静默丢弃），高版本报 NewerFormat。
    let bad_mode = "format = 14\n[date_stamp]\nmode = \"custom\"\n";
    assert!(matches!(from_toml(bad_mode), Err(FileError::Params(_))));
    let newer = format!(
        "format = {}\n[date_stamp]\nmode = \"date\"\n",
        FORMAT_VERSION + 1
    );
    assert!(matches!(
        from_toml(&newer),
        Err(FileError::NewerFormat { found }) if found == i64::from(FORMAT_VERSION) + 1
    ));

    // 拷贝/粘贴风格保留日期印记模式（具体时间独立于 EditState，不会传播来源照片日期）。
    let src = sample_14();
    let stripped = src.stripped_for_style_copy();
    assert_eq!(stripped.date_stamp.mode, DateStampMode::DateTime);
    let mut dst = EditState::default();
    dst.composition.quarter_turns = 1;
    let applied = dst.apply_style(&stripped);
    assert_eq!(applied.date_stamp.mode, DateStampMode::DateTime);
    assert_eq!(applied.composition.quarter_turns, 1);

    // 日期印记模式切换支持 History 撤销/重做。
    let mut history = History::new(EditState::default());
    let mut s1 = history.current().clone();
    s1.date_stamp.mode = DateStampMode::Date;
    history.commit(s1);
    let mut s2 = history.current().clone();
    s2.date_stamp.mode = DateStampMode::DateTime;
    history.commit(s2);
    assert_eq!(history.current().date_stamp.mode, DateStampMode::DateTime);
    assert_eq!(history.undo().unwrap().date_stamp.mode, DateStampMode::Date);
    assert_eq!(history.undo().unwrap().date_stamp.mode, DateStampMode::Off);
    assert_eq!(history.redo().unwrap().date_stamp.mode, DateStampMode::Date);
}

#[test]
fn format_13_sample_reads_back_and_validates_composition() {
    let loaded = from_toml(FORMAT_13_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_13());
    assert_eq!(loaded.format, 13);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));

    // 非法构图：越界、反向、空窗、NaN/Inf、超范围旋转或校正角、零宽高比。
    for (body, key) in [
        ("crop = [-0.1, 0.0, 1.0, 1.0]", "composition.crop"),
        ("crop = [0.0, 0.0, 1.01, 1.0]", "composition.crop"),
        ("crop = [0.5, 0.0, 0.5, 1.0]", "composition.crop"),
        ("crop = [0.7, 0.0, 0.3, 1.0]", "composition.crop"),
        ("crop = [0.0, nan, 1.0, 1.0]", "composition.crop"),
        ("quarter_turns = 4", "composition.quarter_turns"),
        (
            "straighten_degrees = 45.1",
            "composition.straighten_degrees",
        ),
        (
            "straighten_degrees = -45.1",
            "composition.straighten_degrees",
        ),
        ("straighten_degrees = inf", "composition.straighten_degrees"),
        ("aspect = [0, 2]", "composition.aspect"),
        ("aspect = [3, 0]", "composition.aspect"),
    ] {
        let text = format!("format = 13\n[composition]\n{body}\n");
        match from_toml(&text) {
            Err(FileError::Invalid(invalid)) => {
                assert_eq!(invalid.key, key, "{text}");
                assert_eq!(invalid.code(), "edit.invalid_param");
            }
            other => panic!("{text}\n应为参数范围错误，实际：{other:?}"),
        }
    }

    // 拷贝/粘贴风格与构图复位语义：构图与 base_exposure 属照片级，风格不覆盖它们。
    let source_photo = sample_13();
    let stripped = source_photo.stripped_for_style_copy();
    assert_eq!(stripped.film.base_exposure, 0.0);
    assert_eq!(stripped.composition, Composition::default());
    assert_eq!(stripped.film.stock, source_photo.film.stock);
    assert_eq!(stripped.tone, source_photo.tone);
    assert_eq!(stripped.curve, source_photo.curve);
    assert_eq!(stripped.border, source_photo.border);

    let mut target_photo = EditState::default();
    target_photo.film.base_exposure = -0.75;
    target_photo.film.exposure = 0.25;
    target_photo.composition = Composition {
        crop: [0.2, 0.2, 0.8, 0.8],
        quarter_turns: 2,
        ..Default::default()
    };
    let applied = target_photo.apply_style(&source_photo);
    assert_eq!(applied.film.base_exposure, -0.75);
    assert_eq!(applied.film.exposure, 0.25);
    assert_eq!(applied.composition, target_photo.composition);
    assert_eq!(applied.tone, source_photo.tone);
    assert_eq!(applied.curve, source_photo.curve);
    assert_eq!(applied.border, source_photo.border);

    // 构图复位仅重置构图，保留所有调色参数。
    let mut reset_target = sample_13();
    reset_target.reset_composition();
    assert_eq!(reset_target.composition, Composition::default());
    assert_eq!(reset_target.film, sample_13().film);
    assert_eq!(reset_target.print, sample_13().print);
    assert_eq!(reset_target.tone, sample_13().tone);
    assert_eq!(reset_target.curve, sample_13().curve);
    assert_eq!(reset_target.border, sample_13().border);
}

#[test]
fn format_12_sample_reads_back_and_validates_curve() {
    let loaded = from_toml(FORMAT_12_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_12());
    assert_eq!(loaded.state.composition, Composition::default());
    assert_eq!(loaded.format, 12);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));

    // 非法曲线：少于 2 点、超过 16 点、横坐标非严格递增、越界或 NaN。
    for bad in [
        "[[0.0, 0.0]]",
        "[[0.0, 0.0], [0.5, 0.5], [0.5, 0.6], [1.0, 1.0]]",
        "[[0.0, 0.0], [0.6, 0.5], [0.4, 0.6], [1.0, 1.0]]",
        "[[-0.1, 0.0], [1.0, 1.0]]",
        "[[0.0, 0.0], [1.0, 1.2]]",
        "[[0.0, nan], [1.0, 1.0]]",
    ] {
        let text = format!("format = 12\n[curve]\nrgb = {bad}\n");
        match from_toml(&text) {
            Err(FileError::Invalid(invalid)) => assert_eq!(invalid.key, "curve.rgb"),
            other => panic!("{text}\n{other:?}"),
        }
    }
    let too_many: Vec<[f64; 2]> = (0..17)
        .map(|i| [i as f64 / 16.0, i as f64 / 16.0])
        .collect();
    let mut bad_state = EditState::default();
    bad_state.curve.r = too_many;
    assert_eq!(bad_state.validate().unwrap_err().key, "curve.r");
}

#[test]
fn format_11_sample_reads_back() {
    let loaded = from_toml(FORMAT_11_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_11());
    assert_eq!(loaded.state.film.effective_exposure(), 1.75);
    assert_eq!(loaded.format, 11);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
    for bad in ["25.0", "-25.0", "nan", "inf"] {
        let text = format!("format = 11\n[film]\nbase_exposure = {bad}\n");
        match from_toml(&text) {
            Err(FileError::Invalid(invalid)) => assert_eq!(invalid.key, "film.base_exposure"),
            other => panic!("{text}\n{other:?}"),
        }
    }
}

/// 第 10 版样本迁移：缺省 `base_exposure` 自动取 `0.0`，原有参数一个不变。
#[test]
fn format_10_sample_reads_back() {
    let loaded = from_toml(FORMAT_10_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_10());
    assert_eq!(loaded.format, 10);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
    // 边框枚举值全部往返，认不得的值与越界宽度报错。
    for style in BorderStyle::ALL {
        let mut s = EditState::default();
        s.border.style = style;
        let text = to_toml(&s, "0.1.0").unwrap();
        assert!(
            text.contains(&format!("style = \"{}\"", style.id())),
            "{text}"
        );
        assert_eq!(from_toml(&text).unwrap().state, s);
    }
    // 早期别名 "strip" 自动映射为 Strip135。
    let legacy_strip = from_toml("format = 10\n[border]\nstyle = \"strip\"\n").unwrap();
    assert_eq!(legacy_strip.state.border.style, BorderStyle::Strip135);
    for tone in PaperBorderTone::ALL {
        let mut s = EditState::default();
        s.border.paper_tone = tone;
        let text = to_toml(&s, "0.1.0").unwrap();
        assert!(
            text.contains(&format!("paper_tone = \"{}\"", tone.id())),
            "{text}"
        );
        assert_eq!(from_toml(&text).unwrap().state, s);
    }
    for bad in ["\"polaroid\"", "\"\"", "1"] {
        let text = format!("format = 10\n[border]\nstyle = {bad}\n");
        assert!(matches!(
            from_toml(&text).unwrap_err(),
            FileError::Params(_)
        ));
    }
    for (val, ok) in [
        ("0.5", true),
        ("2.0", true),
        ("0.49", false),
        ("2.01", false),
        ("nan", false),
    ] {
        let text = format!("format = 10\n[border]\nwidth = {val}\n");
        match from_toml(&text) {
            Ok(_) => assert!(ok, "{text}"),
            Err(FileError::Invalid(invalid)) => {
                assert!(!ok, "{text}");
                assert_eq!(invalid.key, "border.width");
            }
            Err(other) => panic!("{text}\n{other}"),
        }
    }
}

/// 第 9 版样本迁移：缺省 `[border]` 自动取默认值（无边框），原有参数一个不变。
#[test]
fn format_9_sample_migrates() {
    let loaded = from_toml(FORMAT_9_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_9());
    assert_eq!(loaded.state.border, Border::default());
    assert_eq!(loaded.format, 9);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
    // 两种内置底片直扫编号都能原样读写。
    for id in [DIRECT_SCAN_STANDARD_ID, DIRECT_SCAN_SOFT_ID] {
        let mut s = EditState::default();
        s.print.paper = id.to_string();
        let text = to_toml(&s, "0.1.0").unwrap();
        assert_eq!(from_toml(&text).unwrap().state.print.paper, id);
    }
}

/// 第 8 版样本迁移：`light`、`dir` 静默去掉，光晕 1.25 → 31.25，新参数取默认值（film-data.md 第 5.7 节）。
#[test]
fn format_8_sample_migrates() {
    let loaded = from_toml(FORMAT_8_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_8());
    assert_eq!(loaded.state.film.halation, 31.25);
    assert_eq!(loaded.state.film.temperature, 0.0);
    assert_eq!(loaded.state.tone, Tone::default());
    assert_eq!(loaded.state.border, Border::default());
    assert_eq!(loaded.format, 8);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
    // 迁移以后存回去就是当前版本，不再有 `light`、`dir`。
    let text = to_toml(&loaded.state, "0.1.0").unwrap();
    assert!(
        text.starts_with(&format!("format = {FORMAT_VERSION}\n")),
        "{text}"
    );
    assert!(
        !text.contains("\nlight =") && !text.contains("\ndir ="),
        "{text}"
    );
}

/// 第 7 版样本迁移：缺省 `surface` 自动取 `clean`，原有参数一个不变（film-data.md 第 5.6 节）。
#[test]
fn format_7_sample_migrates() {
    let loaded = from_toml(FORMAT_7_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_7());
    assert_eq!(loaded.state.print.surface, PrintSurface::Clean);
    assert_eq!(loaded.format, 7);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// 纸面质感的每个编号都能读写；认不得的编号报错，不静默回退到 clean。
#[test]
fn print_surfaces_round_trip_and_unknown_surfaces_are_rejected() {
    for surface in PrintSurface::ALL {
        let mut state = EditState::default();
        state.print.surface = surface;
        let text = to_toml(&state, "0.1.0").unwrap();
        assert!(
            text.contains(&format!("surface = \"{}\"", surface.id())),
            "{text}"
        );
        assert_eq!(from_toml(&text).unwrap().state, state);
    }
    for value in ["\"pearl\"", "\"satin\"", "\"\"", "1", "true"] {
        let text = format!("format = 9\n[print]\nsurface = {value}\n");
        let error = from_toml(&text).unwrap_err();
        assert!(matches!(error, FileError::Params(_)), "{text}\n{error}");
    }
}

/// 第 6 版样本迁移：原有显式 `paper = "kodak-portra-endura"` 严格保留，不被新默认相纸覆盖（film-data.md 第 5.5 节）。
#[test]
fn format_6_sample_migrates() {
    let loaded = from_toml(FORMAT_6_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_6());
    assert_eq!(loaded.state.print.paper, "kodak-portra-endura");
    assert_eq!(loaded.format, 6);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// 第 5 版（阶段 3 黑白）：黑白三项原样读，`dir` 去掉、光晕乘 25。
#[test]
fn format_5_sample_migrates() {
    let loaded = from_toml(FORMAT_5_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_5());
    assert_eq!(loaded.format, 5);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// 第 4 版没有黑白三项：取默认值，原有参数一个不变（film-data.md 第 5.3 节）。
#[test]
fn format_4_sample_migrates() {
    let loaded = from_toml(FORMAT_4_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_4());
    assert_eq!(loaded.state.film.bw_filter, BwFilter::None);
    assert_eq!(loaded.state.print.bw_paper, DEFAULT_BW_PAPER);
    assert_eq!(loaded.state.print.bw_grade, 2.0);
    assert_eq!(loaded.format, 4);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// 镜头滤镜的每个编号都能读写；认不得的编号报错（同画幅）。号数 [−1, 5]（第 22.7 节）。
#[test]
fn bw_params_round_trip_and_bad_values_are_rejected() {
    for filter in BwFilter::ALL {
        let mut state = EditState::default();
        state.film.bw_filter = filter;
        let text = to_toml(&state, "0.1.0").unwrap();
        assert!(
            text.contains(&format!("bw_filter = \"{}\"", filter.id())),
            "{text}"
        );
        assert_eq!(from_toml(&text).unwrap().state, state);
    }
    for value in ["\"blue\"", "\"\"", "8", "true"] {
        let text = format!("format = 9\n[film]\nbw_filter = {value}\n");
        let error = from_toml(&text).unwrap_err();
        assert!(matches!(error, FileError::Params(_)), "{text}\n{error}");
    }
    for (value, ok) in [
        ("-1.0", true),
        ("5", true),
        ("2.5", true),
        ("-1.01", false),
        ("5.5", false),
        ("nan", false),
    ] {
        let text = format!("format = 9\n[print]\nbw_grade = {value}\n");
        match from_toml(&text) {
            Ok(_) => assert!(ok, "{text}"),
            Err(FileError::Invalid(invalid)) => {
                assert!(!ok, "{text}");
                assert_eq!(invalid.key, "print.bw_grade");
            }
            Err(other) => panic!("{text}\n{other}"),
        }
    }
}

/// 第 3 版没有画幅：按 135 读（以前渲染的就是 135）。
#[test]
fn format_3_sample_migrates() {
    let loaded = from_toml(FORMAT_3_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_3());
    assert_eq!(loaded.format, 3);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// v1–v15 的旧 `film.frame` 与 `film.grain` 一律静默丢弃并取默认值 `Weak`（D-50）。
#[test]
fn old_frame_and_grain_are_silently_dropped() {
    for format in 3..=15 {
        for (key, value) in [
            ("frame", "\"135\""),
            ("frame", "\"super16\""),
            ("frame", "\"unknown_frame\""),
            ("grain", "0.0"),
            ("grain", "1.5"),
            ("grain", "99.0"),
        ] {
            let text = format!("format = {format}\n[film]\n{key} = {value}\n");
            let loaded = from_toml(&text).unwrap_or_else(|e| panic!("{text}\n{e}"));
            assert_eq!(loaded.state.grain, Grain::default(), "{text}");
        }
    }
}

/// 第 16–18 版的 `[grain]`：`medium`、`strong` 改名为 `weak`、`medium`，放大倍数不变（D-57）；第 16、17 版的
/// `size` 静默丢掉（D-56）。再存就是第 19 版，不会再改一次。
#[test]
fn old_grain_steps_shift_down_and_size_is_dropped() {
    use GrainRoughness::{Medium, Off, Strong, Weak};
    // 旧档位的编号、旧的放大倍数、现在的档位。
    let steps = [
        ("off", None, Off),
        ("weak", None, Weak),
        ("medium", Some(std::f64::consts::SQRT_2), Weak),
        ("strong", Some(2.0), Medium),
    ];
    for (id, enlargement, roughness) in steps {
        if let Some(m) = enlargement {
            assert_eq!(roughness.enlargement(), m, "{id}");
        }
        let text = format!("format = 18\n[grain]\nroughness = \"{id}\"\n");
        let loaded = from_toml(&text).unwrap();
        assert_eq!(
            (loaded.format, loaded.state.grain),
            (18, Grain { roughness })
        );
    }
    for roughness in [Off, Weak, Medium, Strong] {
        let text = format!("format = 19\n[grain]\nroughness = \"{}\"\n", roughness.id());
        assert_eq!(from_toml(&text).unwrap().state.grain, Grain { roughness });
    }

    for format in [16, 17] {
        for (id, _, roughness) in steps {
            for size in ["small", "medium", "large"] {
                let text = format!(
                    "format = {format}\n[film]\nexposure = 0.5\n[grain]\nroughness = \"{id}\"\nsize = \"{size}\"\n"
                );
                let loaded = from_toml(&text).unwrap_or_else(|e| panic!("{text}\n{e}"));
                let expected = EditState {
                    grain: Grain { roughness },
                    ..with_ev(0.5)
                };
                assert_eq!(
                    (loaded.format, &loaded.state),
                    (format, &expected),
                    "{text}"
                );
                let written = to_toml(&loaded.state, "test").unwrap();
                assert!(!written.contains("size ="), "{written}");
                assert_eq!(from_toml(&written).unwrap().state, expected);
            }
        }
        // 只写了尺寸的，档位取默认值。
        let text = format!("format = {format}\n[grain]\nsize = \"large\"\n");
        assert_eq!(from_toml(&text).unwrap().state.grain, Grain::default());
    }
}

/// 第 6–8 版的场景光源（含认不得的编号）和 `dir`（含超出旧范围的值）读的时候都静默去掉；
/// 第 9 版不再认这两个键（film-data.md 第 5.7 节）。
#[test]
fn removed_light_and_dir_are_dropped_from_old_files_only() {
    for format in 3..=8 {
        for (key, value) in [
            ("light", "\"D55\""),
            ("light", "\"blackbody-3200\""),
            ("light", "\"F2\""),
            ("light", "5500"),
            ("dir", "0.0"),
            ("dir", "1.0"),
            ("dir", "5.1"),
        ] {
            let text = format!("format = {format}\n[film]\n{key} = {value}\nexposure = 0.5\n");
            let state = from_toml(&text)
                .unwrap_or_else(|error| panic!("{text}\n{error}"))
                .state;
            assert_eq!(state, with_ev(0.5), "{text}");
        }
    }
    for (key, value) in [("light", "\"matched\""), ("dir", "1.0")] {
        let text = format!("format = 9\n[film]\n{key} = {value}\n");
        let error = from_toml(&text).unwrap_err();
        assert!(matches!(error, FileError::Params(_)), "{text}\n{error}");
    }
}

/// 旧光晕倍率乘 25（夹到 [0, 100]）；倍率不是有限数或超出旧范围 [0, 5] 时报参数范围错误；
/// 第 9 版直接按 0–100 读。
#[test]
fn old_halation_multiplier_is_rescaled() {
    for (value, expected) in [
        ("0.0", 0.0),
        ("1.0", 25.0),
        ("1", 25.0),
        ("2.0", 50.0),
        ("0.04", 1.0),
        ("4.0", 100.0),
        ("5.0", 100.0),
    ] {
        let text = format!("format = 8\n[film]\nhalation = {value}\n");
        let state = from_toml(&text).unwrap().state;
        assert_eq!(state.film.halation, expected, "{text}");
    }
    for value in ["-0.1", "5.01", "nan", "inf"] {
        let text = format!("format = 7\n[film]\nhalation = {value}\n");
        match from_toml(&text).unwrap_err() {
            FileError::Invalid(invalid) => assert_eq!(invalid.key, "film.halation", "{text}"),
            other => panic!("{text}\n{other}"),
        }
    }
    let text = "format = 8\n[film]\nhalation = \"strong\"\n";
    assert!(matches!(from_toml(text).unwrap_err(), FileError::Params(_)));
    for (value, ok) in [
        ("0.0", true),
        ("25.0", true),
        ("100", true),
        ("100.5", false),
    ] {
        let text = format!("format = 9\n[film]\nhalation = {value}\n");
        assert_eq!(from_toml(&text).is_ok(), ok, "{text}");
    }
    // 第 1、2 版没有光晕：取默认值 25。
    assert_eq!(from_toml("format = 2").unwrap().state.film.halation, 25.0);
    assert_eq!(from_toml("format = 1").unwrap().state.film.halation, 25.0);
}

/// 第 9 版新参数的范围（film-data.md 第 5.7 节）：色温、色调 ±200，影调四项 ±100，色彩深度 [0, 100]。
#[test]
fn format_9_params_out_of_range_are_rejected() {
    for (section, key, value, ok) in [
        ("film", "temperature", "200.0", true),
        ("film", "temperature", "-200.5", false),
        ("film", "tint", "-200", true),
        ("film", "tint", "nan", false),
        ("tone", "contrast", "100", true),
        ("tone", "contrast", "100.5", false),
        ("tone", "highlights", "-100", true),
        ("tone", "shadows", "inf", false),
        ("tone", "saturation", "-101", false),
        ("tone", "color_depth", "0", true),
        ("tone", "color_depth", "100", true),
        ("tone", "color_depth", "-1", false),
        ("tone", "color_depth", "101", false),
    ] {
        let text = format!("format = 9\n[{section}]\n{key} = {value}\n");
        match from_toml(&text) {
            Ok(_) => assert!(ok, "{text}"),
            Err(FileError::Invalid(invalid)) => {
                assert!(!ok, "{text}");
                assert_eq!(invalid.key, format!("{section}.{key}"));
            }
            Err(other) => panic!("{text}\n{other}"),
        }
    }
    let error = from_toml("format = 9\n[tone]\nclarity = 1.0\n").unwrap_err();
    assert!(matches!(error, FileError::Params(_)), "{error}");
}

#[test]
fn format_2_sample_migrates() {
    let loaded = from_toml(FORMAT_2_SAMPLE).unwrap();
    assert_eq!(loaded.state, sample_2());
    assert_eq!(loaded.format, 2);
    assert_eq!(loaded.app.as_deref(), Some("0.1.0"));
}

/// 第 1 版：`ev` 搬到负片曝光，其余取默认值（第一对、印放全 0）。
#[test]
fn format_1_sample_migrates() {
    let loaded = from_toml(FORMAT_1_SAMPLE).unwrap();
    assert_eq!(loaded.state, with_ev(0.5));
    assert_eq!(loaded.format, 1);
    assert_eq!(loaded.state.film.stock, "kodak-portra-400");
    assert_eq!(loaded.state.print, Print::default());
}

/// 找不到胶片包的编号原样读、原样写（film-data.md 第 5 节）。
#[test]
fn unknown_stock_ids_are_kept() {
    let text = "format = 2\n[film]\nstock = \"acme-future-100\"\n[print]\npaper = \"acme-paper\"\n";
    let state = from_toml(text).unwrap().state;
    assert_eq!(state.film.stock, "acme-future-100");
    let again = from_toml(&to_toml(&state, "0.1.0").unwrap()).unwrap().state;
    assert_eq!(again, state);
}

/// 印放曝光 ±20 档、滤色 ±200 CC（胶片模型规格第 13.2 节）。
#[test]
fn print_params_out_of_range_are_rejected() {
    for (key, value, ok) in [
        ("exposure", "20.0", true),
        ("exposure", "-20.5", false),
        ("cyan", "200", true),
        ("magenta", "-200.5", false),
        ("yellow", "1e3", false),
    ] {
        let text = format!("format = 2\n[print]\n{key} = {value}\n");
        match from_toml(&text) {
            Ok(_) => assert!(ok, "{text}"),
            Err(FileError::Invalid(invalid)) => {
                assert!(!ok, "{text}");
                assert_eq!(invalid.key, format!("print.{key}"));
            }
            Err(other) => panic!("{text}\n{other}"),
        }
    }
}

#[test]
fn round_trip_is_exact() {
    // 十进制写不准的数、极小的数、负零、整数值、范围端点和紧挨着端点的数：TOML 文本往返后
    // 都要逐位相同。曝光的范围是 ±20 档，更大的数读写时会被拒绝（见下面的范围测试）。
    let below_limit = f64::from_bits(20.0f64.to_bits() - 1);
    let values = [
        0.0,
        -0.0,
        0.5,
        0.1,
        -1.0 / 3.0,
        2.0 / 3.0,
        1e-300,
        f64::MIN_POSITIVE,
        5e-324,
        -12.345_678_9,
        20.0,
        -20.0,
        below_limit,
        -below_limit,
        12.0,
    ];
    for ev in values {
        let state = with_ev(ev);
        let text = to_toml(&state, "0.1.0").unwrap();
        let loaded = from_toml(&text).unwrap_or_else(|error| panic!("{text}\n读不回：{error}"));
        assert_same_bits(&state, &loaded.state);
        assert_eq!(loaded.format, FORMAT_VERSION);
    }
}

#[test]
fn default_state_round_trips() {
    let text = to_toml(&EditState::default(), "9.9.9").unwrap();
    let loaded = from_toml(&text).unwrap();
    assert_eq!(loaded.state, EditState::default());
    assert_eq!(loaded.app.as_deref(), Some("9.9.9"));
}

#[test]
fn app_with_special_characters_round_trips() {
    let app = "Komo 1.0 \"测试\" \\ 版";
    let text = to_toml(&EditState::default(), app).unwrap();
    assert_eq!(from_toml(&text).unwrap().app.as_deref(), Some(app));
}

#[test]
fn writing_rejects_non_finite_values() {
    for ev in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let error = to_toml(&with_ev(ev), "0.1.0").unwrap_err();
        assert_eq!(error.key, "film.exposure");
    }
}

// ---------------------------------------------------------------------------
// 格式版本
// ---------------------------------------------------------------------------

#[test]
fn missing_format_is_rejected() {
    let error = from_toml("app = \"0.1.0\"\n[exposure]\nev = 0.5\n").unwrap_err();
    assert_eq!(error, FileError::MissingFormat);
}

#[test]
fn non_integer_format_is_rejected() {
    for text in [
        "format = \"1\"",
        "format = 1.0",
        "format = true",
        "[format]",
    ] {
        assert_eq!(
            from_toml(text).unwrap_err(),
            FileError::FormatNotInteger,
            "{text}"
        );
    }
}

#[test]
fn newer_format_is_rejected_before_reading_params() {
    // 新版本的文件可能有本程序认不得的参数；要报“格式太新”，而不是“参数不对”，
    // 外壳据此不覆盖这个文件。
    let next = i64::from(FORMAT_VERSION) + 1;
    let text = format!("format = {next}\napp = \"9.0.0\"\n[grade]\nlift = 1.0\n");
    let error = from_toml(&text).unwrap_err();
    assert_eq!(error, FileError::NewerFormat { found: next });
    assert!(error.to_string().contains("请升级程序"), "{error}");

    let error = from_toml(&format!("format = {}", i64::MAX)).unwrap_err();
    assert_eq!(error, FileError::NewerFormat { found: i64::MAX });
}

#[test]
fn film_effect_params_out_of_range_are_rejected() {
    for (key, value, ok) in [
        ("halation", "0.0", true),
        ("halation", "5.0", true),
        ("halation", "-0.1", false),
    ] {
        let text = format!("format = 3\n[film]\n{key} = {value}\n");
        match from_toml(&text) {
            Ok(_) => assert!(ok, "{text}"),
            Err(FileError::Invalid(invalid)) => {
                assert!(!ok, "{text}");
                assert_eq!(invalid.key, format!("film.{key}"));
            }
            Err(other) => panic!("{text}\n{other}"),
        }
    }
}

#[test]
fn older_than_supported_format_is_rejected() {
    for found in [0, -1, i64::MIN] {
        let error = from_toml(&format!("format = {found}")).unwrap_err();
        assert_eq!(error, FileError::UnsupportedFormat { found });
    }
}

#[test]
fn current_format_is_accepted() {
    let loaded = from_toml(&format!("format = {FORMAT_VERSION}")).unwrap();
    assert_eq!(loaded.format, FORMAT_VERSION);
}

// ---------------------------------------------------------------------------
// 其余读取规则
// ---------------------------------------------------------------------------

#[test]
fn missing_app_is_allowed() {
    let loaded = from_toml("format = 1\n[exposure]\nev = -1.5\n").unwrap();
    assert_eq!(loaded.app, None);
    assert_eq!(loaded.state, with_ev(-1.5));
}

#[test]
fn non_string_app_is_rejected() {
    assert_eq!(
        from_toml("format = 1\napp = 1").unwrap_err(),
        FileError::AppNotString
    );
}

#[test]
fn missing_params_take_defaults() {
    assert_eq!(from_toml("format = 1").unwrap().state, EditState::default());
    assert_eq!(
        from_toml("format = 1\n[exposure]\n").unwrap().state,
        EditState::default()
    );
}

#[test]
fn integer_values_are_read_as_numbers() {
    // 手写预设时常写成整数。
    let loaded = from_toml("format = 1\n[exposure]\nev = -2\n").unwrap();
    assert_eq!(loaded.state, with_ev(-2.0));
}

#[test]
fn unknown_keys_are_rejected() {
    let cases = [
        "format = 1\nunknown = 1\n",
        "format = 1\n[film]\nid = \"N0001\"\n",
        "format = 1\n[exposure]\nev = 0.5\nstops = 1.0\n",
        "format = 1\n[exposure]\nEV = 0.5\n",
        "format = 2\n[exposure]\nev = 0.5\n",
        "format = 2\n[film]\nev = 0.5\n",
        "format = 2\n[print]\nfilter = 0.5\n",
    ];
    for text in cases {
        let error = from_toml(text).unwrap_err();
        assert!(matches!(error, FileError::Params(_)), "{text}\n{error}");
    }
}

#[test]
fn wrong_types_are_rejected() {
    let cases = [
        "format = 1\nexposure = 0.5\n",
        "format = 1\n[exposure]\nev = \"0.5\"\n",
        "format = 1\n[exposure]\nev = true\n",
    ];
    for text in cases {
        let error = from_toml(text).unwrap_err();
        assert!(matches!(error, FileError::Params(_)), "{text}\n{error}");
    }
}

#[test]
fn non_finite_values_are_rejected() {
    for value in ["nan", "inf", "-inf", "+nan"] {
        let text = format!("format = 1\n[exposure]\nev = {value}\n");
        let error = from_toml(&text).unwrap_err();
        match error {
            FileError::Invalid(invalid) => assert_eq!(invalid.key, "film.exposure"),
            other => panic!("{text}\n应该是参数范围错误，实际：{other}"),
        }
    }
}

/// 负片曝光的范围是 ±20 档（胶片模型规格第 1.5 节），端点本身可以。第 1 版的 `ev` 搬过去以后同样检查。
#[test]
fn exposure_out_of_range_is_rejected() {
    for value in ["20.0", "-20.0", "0.0"] {
        let text = format!("format = 1\n[exposure]\nev = {value}\n");
        assert!(from_toml(&text).is_ok(), "{text}");
    }
    for value in ["20.001", "-20.5", "1e3"] {
        let text = format!("format = 1\n[exposure]\nev = {value}\n");
        match from_toml(&text).unwrap_err() {
            FileError::Invalid(invalid) => {
                assert_eq!(invalid.key, "film.exposure");
                assert!(invalid.reason.contains("超出范围"), "{}", invalid.reason);
            }
            other => panic!("{text}\n应该是参数范围错误，实际：{other}"),
        }
    }
}

#[test]
fn malformed_toml_is_rejected() {
    for text in [
        "format = ",
        "format = 1\n[exposure\n",
        "format = 1\nformat = 1\n",
    ] {
        let error = from_toml(text).unwrap_err();
        assert!(matches!(error, FileError::Syntax(_)), "{text}\n{error}");
    }
}

// ---------------------------------------------------------------------------
// 撤销和重做
// ---------------------------------------------------------------------------

#[test]
fn new_history_has_nothing_to_undo_or_redo() {
    let mut history = History::new(with_ev(1.0));
    assert_eq!(history.current(), &with_ev(1.0));
    assert_eq!((history.undo_steps(), history.redo_steps()), (0, 0));
    assert_eq!(history.undo(), None);
    assert_eq!(history.redo(), None);
    assert_eq!(history.current(), &with_ev(1.0));
}

#[test]
fn undo_and_redo_swap_values() {
    let mut history = History::new(with_ev(0.0));
    assert!(history.commit(with_ev(1.0)));
    assert!(history.commit(with_ev(2.0)));
    assert_eq!((history.undo_steps(), history.redo_steps()), (2, 0));

    assert_eq!(history.undo(), Some(&with_ev(1.0)));
    assert_eq!(history.undo(), Some(&with_ev(0.0)));
    assert_eq!(history.undo(), None);
    assert_eq!(history.current(), &with_ev(0.0));
    assert_eq!((history.undo_steps(), history.redo_steps()), (0, 2));

    assert_eq!(history.redo(), Some(&with_ev(1.0)));
    assert_eq!(history.redo(), Some(&with_ev(2.0)));
    assert_eq!(history.redo(), None);
    assert_eq!(history.current(), &with_ev(2.0));
}

#[test]
fn commit_after_undo_drops_redo() {
    let mut history = History::new(with_ev(0.0));
    history.commit(with_ev(1.0));
    history.commit(with_ev(2.0));
    history.undo();
    assert!(history.commit(with_ev(5.0)));
    assert_eq!(history.redo_steps(), 0);
    assert_eq!(history.redo(), None);
    assert_eq!(history.undo(), Some(&with_ev(1.0)));
    assert_eq!(history.undo(), Some(&with_ev(0.0)));
}

#[test]
fn committing_the_same_value_is_not_a_step() {
    let mut history = History::new(with_ev(0.0));
    assert!(!history.commit(with_ev(0.0)));
    assert!(history.commit(with_ev(1.0)));
    assert!(!history.commit(with_ev(1.0)));
    assert_eq!(history.undo_steps(), 1);

    // 撤销后提交一个和当前相同的值，也不算一步，重做栈保留。
    history.undo();
    assert!(!history.commit(with_ev(0.0)));
    assert_eq!(history.redo_steps(), 1);
}

#[test]
fn history_is_unlimited() {
    const STEPS: usize = 100_000;
    let mut history = History::new(EditState::default());
    for step in 1..=STEPS {
        assert!(history.commit(with_ev(step as f64)));
    }
    assert_eq!(history.undo_steps(), STEPS);
    for step in (0..STEPS).rev() {
        assert_eq!(history.undo(), Some(&with_ev(step as f64)));
    }
    assert_eq!(history.current(), &EditState::default());
    for step in 1..=STEPS {
        assert_eq!(history.redo(), Some(&with_ev(step as f64)));
    }
    assert_eq!(history.redo(), None);
}

#[test]
fn saved_state_restores_into_a_new_history() {
    // 关掉再打开：存下当前值，读回来作为新历史的起点（撤销历史不存）。
    let mut history = History::new(EditState::default());
    history.commit(with_ev(0.25));
    history.commit(with_ev(-0.75));
    let text = to_toml(history.current(), "0.1.0").unwrap();

    let reopened = History::new(from_toml(&text).unwrap().state);
    assert_eq!(reopened.current(), &with_ev(-0.75));
    assert_eq!(reopened.undo_steps(), 0);
}
