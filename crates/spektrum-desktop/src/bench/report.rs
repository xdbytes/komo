//! 统计、判定和输出文件。

use std::fmt::Write as _;
use std::fs;

use anyhow::{Context as _, Result};

use super::memory::MemorySample;
use super::record::{DrawRecord, PaintedRecord, PresentRecord, Recorder};
use super::sysinfo::Machine;
use super::{BenchConfig, Environment};

/// 硬验收线（PERF-01，D-40）：60 Hz 下读回 + 上传 + 显示合计每帧不超过 16 ms。
const BUDGET_MS: f64 = 16.0;
/// 高端高刷机型加分目标（D-40）：120 Hz 下每帧不超过 8 ms（不作为硬门禁）。
const HIGH_REFRESH_TARGET_MS: f64 = 8.0;
/// 内存判定：拖动 1 分钟以后的线性趋势低于这个值（MiB/分钟）算“不涨”。
const MEMORY_SLOPE_LIMIT: f64 = 1.0;

pub struct ReportInput<'a> {
    pub config: &'a BenchConfig,
    pub gpu: &'a str,
    pub machine: Machine,
    pub environment_start: Option<Environment>,
    pub environment_end: Environment,
    pub recorder: &'a Recorder,
    pub memory: &'a [MemorySample],
    pub startup_footprint: Option<u64>,
    pub rendered_frames: u64,
    pub superseded_frames: u64,
    pub discarded_frames: u64,
    pub drag_moves: u64,
    pub drag_restarts: u32,
    pub drag_seconds: f64,
}

/// 一帧新图的分段耗时，单位毫秒。
struct FrameRow {
    seq: u64,
    width: u32,
    height: u32,
    /// 距开始拖动的秒数（按发请求的时刻）。
    since_drag: f64,
    /// GPUI draw 的三个阶段：request_layout、prepaint、paint（paint 含上传和释放）。
    phases: Option<(f64, f64, f64)>,
    /// 引擎替身：提交 → 渲染完成（不计入验收合计）。
    render_gpu: f64,
    /// 渲染完成 → 读回缓冲映射完成（GPU 拷贝 + 映射回调）。
    readback_gpu: f64,
    /// 映射完成 → 像素拷进 RenderImage 自有内存。
    readback_cpu: f64,
    /// `paint_image`：图集分配纹理并上传。
    upload: f64,
    /// `drop_image`：从图集释放上一帧。
    release: f64,
    /// GPUI 这一帧 draw 的其余部分 + present（把帧交给 Metal）。
    display: Option<f64>,
    draw: Option<f64>,
    present: Option<f64>,
    /// 渲染线程拷完 → 界面线程收到。
    handoff: f64,
    /// 界面线程收到 → 这一帧的 draw 开始（等刷新）。
    wait_vsync: Option<f64>,
    /// 滑块值变化（发请求）→ present 完成。
    latency: Option<f64>,
    present_end: Option<u64>,
}

impl FrameRow {
    fn readback(&self) -> f64 {
        self.readback_gpu + self.readback_cpu
    }

