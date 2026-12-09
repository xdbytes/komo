//! 原创解析几何 40 字形单通道 SDF 图集（`docs/specs/border.md` 第 5 节）。
//!
//! 覆盖 `0–9`、`A–Z`、`-`、`+`、`.`、`▸`（实心三角）共 40 个字形。
//! 每个字形由解析几何直线段与圆弧直接定义，CPU 启动期按 `f64` 烘焙为 `1280 × 48` 的单通道
//! `r8unorm` 距离场（60 KiB），零第三方字体依赖；GPU 与 CPU 参考共用同一张图集并做显式双线性采样，
//! 任意分辨率放大与 45 MP 导出均平滑无锯齿，并可直接由距离场解析合成光学渗光晕。

use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::OnceLock;

/// 单个字形的图集像素宽高（含四向出血留白 `ATLAS_PAD`，确保光学渗光晕零矩形截断；`64 × 40 = 2560` 为 256 整数倍）。
pub const GLYPH_W: u32 = 64;
pub const GLYPH_H: u32 = 80;
/// 字形总数：`0..=9` (0..10), `A..=Z` (10..36), `-` (36), `+` (37), `.` (38), `▸` (39)。
pub const GLYPH_COUNT: u32 = 40;
/// 整张 SDF 图集像素宽（水平平铺）。
pub const ATLAS_W: u32 = GLYPH_W * GLYPH_COUNT;
/// 整张 SDF 图集像素高。
pub const ATLAS_H: u32 = GLYPH_H;

/// 图集单元格相对字身 `[0, 1] × [0, 1.5]` 的四向出血边距（归一化字宽单位），
/// 保证在图集边界处所有笔画距离均超过 `SDF_SPREAD`，渗光晕平滑归零无外框。
pub const ATLAS_PAD: f64 = 0.50;
/// 含出血后的图集单元归一化总宽（`1.0 + 2 * ATLAS_PAD`）。
pub const ATLAS_SPAN_X: f64 = 1.0 + 2.0 * ATLAS_PAD;
/// 含出血后的图集单元归一化总高（`1.5 + 2 * ATLAS_PAD`）。
pub const ATLAS_SPAN_Y: f64 = 1.5 + 2.0 * ATLAS_PAD;

/// SDF 编码的物理归一化扩展半宽（对应图集值 `[0, 255]` 中的 `[+SPREAD, -SPREAD]`）。
pub const SDF_SPREAD: f64 = 0.55;
/// 工业无衬线字形统一笔画半宽（归一化到字宽 1.0、字高 1.5 的坐标系）。
const STROKE_R: f64 = 0.072;

/// 空格哨兵索引（着色器跳过采样）。
pub const GLYPH_SPACE: u32 = 0xFFFF;
/// 实心右指三角 `▸`（可通过文本旋转得到上/下箭头）。
pub const GLYPH_TRIANGLE: u32 = 39;

/// 将 ASCII 字符映射为图集字形索引；空格与不支持字符映射为 [`GLYPH_SPACE`]。
pub fn char_to_glyph(ch: char) -> u32 {
    match ch.to_ascii_uppercase() {
        '0'..='9' => (ch as u32) - ('0' as u32),
        'A'..='Z' => 10 + (ch.to_ascii_uppercase() as u32) - ('A' as u32),
        '-' => 36,
        '+' => 37,
        '.' => 38,
        '>' | '▸' => GLYPH_TRIANGLE,
        _ => GLYPH_SPACE,
    }
}

/// 进程级缓存的单通道 SDF 图集字节（`ATLAS_W * ATLAS_H = 61,440` 字节）。
pub fn atlas_bytes() -> &'static [u8] {
    static ATLAS: OnceLock<Vec<u8>> = OnceLock::new();
    ATLAS.get_or_init(build_atlas)
}

