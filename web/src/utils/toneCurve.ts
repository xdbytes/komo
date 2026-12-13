/**
 * 四通道色调曲线 UI 辅助数学与状态工具（1:1 对齐 `komo_core::film::curve::MonotoneSpline`）。
 *
 * 注意：像素渲染始终 100% 由 `komo-core`（WASM WebGPU 引擎）执行；
 * 本模块仅用于参数栏曲线示波窗的实时绘线与交互校验，确保拖点 120 Hz 零等待响应且曲线形状与引擎完全一致。
 */

import type { CurveChannel, CurvePoint, ToneCurve } from '../engine/types';

export const CURVE_CHANNELS: readonly CurveChannel[] = ['rgb', 'r', 'g', 'b'];

/** 单通道曲线控制点数上限（与 `komo_core::edit::CURVE_MAX_POINTS` 一致）。 */
export const CURVE_MAX_POINTS = 16;

/** 相邻控制点在 UI 交互中的最小横向间距（与桌面 `crates/komo-desktop/src/ui/curve.rs` 一致）。 */
export const UI_MIN_X_GAP = 0.012;

export function createDefaultChannelPoints(): CurvePoint[] {
  return [
    [0, 0],
    [1, 1],
  ];
}

export function createDefaultToneCurve(): ToneCurve {
  return {
    rgb: createDefaultChannelPoints(),
    r: createDefaultChannelPoints(),
    g: createDefaultChannelPoints(),
    b: createDefaultChannelPoints(),
  };
}

export function cloneToneCurve(curve: ToneCurve): ToneCurve {
  return {
    rgb: curve.rgb.map(([x, y]) => [x, y]),
    r: curve.r.map(([x, y]) => [x, y]),
    g: curve.g.map(([x, y]) => [x, y]),
    b: curve.b.map(([x, y]) => [x, y]),
  };
}

export function isChannelIdentity(points: readonly CurvePoint[]): boolean {
  return (
    points.length === 2 &&
    points[0][0] === 0 &&
    points[0][1] === 0 &&
    points[1][0] === 1 &&
    points[1][1] === 1
  );
}

export function isCurveChannelIdentity(curve: ToneCurve, ch: CurveChannel): boolean {
  return isChannelIdentity(curve[ch]);
}

export function isCurveIdentity(curve: ToneCurve): boolean {
  return (
    isChannelIdentity(curve.rgb) &&
    isChannelIdentity(curve.r) &&
    isChannelIdentity(curve.g) &&
    isChannelIdentity(curve.b)
  );
}

export function isCurveActiveFor(curve: ToneCurve, isBw: boolean): boolean {
  return isBw ? !isChannelIdentity(curve.rgb) : !isCurveIdentity(curve);
}

export function resetCurveChannel(curve: ToneCurve, ch: CurveChannel): ToneCurve {
  const next = cloneToneCurve(curve);
  next[ch] = createDefaultChannelPoints();
  return next;
}

export function toneCurvesEqual(a: ToneCurve, b: ToneCurve): boolean {
  for (const ch of CURVE_CHANNELS) {
    const pa = a[ch];
    const pb = b[ch];
    if (pa.length !== pb.length) return false;
    for (let i = 0; i < pa.length; i++) {
      if (pa[i][0] !== pb[i][0] || pa[i][1] !== pb[i][1]) return false;
    }
  }
  return true;
}

export function round4(v: number): number {
  const r = Math.round(v * 10000) / 10000;
  return r === 0 ? 0 : r;
}

/**
 * Fritsch–Carlson (1980) 单调分段三次埃尔米特样条采样。
 * 与 `komo_core::film::curve::sample_channel` 逐公式一致：
 * - 严格穿过控制点、无过冲振铃；
 * - 首点左侧水平延拓 `y_0`，末点右侧水平延拓 `y_{n-1}`；
 * - 输出钳位在 `[0, 1]`。
 */
export function sampleCurveChannel(points: readonly CurvePoint[], samples: number): number[] {
  if (samples <= 0) return [];

  const clean: CurvePoint[] = [];
  for (const [rx, ry] of points) {
    if (!Number.isFinite(rx) || !Number.isFinite(ry)) continue;
    const x = Math.max(0, Math.min(1, rx));
    const y = Math.max(0, Math.min(1, ry));
    if (clean.length > 0 && x <= clean[clean.length - 1][0]) continue;
    clean.push([x, y]);
  }
  if (clean.length < 2) {
    clean.length = 0;
    clean.push([0, 0], [1, 1]);
  }

  const n = clean.length;
  const tangents = new Array<number>(n).fill(0);
  if (n === 2) {
    const slope = (clean[1][1] - clean[0][1]) / (clean[1][0] - clean[0][0]);
    tangents[0] = slope;
    tangents[1] = slope;
  } else {
    const mCount = n - 1;
    const h = new Array<number>(mCount);
    const delta = new Array<number>(mCount);
    for (let i = 0; i < mCount; i++) {
      const hi = clean[i + 1][0] - clean[i][0];
      h[i] = hi;
      delta[i] = (clean[i + 1][1] - clean[i][1]) / hi;
    }

    tangents[0] = delta[0];
    tangents[n - 1] = delta[mCount - 1];
    for (let i = 1; i < n - 1; i++) {
      if (delta[i - 1] * delta[i] > 0) {
        const w1 = 2 * h[i] + h[i - 1];
        const w2 = h[i] + 2 * h[i - 1];
        tangents[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
      } else {
        tangents[i] = 0;
      }
    }

    for (let i = 0; i < mCount; i++) {
      const d = delta[i];
      if (Math.abs(d) < 1e-12) {
        tangents[i] = 0;
        tangents[i + 1] = 0;
        continue;
      }
      let alpha = tangents[i] / d;
      let beta = tangents[i + 1] / d;
      if (alpha < 0) {
        alpha = 0;
        tangents[i] = 0;
      }
      if (beta < 0) {
        beta = 0;
        tangents[i + 1] = 0;
      }
      const r2 = alpha * alpha + beta * beta;
      if (r2 > 9) {
        const tau = 3 / Math.sqrt(r2);
        tangents[i] = tau * alpha * d;
        tangents[i + 1] = tau * beta * d;
      }
    }
  }

  const evalAt = (x: number): number => {
    const first = clean[0];
    if (x <= first[0]) return first[1];
    const lastIdx = clean.length - 1;
    const last = clean[lastIdx];
    if (x >= last[0]) return last[1];
    let seg = 0;
    while (seg + 1 < lastIdx && x > clean[seg + 1][0]) {
      seg++;
    }
    const [x0, y0] = clean[seg];
    const [x1, y1] = clean[seg + 1];
    const hi = x1 - x0;
    const t = (x - x0) / hi;
    const t2 = t * t;
    const t3 = t2 * t;
    const h00 = 2 * t3 - 3 * t2 + 1;
    const h10 = t3 - 2 * t2 + t;
    const h01 = -2 * t3 + 3 * t2;
    const h11 = t3 - t2;
    const y = h00 * y0 + h10 * hi * tangents[seg] + h01 * y1 + h11 * hi * tangents[seg + 1];
    return Math.max(0, Math.min(1, y));
  };

  if (samples === 1) return [evalAt(0)];
  const denom = samples - 1;
  const out = new Array<number>(samples);
  for (let i = 0; i < samples; i++) {
    out[i] = evalAt(i / denom);
  }
  return out;
}