    fn total(&self) -> Option<f64> {
        Some(self.readback() + self.upload + self.release + self.display?)
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn span(from: u64, to: u64) -> f64 {
    ms(to.saturating_sub(from))
}

/// 找到包含 `at` 的那次 draw，以及紧跟在它后面的 present。
fn match_frame<'a>(
    draws: &'a [DrawRecord],
    presents: &'a [PresentRecord],
    at: u64,
) -> Option<(&'a DrawRecord, Option<&'a PresentRecord>)> {
    let index = draws.partition_point(|draw| draw.draw_start <= at);
    let draw = draws.get(index.checked_sub(1)?)?;
    if draw.draw_end < at {
        return None;
    }
    let present_index = presents.partition_point(|present| present.start < draw.draw_end);
    let present = presents
        .get(present_index)
        .filter(|present| present.start - draw.draw_end < 50_000_000);
    Some((draw, present))
}

fn rows(recorder: &Recorder) -> (Vec<FrameRow>, usize) {
    let drag_start = recorder.drag_start.unwrap_or(0);
    let mut unmatched = 0;
    let rows = recorder
        .painted
        .iter()
        .filter(|frame: &&PaintedRecord| {
            // 拖动开始后显示的新图全部纳入统计（含 D-35 交互像素预算 1536×960 与松手全视口补全帧）。
            frame.requested >= drag_start && frame.width > 0 && frame.height > 0
        })
        .map(|frame| {
            let upload = ms(frame.upload_ns);
            let release = ms(frame.release_ns);
            let matched = match_frame(&recorder.draws, &recorder.presents, frame.upload_start);
            if matched.is_none_or(|(_, present)| present.is_none()) {
                unmatched += 1;
            }
            let draw = matched.map(|(draw, _)| span(draw.draw_start, draw.draw_end));
            let present = matched
                .and_then(|(_, present)| present)
                .map(|present| span(present.start, present.end));
            let display = match (draw, present) {
                (Some(draw), Some(present)) => Some((draw - upload - release).max(0.0) + present),
                _ => None,
            };
            let present_end = matched.and_then(|(_, present)| present).map(|p| p.end);
            FrameRow {
                seq: frame.seq,
                width: frame.width,
                height: frame.height,
                since_drag: span(drag_start, frame.requested) / 1e3,
                phases: matched.map(|(draw, _)| {
                    (
                        ms(draw.request_layout_ns),
                        ms(draw.prepaint_ns),
                        ms(draw.paint_ns),
                    )
                }),
                render_gpu: span(frame.submitted, frame.render_done),
                readback_gpu: span(frame.render_done, frame.mapped),
                readback_cpu: span(frame.mapped, frame.copied),
                upload,
                release,
                display,
                draw,
                present,
                handoff: span(frame.copied, frame.received),
                wait_vsync: matched.map(|(draw, _)| span(frame.received, draw.draw_start)),
                latency: present_end.map(|end| span(frame.requested, end)),
                present_end,
            }
        })
        .collect();
    (rows, unmatched)
}

#[derive(Clone, Copy, Default)]
struct Stats {
    count: usize,
    mean: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    max: f64,
}

fn stats(values: impl Iterator<Item = f64>) -> Stats {
    let mut values: Vec<f64> = values.filter(|value| value.is_finite()).collect();
    if values.is_empty() {
        return Stats::default();
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    // 最近秩法。
    let percentile = |p: f64| values[((p / 100.0 * n as f64).ceil() as usize).clamp(1, n) - 1];
    Stats {
        count: n,
        mean: values.iter().sum::<f64>() / n as f64,
        p50: percentile(50.0),
        p95: percentile(95.0),
        p99: percentile(99.0),
        max: values[n - 1],
    }
}

struct MemorySummary {
    points: Vec<(f64, f64)>,
    first: f64,
    at_one_minute: f64,
    last: f64,
    min: f64,
    max: f64,
    /// 1 分钟以后的线性趋势，MiB/分钟。
    slope_after_one_minute: f64,
}

fn memory_summary(samples: &[MemorySample]) -> Option<MemorySummary> {
    let points: Vec<(f64, f64)> = samples
        .iter()
        .filter_map(|sample| {
            Some((
                sample.seconds,
                sample.footprint? as f64 / (1u64 << 20) as f64,
            ))
        })
        .collect();
    let first = points.first()?.1;
    let last = points.last()?.1;
    let at_one_minute = points
        .iter()
        .find(|(seconds, _)| *seconds >= 59.0)
        .map_or(first, |point| point.1);
    let tail: Vec<(f64, f64)> = points
        .iter()
        .copied()
        .filter(|(seconds, _)| *seconds >= 59.0)
        .collect();
    let slope = if tail.len() >= 3 {
        let n = tail.len() as f64;
        let mean_x = tail.iter().map(|p| p.0).sum::<f64>() / n;
        let mean_y = tail.iter().map(|p| p.1).sum::<f64>() / n;
        let sxy: f64 = tail.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum();
        let sxx: f64 = tail.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
        if sxx > 0.0 { sxy / sxx * 60.0 } else { 0.0 }
    } else {
        0.0
    };
    Some(MemorySummary {
        first,
        last,
        at_one_minute,
        min: points.iter().map(|p| p.1).fold(f64::INFINITY, f64::min),
        max: points.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max),
        slope_after_one_minute: slope,
        points,
    })
}

fn row_line(out: &mut String, name: &str, stats: Stats, note: &str) {
    let _ = writeln!(
        out,
        "| {name} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {note} |",
        stats.p50, stats.p95, stats.p99, stats.max, stats.mean
    );
}

fn json_stats(stats: Stats) -> String {
    format!(
        "{{\"count\": {}, \"mean\": {:.4}, \"p50\": {:.4}, \"p95\": {:.4}, \"p99\": {:.4}, \"max\": {:.4}}}",
        stats.count, stats.mean, stats.p50, stats.p95, stats.p99, stats.max
    )
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            ch if (ch as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn yes_no(value: bool) -> &'static str {
    if value { "是" } else { "否" }
}

/// 写出全部结果文件，返回 Markdown 汇总。
pub fn write(input: &ReportInput) -> Result<String> {
    let config = input.config;
    let dir = &config.out_dir;
    fs::create_dir_all(dir).with_context(|| format!("创建 {}", dir.display()))?;

    let (rows, unmatched) = rows(input.recorder);
    let pick = |f: &dyn Fn(&FrameRow) -> Option<f64>| stats(rows.iter().filter_map(f));
    let readback = pick(&|r| Some(r.readback()));
    let readback_gpu = pick(&|r| Some(r.readback_gpu));
    let readback_cpu = pick(&|r| Some(r.readback_cpu));
    let upload = pick(&|r| Some(r.upload));
    let release = pick(&|r| Some(r.release));
    let display = pick(&|r| r.display);
    let draw = pick(&|r| r.draw);
    let present = pick(&|r| r.present);
    let total = pick(&|r| r.total());
    let render_gpu = pick(&|r| Some(r.render_gpu));
    let handoff = pick(&|r| Some(r.handoff));
    let wait_vsync = pick(&|r| r.wait_vsync);
    let latency = pick(&|r| r.latency);
    let steady_total = stats(
        rows.iter()
            .filter(|r| r.since_drag >= 1.0)
            .filter_map(FrameRow::total),
    );
    let mut present_ends: Vec<u64> = rows.iter().filter_map(|r| r.present_end).collect();
    present_ends.sort_unstable();
    let intervals: Vec<f64> = present_ends
        .windows(2)
        .map(|pair| span(pair[0], pair[1]))
        .collect();
    let interval = stats(intervals.iter().copied());
    let refresh_ms = input
        .environment_start
        .as_ref()
        .and_then(|env| env.refresh_interval)
        .map(|interval| interval.as_secs_f64() * 1e3);
    // 两帧新图之间隔了超过 1.5 个刷新周期，算一次跳帧。
    let skip_threshold = refresh_ms.unwrap_or(1e3 / 60.0) * 1.5;
    let skipped = intervals
        .iter()
        .filter(|gap| **gap > skip_threshold)
        .count();
    let mut slowest: Vec<&FrameRow> = rows.iter().filter(|r| r.total().is_some()).collect();
    slowest.sort_by(|a, b| f64::total_cmp(&b.total().unwrap_or(0.0), &a.total().unwrap_or(0.0)));
    slowest.truncate(5);

    let over_budget = rows
        .iter()
        .filter_map(FrameRow::total)
        .filter(|total| *total > BUDGET_MS)
        .count();
    let frames_with_total = total.count.max(1);
    let display_rate = if input.drag_seconds > 0.0 {
        rows.len() as f64 / input.drag_seconds
    } else {
        0.0
    };
    let memory = memory_summary(input.memory);
    let pixels = config.viewport.0 as f64 * config.viewport.1 as f64;

    // frames.csv
    let mut csv = String::from(
        "seq,width,height,since_drag_s,render_gpu_ms,readback_gpu_ms,readback_cpu_ms,readback_ms,upload_ms,release_ms,display_ms,total_ms,draw_ms,draw_layout_ms,draw_prepaint_ms,draw_paint_ms,present_ms,handoff_ms,wait_vsync_ms,latency_ms\n",
    );
    let opt = |value: Option<f64>| value.map(|v| format!("{v:.4}")).unwrap_or_default();
    for row in &rows {
        let _ = writeln!(
            csv,
            "{},{},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{},{},{},{},{},{},{},{:.4},{},{}",
            row.seq,
            row.width,
            row.height,
            row.since_drag,
            row.render_gpu,
            row.readback_gpu,
            row.readback_cpu,
            row.readback(),
            row.upload,
            row.release,
            opt(row.display),
            opt(row.total()),
            opt(row.draw),
            opt(row.phases.map(|p| p.0)),
            opt(row.phases.map(|p| p.1)),
            opt(row.phases.map(|p| p.2)),
            opt(row.present),
            row.handoff,
            opt(row.wait_vsync),
            opt(row.latency),
        );
    }
    fs::write(dir.join("frames.csv"), csv)?;

    // memory.csv
    let mut memory_csv = String::from("seconds,phys_footprint_mib\n");
    if let Some(memory) = &memory {
        for (seconds, mib) in &memory.points {
            let _ = writeln!(memory_csv, "{seconds:.1},{mib:.2}");
        }
    }
    fs::write(dir.join("memory.csv"), memory_csv)?;

    let start_env = input.environment_start.as_ref();
    let time_ok = total.count > 0 && total.p95 <= BUDGET_MS;
    let high_refresh_bonus = total.count > 0 && total.p95 <= HIGH_REFRESH_TARGET_MS;
    let memory_ok = memory
        .as_ref()
        .is_some_and(|memory| memory.slope_after_one_minute < MEMORY_SLOPE_LIMIT);

    // summary.md
    let machine = &input.machine;
    let mut md = String::new();
    let _ = writeln!(md, "# 预览链路测量结果\n");
    let _ = writeln!(md, "- 结果目录：`{}`", dir.display());
    let _ = writeln!(
        md,
        "- 机器：{} · {} · {:.0} GB 内存 · {} 个逻辑核",
        machine.model, machine.cpu, machine.memory_gib, machine.logical_cpus
    );
    let _ = writeln!(md, "- 系统：{}", machine.os);
    let _ = writeln!(md, "- GPU：{}", input.gpu);
    let _ = writeln!(md, "- 电源：{}", machine.power_source);
    if let Some(env) = start_env {
        let _ = writeln!(
            md,
            "- 显示：缩放 {:.1}，刷新间隔 {}，窗口处于活跃状态：{}",
            env.scale_factor,
            refresh_ms.map_or("未知".into(), |ms| format!(
                "{ms:.2} ms（{:.0} Hz）",
                1e3 / ms
            )),
            yes_no(env.window_active)
        );
        let _ = writeln!(
            md,
            "- 热状态 / 电源模式：开始 {} / {}，结束 {} / {}",
            env.thermal_state,
            env.power_mode,
            input.environment_end.thermal_state,
            input.environment_end.power_mode
        );
    }
    let _ = writeln!(
        md,
        "- 视口：{}×{} 物理像素（{:.2} MP），每帧 {:.1} MB",
        config.viewport.0,
        config.viewport.1,
        pixels / 1e6,
        pixels * 4.0 / 1e6
    );
    let _ = writeln!(
        md,
        "- 拖动目标：{}（negative 负片曝光、print 印放曝光、pan 100% 视口平移、temperature 色温、halation 光晕、tone 高光），滑块周期 {:.1} s",
        config.target.as_str(),
        config.sweep_period.as_secs_f64()
    );
    let _ = writeln!(
        md,
        "- 连续拖动 {:.1} s：合成鼠标移动 {} 次，拖拽重新按下 {} 次",
        input.drag_seconds, input.drag_moves, input.drag_restarts
    );
    let _ = writeln!(
        md,
        "- 显示了 {} 帧新图（平均 {:.1} 帧/秒）；渲染线程共交出 {} 帧，其中 {} 帧在显示前就被更新的帧替换，另有 {} 帧读回后判定过时没有交出；{} 帧没对上 GPUI 的 draw/present 记录；记录溢出 {} 条\n",
        rows.len(),
        display_rate,
        input.rendered_frames,
        input.superseded_frames,
        input.discarded_frames,
        unmatched,
        input.recorder.overflow
    );

    let _ = writeln!(md, "## 分段耗时（毫秒，每帧新图）\n");
    let _ = writeln!(md, "| 段 | p50 | p95 | p99 | 最大 | 平均 | 含义 |");
    let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|---|");
    row_line(&mut md, "读回", readback, "下面两项之和");
    row_line(
        &mut md,
        "　GPU 拷贝与映射",
        readback_gpu,
        "渲染完成 → copy_texture_to_buffer 执行完、map_async 回调",
    );
    row_line(
        &mut md,
        "　CPU 拷贝",
        readback_cpu,
        "映射内存 → RenderImage 自有内存（整帧 memcpy）",
    );
    row_line(
        &mut md,
        "上传",
        upload,
        "paint_image：图集新建纹理 + replaceRegion",
    );
    row_line(&mut md, "释放", release, "drop_image：上一帧移出图集");
    row_line(
        &mut md,
        "显示",
        display,
        "GPUI 这一帧 draw 的其余部分 + present",
    );
    row_line(
        &mut md,
        "　GPUI draw（含上传、释放）",
        draw,
        "Window::draw 全程",
    );
    row_line(&mut md, "　present", present, "Metal 编码、提交、present");
    row_line(&mut md, "**合计**", total, "读回 + 上传 + 释放 + 显示");
    let _ = writeln!(
        md,
        "\n合计超过 {BUDGET_MS} ms 的帧：{over_budget} / {}（{:.2}%）。去掉开始拖动后第 1 秒的冷启动帧，合计 p95 {:.2} ms、最大 {:.2} ms。",
        total.count,
        over_budget as f64 * 100.0 / frames_with_total as f64,
        steady_total.p95,
        steady_total.max
    );
    let _ = writeln!(
        md,
        "新图跳帧（相邻两帧新图间隔超过 {skip_threshold:.1} ms）：{skipped} 次。\n"
    );
    let _ = writeln!(md, "最慢的 {} 帧（毫秒）：\n", slowest.len());
    let _ = writeln!(
        md,
        "| 序号 | 距开始拖动 | 读回·GPU | 读回·CPU | 上传 | 释放 | 显示 | 合计 |"
    );
    let _ = writeln!(md, "|---:|---:|---:|---:|---:|---:|---:|---:|");
    for row in &slowest {
        let _ = writeln!(
            md,
            "| {} | {:.2} s | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |",
            row.seq,
            row.since_drag,
            row.readback_gpu,
            row.readback_cpu,
            row.upload,
            row.release,
            row.display.unwrap_or(f64::NAN),
            row.total().unwrap_or(f64::NAN)
        );
    }
    let _ = writeln!(md);

    let _ = writeln!(md, "## 其他时间（不计入合计）\n");
    let _ = writeln!(md, "| 项 | p50 | p95 | p99 | 最大 | 平均 | 含义 |");
    let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|---|");
    row_line(
        &mut md,
        "引擎渲染",
        render_gpu,
        "胶片环节 + 显示编码，最后一步提交 → GPU 完成",
    );
    row_line(&mut md, "线程交接", handoff, "渲染线程拷完 → 界面线程收到");
    row_line(
        &mut md,
        "等待刷新",
        wait_vsync,
        "界面线程收到 → 下一次 draw 开始",
    );
    row_line(
        &mut md,
        "端到端延迟",
        latency,
        "滑块值变化 → 这一帧 present 完成",
    );
    row_line(
        &mut md,
        "新图显示间隔",
        interval,
        "相邻两帧新图 present 完成的间隔",
    );

    let _ = writeln!(md, "\n## 内存（phys_footprint，MiB）\n");
    if let Some(footprint) = input.startup_footprint {
        let _ = writeln!(
            md,
            "- 启动后（预热前）：{:.1}",
            footprint as f64 / (1u64 << 20) as f64
        );
    }
    match &memory {
        Some(memory) => {
            let _ = writeln!(
                md,
                "- 开始拖动：{:.1}；1 分钟：{:.1}；结束：{:.1}；最低 {:.1}，最高 {:.1}（{} 个采样点，间隔 {:.0} s）",
                memory.first,
                memory.at_one_minute,
                memory.last,
                memory.min,
                memory.max,
                memory.points.len(),
                config.memory_interval.as_secs_f64()
            );
            let _ = writeln!(
                md,
                "- 1 分钟以后的线性趋势：{:+.3} MiB/分钟；结束比 1 分钟时 {:+.1} MiB",
                memory.slope_after_one_minute,
                memory.last - memory.at_one_minute
            );
        }
        None => {
            let _ = writeln!(md, "- 这个平台还没实现内存采样");
        }
    }

    let _ = writeln!(md, "\n## 自动判定（仅供参考，结论以人工分析为准）\n");
    let _ = writeln!(
        md,
        "- 硬底线 60 Hz（合计 p95 ≤ {BUDGET_MS} ms，PERF-01 / D-40）：{}",
        yes_no(time_ok)
    );
    let _ = writeln!(
        md,
        "- 高端高刷加分项 120 Hz（合计 p95 ≤ {HIGH_REFRESH_TARGET_MS} ms，非硬门禁）：{}",
        yes_no(high_refresh_bonus)
    );
    let _ = writeln!(
        md,
        "- 内存不涨（1 分钟以后趋势 < {MEMORY_SLOPE_LIMIT} MiB/分钟）：{}",
        yes_no(memory_ok)
    );
    fs::write(dir.join("summary.md"), &md)?;

    // summary.json
    let env_json = |env: Option<&Environment>| {
        env.map_or("null".to_string(), |env| {
            format!(
                "{{\"scale_factor\": {}, \"refresh_interval_ms\": {}, \"thermal_state\": {}, \"power_mode\": {}, \"window_active\": {}}}",
                env.scale_factor,
                env.refresh_interval
                    .map_or("null".into(), |i| format!("{:.4}", i.as_secs_f64() * 1e3)),
                json_string(&env.thermal_state),
                json_string(&env.power_mode),
                env.window_active
            )
        })
    };
    let mut json = String::from("{\n");
    let _ = writeln!(
        json,
        "  \"machine\": {{\"model\": {}, \"cpu\": {}, \"os\": {}, \"memory_gib\": {:.1}, \"logical_cpus\": {}, \"power_source\": {}}},",
        json_string(&machine.model),
        json_string(&machine.cpu),
        json_string(&machine.os),
        machine.memory_gib,
        machine.logical_cpus,
        json_string(&machine.power_source)
    );
    let _ = writeln!(json, "  \"gpu\": {},", json_string(input.gpu));
    let _ = writeln!(json, "  \"environment_start\": {},", env_json(start_env));
    let _ = writeln!(
        json,
        "  \"environment_end\": {},",
        env_json(Some(&input.environment_end))
    );
    let _ = writeln!(
        json,
        "  \"viewport\": [{}, {}],",
        config.viewport.0, config.viewport.1
    );
    let _ = writeln!(
        json,
        "  \"target\": {},",
        json_string(config.target.as_str())
    );
    let _ = writeln!(json, "  \"drag_seconds\": {:.2},", input.drag_seconds);
    let _ = writeln!(json, "  \"drag_moves\": {},", input.drag_moves);
    let _ = writeln!(json, "  \"drag_restarts\": {},", input.drag_restarts);
    let _ = writeln!(json, "  \"frames_displayed\": {},", rows.len());
    let _ = writeln!(json, "  \"frames_rendered\": {},", input.rendered_frames);
    let _ = writeln!(
        json,
        "  \"frames_superseded\": {},",
        input.superseded_frames
    );
    let _ = writeln!(json, "  \"frames_discarded\": {},", input.discarded_frames);
    let _ = writeln!(json, "  \"frames_unmatched\": {unmatched},");
    let _ = writeln!(json, "  \"record_overflow\": {},", input.recorder.overflow);
    let _ = writeln!(json, "  \"ms\": {{");
    let entries = [
        ("readback", readback),
        ("readback_gpu", readback_gpu),
        ("readback_cpu", readback_cpu),
        ("upload", upload),
        ("release", release),
        ("display", display),
        ("draw", draw),
        ("present", present),
        ("total", total),
        ("render_gpu", render_gpu),
        ("handoff", handoff),
        ("wait_vsync", wait_vsync),
        ("latency", latency),
        ("display_interval", interval),
    ];
    for (index, (name, value)) in entries.iter().enumerate() {
        let comma = if index + 1 < entries.len() { "," } else { "" };
        let _ = writeln!(json, "    \"{name}\": {}{comma}", json_stats(*value));
    }
    let _ = writeln!(json, "  }},");
    let _ = writeln!(json, "  \"over_budget_frames\": {over_budget},");
    let _ = writeln!(json, "  \"steady_total_ms\": {},", json_stats(steady_total));
    let _ = writeln!(json, "  \"skipped_display_frames\": {skipped},");
    match &memory {
        Some(memory) => {
            let _ = writeln!(
                json,
                "  \"memory_mib\": {{\"startup\": {}, \"first\": {:.2}, \"at_one_minute\": {:.2}, \"last\": {:.2}, \"min\": {:.2}, \"max\": {:.2}, \"slope_after_one_minute_per_min\": {:.4}, \"samples\": {}}},",
                input.startup_footprint.map_or("null".into(), |f| format!(
                    "{:.2}",
                    f as f64 / (1u64 << 20) as f64
                )),
                memory.first,
                memory.at_one_minute,
                memory.last,
                memory.min,
                memory.max,
                memory.slope_after_one_minute,
                memory.points.len()
            );
        }
        None => {
            let _ = writeln!(json, "  \"memory_mib\": null,");
        }
    }
    let _ = writeln!(
        json,
        "  \"verdict\": {{\"time_p95_within_budget\": {time_ok}, \"high_refresh_120hz_bonus\": {high_refresh_bonus}, \"memory_flat\": {memory_ok}}}"
    );
    json.push_str("}\n");
    fs::write(dir.join("summary.json"), json)?;

    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_nearest_rank() {
        let s = stats((1..=100).map(f64::from));
        assert_eq!(s.count, 100);
        assert_eq!(s.p50, 50.0);
        assert_eq!(s.p95, 95.0);
        assert_eq!(s.p99, 99.0);
        assert_eq!(s.max, 100.0);
    }

    #[test]
    fn frames_match_their_draw_and_present() {
        let draws = [
            DrawRecord {
                draw_start: 0,
                draw_end: 10,
                request_layout_ns: 0,
                prepaint_ns: 0,
                paint_ns: 0,
            },
            DrawRecord {
                draw_start: 100,
                draw_end: 120,
                request_layout_ns: 0,
                prepaint_ns: 0,
                paint_ns: 0,
            },
        ];
        let presents = [
            PresentRecord { start: 11, end: 15 },
            PresentRecord {
                start: 121,
                end: 130,
            },
        ];
        let (draw, present) = match_frame(&draws, &presents, 105).unwrap();
        assert_eq!(draw.draw_start, 100);
        assert_eq!(present.unwrap().start, 121);
        assert!(match_frame(&draws, &presents, 50).is_none());
    }

    #[test]
    fn memory_trend_is_per_minute() {
        let samples: Vec<MemorySample> = (0..=60)
            .map(|i| MemorySample {
                seconds: i as f64 * 10.0,
                footprint: Some((100 + i as u64) << 20),
            })
            .collect();
        let summary = memory_summary(&samples).unwrap();
        // 每 10 秒涨 1 MiB = 每分钟 6 MiB。
        assert!((summary.slope_after_one_minute - 6.0).abs() < 1e-9);
    }
}