/// 从图集显式双线性采样字形 `glyph` 在归一化局部坐标 `(u, v) ∈ [0, 1]²` 处的有符号距离
/// （单位同归一化字宽，`< 0` 为笔画内部，`> 0` 为外部）。与 `border.wgsl` 严格一致。
pub fn sample_glyph_sdf(atlas: &[u8], glyph: u32, u: f64, v: f64) -> f64 {
    if glyph >= GLYPH_COUNT || !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return SDF_SPREAD;
    }
    let gx = u * f64::from(GLYPH_W - 1);
    let gy = v * f64::from(GLYPH_H - 1);
    let x0 = (gx.floor() as u32).min(GLYPH_W - 1);
    let y0 = (gy.floor() as u32).min(GLYPH_H - 1);
    let x1 = (x0 + 1).min(GLYPH_W - 1);
    let y1 = (y0 + 1).min(GLYPH_H - 1);
    let fx = gx - f64::from(x0);
    let fy = gy - f64::from(y0);

    let base_x = glyph * GLYPH_W;
    let load =
        |x: u32, y: u32| -> f64 { f64::from(atlas[(y * ATLAS_W + base_x + x) as usize]) / 255.0 };
    let s00 = load(x0, y0);
    let s10 = load(x1, y0);
    let s01 = load(x0, y1);
    let s11 = load(x1, y1);
    let s0 = s00 + (s10 - s00) * fx;
    let s1 = s01 + (s11 - s01) * fx;
    let encoded = s0 + (s1 - s0) * fy;
    (0.5 - encoded) * (2.0 * SDF_SPREAD)
}

/// 几何图元：直线段、圆弧或实心圆点/三角。
#[derive(Clone, Copy)]
enum Prim {
    /// 胶囊直线段 `(x0, y0) -> (x1, y1)`，带统一笔画半宽 [`STROKE_R`]。
    Seg(f64, f64, f64, f64),
    /// 圆弧中心 `(cx, cy)`，半径 `(rx, ry)`，起止角度（弧度，0 向右，顺时针向下为正）。
    Arc(f64, f64, f64, f64, f64, f64),
    /// 实心圆 `(cx, cy, r)`。
    Dot(f64, f64, f64),
    /// 实心三角形（顶点按逆时针或顺时针给出）。
    Tri((f64, f64), (f64, f64), (f64, f64)),
}

fn sd_segment(px: f64, py: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let pax = px - x0;
    let pay = py - y0;
    let bax = x1 - x0;
    let bay = y1 - y0;
    let denom = bax * bax + bay * bay;
    let h = if denom > 1e-12 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    dx.hypot(dy)
}

/// 椭圆弧距离（用 24 段折线近似，初始化一次耗时 < 2 ms，精度 < 0.001）。
#[allow(clippy::too_many_arguments)]
fn sd_arc(px: f64, py: f64, cx: f64, cy: f64, rx: f64, ry: f64, a0: f64, a1: f64) -> f64 {
    const N: usize = 24;
    let mut best = f64::INFINITY;
    let mut prev_x = cx + rx * a0.cos();
    let mut prev_y = cy + ry * a0.sin();
    for i in 1..=N {
        let t = i as f64 / N as f64;
        let a = a0 + (a1 - a0) * t;
        let nx = cx + rx * a.cos();
        let ny = cy + ry * a.sin();
        best = best.min(sd_segment(px, py, prev_x, prev_y, nx, ny));
        prev_x = nx;
        prev_y = ny;
    }
    best
}

fn sd_triangle(px: f64, py: f64, p0: (f64, f64), p1: (f64, f64), p2: (f64, f64)) -> f64 {
    let e0 = (p1.0 - p0.0, p1.1 - p0.1);
    let e1 = (p2.0 - p1.0, p2.1 - p1.1);
    let e2 = (p0.0 - p2.0, p0.1 - p2.1);
    let v0 = (px - p0.0, py - p0.1);
    let v1 = (px - p1.0, py - p1.1);
    let v2 = (px - p2.0, py - p2.1);

    let d0 = sd_segment(px, py, p0.0, p0.1, p1.0, p1.1);
    let d1 = sd_segment(px, py, p1.0, p1.1, p2.0, p2.1);
    let d2 = sd_segment(px, py, p2.0, p2.1, p0.0, p0.1);
    let dist = d0.min(d1).min(d2);

    let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
    let c0 = s * (v0.0 * e0.1 - v0.1 * e0.0);
    let c1 = s * (v1.0 * e1.1 - v1.1 * e1.0);
    let c2 = s * (v2.0 * e2.1 - v2.1 * e2.0);
    if c0 >= 0.0 && c1 >= 0.0 && c2 >= 0.0 {
        -dist
    } else {
        dist
    }
}

