//! 数值参数元规格（SIM-03，D-29、D-35、D-42、D-43）。
//!
//! 桌面、Web 与移动端共用同一份参数范围、步长、显示精度、取整与黑白反差号数规则，
//! 确保各端滑块行为与 `.komo` 参数文件的数值完全一致。

use serde::{Deserialize, Serialize};

use super::{BORDER_WIDTH_MAX, BORDER_WIDTH_MIN, DEFAULT_BORDER_WIDTH};
use crate::composition::STRAIGHTEN_LIMIT;
use crate::film::{
    BW_GRADE_MAX, BW_GRADE_MIN, COLOR_DEPTH_LIMIT, DEFAULT_HALATION, EFFECT_LIMIT, EXPOSURE_LIMIT,
    FILTER_LIMIT, HALATION_LIMIT, TONE_LIMIT, WB_LIMIT,
};

/// 数值框里的数怎么写、怎么取整。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueStyle {
    Number,
    /// 反差号数（胶片模型规格第 22.7 节）：00、0、½、1 … 5 共 12 档（Ilford MULTIGRADE 的 12 片滤镜），
    /// −1 写作 `00`，00 和 0 之间没有半号。
    Grade,
}

/// 一个数值参数在界面上怎么调。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSpec {
    /// 滑块和数值框的下限和上限。
    pub min: f64,
    pub max: f64,
    /// 没有照片时控件显示的默认值，也是双击标签复位到的值。
    pub default: f64,
    /// 是否带正负号显示（曝光/滤色带 `+`/`-`，强度倍率不带）。
    pub signed: bool,
    /// 最小单位：滑块按这个步长走，参数也按它取整再记下来，免得附属文件里出现
    /// 0.4999999701976776 这样的数（滑块内部是 f32）。1 / step 必须是整数。
    pub step: f64,
    /// 数值框上下键一次改多少。
    pub input_step: f64,
    /// 数值框里显示几位小数。
    pub decimals: usize,
    /// 数值的写法：普通的数，或黑白相纸的反差号数（−1 写作 `00`，只取 Ilford 的 12 片滤镜）。
    pub style: ValueStyle,
}