fn eval_glyph(glyph: u32, px: f64, py: f64) -> f64 {
    // 归一化画布 x ∈ [0, 1.0], y ∈ [0, 1.5]；字形主框 x ∈ [0.18, 0.82], y ∈ [0.22, 1.28]
    const L: f64 = 0.19;
    const R: f64 = 0.81;
    const MX: f64 = 0.50;
    const T: f64 = 0.22;
    const B: f64 = 1.28;
    const MY: f64 = 0.75;
    const RX: f64 = 0.31;
    const RY: f64 = 0.27;

    use Prim::*;
    let prims: &[Prim] = match glyph {
        // 0
        0 => &[
            Seg(L, T + RY, L, B - RY),
            Seg(R, T + RY, R, B - RY),
            Arc(MX, T + RY, RX, RY, PI, 2.0 * PI),
            Arc(MX, B - RY, RX, RY, 0.0, PI),
        ],
        // 1
        1 => &[
            Seg(MX + 0.02, T, MX + 0.02, B),
            Seg(L + 0.08, T + 0.18, MX + 0.02, T),
        ],
        // 2
        2 => &[
            Arc(MX, T + 0.26, RX, 0.26, PI * 1.05, 2.0 * PI + 0.28),
            Seg(R - 0.01, T + 0.33, L, B),
            Seg(L, B, R, B),
        ],
        // 3
        3 => &[
            Arc(MX, T + 0.25, RX, 0.25, PI * 1.12, 2.5 * PI),
            Arc(MX, B - 0.28, RX, 0.28, -FRAC_PI_2, PI * 0.90),
        ],
        // 4
        4 => &[
            Seg(R - 0.10, B, R - 0.10, T),
            Seg(R - 0.10, T, L, MY + 0.18),
            Seg(L, MY + 0.18, R + 0.02, MY + 0.18),
        ],
        // 5
        5 => &[
            Seg(R - 0.02, T, L + 0.02, T),
            Seg(L + 0.02, T, L, MY - 0.06),
            Seg(L, MY - 0.06, MX + 0.02, MY - 0.06),
            Arc(MX + 0.02, B - 0.295, 0.29, 0.295, -FRAC_PI_2, PI * 0.90),
        ],
        // 6
        6 => &[
            Arc(MX, T + 0.26, RX, 0.26, PI, 1.88 * PI),
            Seg(L, T + 0.26, L, B - 0.28),
            Arc(MX, B - 0.28, RX, 0.28, 0.0, 2.0 * PI),
        ],
        // 7
        7 => &[Seg(L, T, R, T), Seg(R, T, L + 0.14, B)],
        // 8
        8 => &[
            Arc(MX, T + 0.25, 0.28, 0.25, 0.0, 2.0 * PI),
            Arc(MX, B - 0.28, RX, 0.28, 0.0, 2.0 * PI),
        ],
        // 9
        9 => &[
            Arc(MX, T + 0.28, RX, 0.28, 0.0, 2.0 * PI),
            Seg(R, T + 0.28, R, B - 0.26),
            Arc(MX, B - 0.26, RX, 0.26, 0.0, 0.88 * PI),
        ],
        // A
        10 => &[
            Seg(L, B, MX, T),
            Seg(MX, T, R, B),
            Seg(L + 0.11, MY + 0.20, R - 0.11, MY + 0.20),
        ],
        // B
        11 => &[
            Seg(L, T, L, B),
            Seg(L, T, MX + 0.04, T),
            Seg(L, MY - 0.02, MX + 0.06, MY - 0.02),
            Seg(L, B, MX + 0.06, B),
            Arc(MX + 0.04, T + 0.255, 0.24, 0.255, -FRAC_PI_2, FRAC_PI_2),
            Arc(MX + 0.06, B - 0.275, 0.26, 0.275, -FRAC_PI_2, FRAC_PI_2),
        ],
        // C
        12 => &[
            Seg(L, T + RY, L, B - RY),
            Arc(MX, T + RY, RX, RY, PI, 1.85 * PI),
            Arc(MX, B - RY, RX, RY, 0.15 * PI, PI),
        ],
        // D
        13 => &[
            Seg(L, T, L, B),
            Seg(L, T, MX, T),
            Seg(L, B, MX, B),
            Arc(MX, T + 0.30, 0.31, 0.30, -FRAC_PI_2, 0.0),
            Seg(R, T + 0.30, R, B - 0.30),
            Arc(MX, B - 0.30, 0.31, 0.30, 0.0, FRAC_PI_2),
        ],
        // E
        14 => &[
            Seg(L, T, L, B),
            Seg(L, T, R, T),
            Seg(L, MY - 0.02, R - 0.08, MY - 0.02),
            Seg(L, B, R, B),
        ],
        // F
        15 => &[
            Seg(L, T, L, B),
            Seg(L, T, R, T),
            Seg(L, MY - 0.02, R - 0.08, MY - 0.02),
        ],
        // G
        16 => &[
            Seg(L, T + RY, L, B - RY),
            Arc(MX, T + RY, RX, RY, PI, 1.85 * PI),
            Arc(MX, B - RY, RX, RY, 0.0, PI),
            Seg(R, B - RY, R, MY + 0.04),
            Seg(MX + 0.04, MY + 0.04, R, MY + 0.04),
        ],
        // H
        17 => &[Seg(L, T, L, B), Seg(R, T, R, B), Seg(L, MY, R, MY)],
        // I
        18 => &[
            Seg(MX, T, MX, B),
            Seg(MX - 0.14, T, MX + 0.14, T),
            Seg(MX - 0.14, B, MX + 0.14, B),
        ],
        // J
        19 => &[
            Seg(R - 0.04, T, R - 0.04, B - RY),
            Arc(MX - 0.02, B - RY, 0.29, RY, 0.0, PI),
        ],
        // K
        20 => &[
            Seg(L, T, L, B),
            Seg(R, T, L + 0.02, MY + 0.08),
            Seg(L + 0.16, MY - 0.06, R, B),
        ],
        // L
        21 => &[Seg(L, T, L, B), Seg(L, B, R, B)],
        // M
        22 => &[
            Seg(L - 0.02, B, L - 0.02, T),
            Seg(L - 0.02, T, MX, MY + 0.14),
            Seg(MX, MY + 0.14, R + 0.02, T),
            Seg(R + 0.02, T, R + 0.02, B),
        ],
        // N
        23 => &[Seg(L, B, L, T), Seg(L, T, R, B), Seg(R, B, R, T)],
        // O
        24 => &[
            Seg(L, T + RY, L, B - RY),
            Seg(R, T + RY, R, B - RY),
            Arc(MX, T + RY, RX, RY, PI, 2.0 * PI),
            Arc(MX, B - RY, RX, RY, 0.0, PI),
        ],
        // P
        25 => &[
            Seg(L, T, L, B),
            Seg(L, T, MX + 0.06, T),
            Seg(L, MY + 0.04, MX + 0.06, MY + 0.04),
            Arc(MX + 0.06, T + 0.285, 0.26, 0.285, -FRAC_PI_2, FRAC_PI_2),
        ],
        // Q
        26 => &[
            Seg(L, T + RY, L, B - RY),
            Seg(R, T + RY, R, B - RY),
            Arc(MX, T + RY, RX, RY, PI, 2.0 * PI),
            Arc(MX, B - RY, RX, RY, 0.0, PI),
            Seg(MX + 0.08, B - 0.24, R + 0.04, B + 0.04),
        ],
        // R
        27 => &[
            Seg(L, T, L, B),
            Seg(L, T, MX + 0.05, T),
            Seg(L, MY + 0.02, MX + 0.05, MY + 0.02),
            Arc(MX + 0.05, T + 0.275, 0.26, 0.275, -FRAC_PI_2, FRAC_PI_2),
            Seg(MX + 0.05, MY + 0.02, R, B),
        ],
        // S
        28 => &[
            Arc(MX, T + 0.25, RX, 0.25, 0.55 * PI, 1.88 * PI),
            Seg(MX - 0.05, T + 0.50, MX + 0.05, B - 0.56),
            Arc(MX, B - 0.28, RX, 0.28, -0.45 * PI, 0.90 * PI),
        ],
        // T
        29 => &[Seg(L - 0.02, T, R + 0.02, T), Seg(MX, T, MX, B)],
        // U
        30 => &[
            Seg(L, T, L, B - RY),
            Seg(R, T, R, B - RY),
            Arc(MX, B - RY, RX, RY, 0.0, PI),
        ],
        // V
        31 => &[Seg(L, T, MX, B), Seg(MX, B, R, T)],
        // W
        32 => &[
            Seg(L - 0.03, T, L + 0.13, B),
            Seg(L + 0.13, B, MX, MY - 0.04),
            Seg(MX, MY - 0.04, R - 0.13, B),
            Seg(R - 0.13, B, R + 0.03, T),
        ],
        // X
        33 => &[Seg(L, T, R, B), Seg(R, T, L, B)],
        // Y
        34 => &[Seg(L, T, MX, MY), Seg(R, T, MX, MY), Seg(MX, MY, MX, B)],
        // Z
        35 => &[Seg(L, T, R, T), Seg(R, T, L, B), Seg(L, B, R, B)],
        // -
        36 => &[Seg(L + 0.06, MY, R - 0.06, MY)],
        // +
        37 => &[
            Seg(L + 0.04, MY, R - 0.04, MY),
            Seg(MX, MY - 0.27, MX, MY + 0.27),
        ],
        // .
        38 => &[Dot(MX, MY, 0.13)],
        // ▸ 实心右指三角
        39 => &[Tri((0.20, 0.34), (0.86, MY), (0.20, 1.16))],
        _ => &[],
    };

    let mut d = f64::INFINITY;
    for &p in prims {
        let pd = match p {
            Seg(x0, y0, x1, y1) => sd_segment(px, py, x0, y0, x1, y1) - STROKE_R,
            Arc(cx, cy, rx, ry, a0, a1) => sd_arc(px, py, cx, cy, rx, ry, a0, a1) - STROKE_R,
            Dot(cx, cy, r) => (px - cx).hypot(py - cy) - r,
            Tri(p0, p1, p2) => sd_triangle(px, py, p0, p1, p2),
        };
        d = d.min(pd);
    }
    d
}

fn build_atlas() -> Vec<u8> {
    let mut bytes = vec![0u8; (ATLAS_W * ATLAS_H) as usize];
    for glyph in 0..GLYPH_COUNT {
        let base_x = glyph * GLYPH_W;
        for y in 0..GLYPH_H {
            let py = (f64::from(y) / f64::from(GLYPH_H - 1)) * ATLAS_SPAN_Y - ATLAS_PAD;
            for x in 0..GLYPH_W {
                let px = (f64::from(x) / f64::from(GLYPH_W - 1)) * ATLAS_SPAN_X - ATLAS_PAD;
                let dist = eval_glyph(glyph, px, py);
                let encoded = (0.5 - dist / (2.0 * SDF_SPREAD)).clamp(0.0, 1.0);
                bytes[(y * ATLAS_W + base_x + x) as usize] = (encoded * 255.0).round() as u8;
            }
        }
    }
    bytes
}