/// 负片曝光：±5 档，0.01 档（2026-11-22 项目所有者定），步进 0.1 档。
pub const NEGATIVE_EXPOSURE: ParamSpec = ParamSpec {
    min: -5.0,
    max: 5.0,
    default: 0.0,
    signed: true,
    step: 0.01,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 色温、色调：±100，1 一档，步进 5（胶片模型规格第 27.1 节，D-43）。引擎范围 ±[`WB_LIMIT`] 更宽，
/// 只能经参数文件或预设设到界面范围以外。
pub const WB: ParamSpec = ParamSpec {
    min: -100.0,
    max: 100.0,
    default: 0.0,
    signed: true,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 片基反射光晕：0–100，默认 25，1 一档，步进 5（胶片模型规格第 19.2 节，D-43）。
pub const HALATION: ParamSpec = ParamSpec {
    min: 0.0,
    max: 100.0,
    default: DEFAULT_HALATION,
    signed: false,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 物理颗粒强度倍率：0.00–2.00，默认 1.00，步长 0.05，步进 0.10（D-35；D-43 前叫 `EFFECT`，光晕、DIR 也用它）。
pub const GRAIN: ParamSpec = ParamSpec {
    min: 0.0,
    max: 2.0,
    default: 1.0,
    signed: false,
    step: 0.05,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 反差、高光、阴影、色彩：±100，1 一档，步进 5（胶片模型规格第 27.2、27.3 节，D-43）。
pub const TONE: ParamSpec = ParamSpec {
    min: -100.0,
    max: 100.0,
    default: 0.0,
    signed: true,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 色彩深度：0–100，1 一档，步进 5（胶片模型规格第 27.3 节，D-43）。
pub const COLOR_DEPTH: ParamSpec = ParamSpec {
    min: 0.0,
    max: 100.0,
    default: 0.0,
    signed: false,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 印放曝光：±3 档，0.01 档，步进 0.1 档。负片曝光 ±5 档时，把中灰印回 18% 灰要的印放曝光
/// 在这个范围以内（胶片模型规格第 13.2 节）。
pub const PRINT_EXPOSURE: ParamSpec = ParamSpec {
    min: -3.0,
    max: 3.0,
    default: 0.0,
    signed: true,
    step: 0.01,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 印放滤色：±50 CC，1 CC，步进 5 CC（暗房的滤色片按 5 CC 一档）。
pub const FILTER: ParamSpec = ParamSpec {
    min: -50.0,
    max: 50.0,
    default: 0.0,
    signed: true,
    step: 1.0,
    input_step: 5.0,
    decimals: 0,
    style: ValueStyle::Number,
};

/// 黑白相纸的反差号数：00（−1）到 5，半号一档，默认 2（胶片模型规格第 22.7 节）。
pub const GRADE: ParamSpec = ParamSpec {
    min: -1.0,
    max: 5.0,
    default: 2.0,
    signed: false,
    step: 0.5,
    input_step: 0.5,
    decimals: 1,
    style: ValueStyle::Grade,
};

/// 边框宽度倍率：0.50–2.00，默认 1.00，步长 0.05，步进 0.10（`docs/specs/border.md` 第 2 节）。
pub const BORDER_WIDTH: ParamSpec = ParamSpec {
    min: BORDER_WIDTH_MIN,
    max: BORDER_WIDTH_MAX,
    default: DEFAULT_BORDER_WIDTH,
    signed: false,
    step: 0.05,
    input_step: 0.1,
    decimals: 2,
    style: ValueStyle::Number,
};

/// 水平校正角度：±45.0°，默认 0.0°，步长 0.1°，步进 1.0°（`docs/specs/composition.md`，EDIT-01）。
pub const STRAIGHTEN: ParamSpec = ParamSpec {
    min: -STRAIGHTEN_LIMIT,
    max: STRAIGHTEN_LIMIT,
    default: 0.0,
    signed: true,
    step: 0.1,
    input_step: 1.0,
    decimals: 1,
    style: ValueStyle::Number,
};

const _: () = assert!(NEGATIVE_EXPOSURE.max <= EXPOSURE_LIMIT);
const _: () = assert!(PRINT_EXPOSURE.max <= EXPOSURE_LIMIT);
const _: () = assert!(FILTER.max <= FILTER_LIMIT);
const _: () = assert!(GRAIN.min >= 0.0 && GRAIN.max <= EFFECT_LIMIT);
const _: () = assert!(HALATION.min >= 0.0 && HALATION.max <= HALATION_LIMIT);
const _: () = assert!(WB.max <= WB_LIMIT && TONE.max <= TONE_LIMIT);
const _: () = assert!(COLOR_DEPTH.min >= 0.0 && COLOR_DEPTH.max <= COLOR_DEPTH_LIMIT);
const _: () = assert!(GRADE.min >= BW_GRADE_MIN && GRADE.max <= BW_GRADE_MAX);
const _: () = assert!(BORDER_WIDTH.min >= BORDER_WIDTH_MIN && BORDER_WIDTH.max <= BORDER_WIDTH_MAX);
const _: () = assert!(STRAIGHTEN.min >= -STRAIGHTEN_LIMIT && STRAIGHTEN.max <= STRAIGHTEN_LIMIT);

impl ParamSpec {
    /// 限在 `[min, max]` 内，按 step 取整。
    pub fn snap(&self, value: f64) -> f64 {
        if self.style == ValueStyle::Grade {
            // 00 和 0 之间没有半号：(−1, 0) 里的值归到近的一头。
            let v = value.clamp(self.min, self.max);
            if v < 0.0 {
                return if v < -0.5 { -1.0 } else { 0.0 };
            }
        }
        let steps = (value.clamp(self.min, self.max) / self.step).round();
        // 除以 1 / step，得到离 n × step 最近的 f64（乘 step 会多一次舍入，例如 29 × 0.01 = 0.29000000000000004）。
        let snapped = steps / (1.0 / self.step).round();
        if snapped == 0.0 { 0.0 } else { snapped }
    }

    /// 数值框里的字：带符号（例如 `+0.50`、`-1.25`、`0.00`）或不带符号（例如 `1.00`、`0.00`）。
    pub fn format(&self, value: f64) -> String {
        if self.style == ValueStyle::Grade {
            return if value <= -1.0 {
                "00".to_string()
            } else if value.fract() == 0.0 {
                format!("{value:.0}")
            } else {
                format!("{value:.1}")
            };
        }
        let decimals = self.decimals;
        if !self.signed || value == 0.0 {
            format!("{:.decimals$}", if value == 0.0 { 0.0 } else { value })
        } else {
            format!("{value:+.decimals$}")
        }
    }

    /// 读数值框里的字，限在范围内、取整；不是数时返回 `None`。也认全角减号 `−`。
    pub fn parse(&self, text: &str) -> Option<f64> {
        if self.style == ValueStyle::Grade && text.trim() == "00" {
            return Some(-1.0);
        }
        let value: f64 = text.trim().replace('−', "-").parse().ok()?;
        value.is_finite().then(|| self.snap(value))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BORDER_WIDTH, COLOR_DEPTH, FILTER, GRADE, GRAIN, HALATION, NEGATIVE_EXPOSURE,
        PRINT_EXPOSURE, ParamSpec, STRAIGHTEN, TONE, WB,
    };

    /// 反差号数：Ilford 的 12 档（00、0、½ … 5），00 和 0 之间没有半号；−1 写作 00（第 22.7 节）。
    #[test]
    fn grade_snaps_to_ilford_filters() {
        assert_eq!(GRADE.snap(-0.8), -1.0);
        assert_eq!(GRADE.snap(-0.3), 0.0);
        assert_eq!(GRADE.snap(2.3), 2.5);
        assert_eq!(GRADE.snap(9.0), 5.0);
        assert_eq!(GRADE.format(-1.0), "00");
        assert_eq!(GRADE.format(0.0), "0");
        assert_eq!(GRADE.format(3.5), "3.5");
        assert_eq!(GRADE.parse("00"), Some(-1.0));
        assert_eq!(GRADE.parse("4.4"), Some(4.5));
        let mut positions: Vec<f64> = (0..=12)
            .map(|i| GRADE.snap(-1.0 + 0.5 * f64::from(i)))
            .collect();
        positions.dedup();
        assert_eq!(positions.len(), 12);
    }

    #[test]
    fn steps_divide_one() {
        for spec in [
            NEGATIVE_EXPOSURE,
            WB,
            HALATION,
            GRAIN,
            TONE,
            COLOR_DEPTH,
            PRINT_EXPOSURE,
            FILTER,
            GRADE,
            BORDER_WIDTH,
            STRAIGHTEN,
        ] {
            let per_unit = 1.0 / spec.step;
            assert!((per_unit - per_unit.round()).abs() < 1e-9, "{spec:?}");
            assert!(spec.input_step >= spec.step, "{spec:?}");
        }
    }

    #[test]
    fn snaps_to_steps_within_range() {
        let ev = NEGATIVE_EXPOSURE;
        assert_eq!(ev.snap(0.499_999_970_197_677_6), 0.5);
        assert_eq!(ev.snap(0.29), 0.29);
        assert_eq!(ev.snap(f64::from(0.29f32)), 0.29);
        assert_eq!(ev.snap(-7.0), -5.0);
        assert_eq!(ev.snap(12.0), 5.0);
        assert_eq!(ev.snap(-0.001), 0.0);
        assert!(ev.snap(-0.001).is_sign_positive());
        assert_eq!(PRINT_EXPOSURE.snap(-4.0), -3.0);
        assert_eq!(FILTER.snap(12.4), 12.0);
        assert_eq!(FILTER.snap(f64::from(-7.000_000_5f32)), -7.0);
        assert_eq!(FILTER.snap(90.0), 50.0);
        assert_eq!(GRAIN.snap(-0.5), 0.0);
        assert_eq!(GRAIN.snap(1.03), 1.05);
        assert_eq!(GRAIN.snap(3.0), 2.0);
        assert_eq!(GRAIN.format(1.0), "1.00");
        assert_eq!(GRAIN.format(0.0), "0.00");
        assert_eq!(GRAIN.parse("1.25"), Some(1.25));
        // 第 9 版的整数刻度（D-43）。
        assert_eq!(HALATION.default, 25.0);
        assert_eq!(HALATION.snap(31.25), 31.0);
        assert_eq!(HALATION.snap(140.0), 100.0);
        assert_eq!(HALATION.format(25.0), "25");
        assert_eq!(WB.snap(-130.0), -100.0);
        assert_eq!(WB.format(12.0), "+12");
        assert_eq!(WB.format(-5.0), "-5");
        assert_eq!(TONE.parse("−37.4"), Some(-37.0));
        assert_eq!(COLOR_DEPTH.snap(-3.0), 0.0);
        assert_eq!(COLOR_DEPTH.format(40.0), "40");
        // 每个格点都是 n × step 最近的 f64，写进 TOML 是短的十进制数。
        let on_grid = |spec: ParamSpec, per_unit: i32, steps: i32| {
            for n in -steps..=steps {
                let value = f64::from(n) / f64::from(per_unit);
                assert_eq!(spec.snap(value), value, "{spec:?} {n}");
            }
        };
        on_grid(NEGATIVE_EXPOSURE, 100, 500);
        on_grid(PRINT_EXPOSURE, 100, 300);
        on_grid(FILTER, 1, 50);
    }

    #[test]
    fn formats_and_parses() {
        let ev = NEGATIVE_EXPOSURE;
        assert_eq!(ev.format(0.5), "+0.50");
        assert_eq!(ev.format(-1.25), "-1.25");
        assert_eq!(ev.format(0.0), "0.00");
        assert_eq!(ev.parse(" +0.5 "), Some(0.5));
        assert_eq!(ev.parse("−1.234"), Some(-1.23));
        assert_eq!(ev.parse("9"), Some(5.0));
        assert_eq!(ev.parse("abc"), None);
        assert_eq!(ev.parse(""), None);
        assert_eq!(FILTER.format(10.0), "+10");
        assert_eq!(FILTER.format(-5.0), "-5");
        assert_eq!(FILTER.format(0.0), "0");
        assert_eq!(FILTER.parse("7.6"), Some(8.0));
        assert_eq!(FILTER.parse("-80"), Some(-50.0));
    }
}
