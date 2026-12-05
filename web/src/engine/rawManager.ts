/**
 * RAW 解码调度（D-42，D-42 补充三“多 Worker 分带”，设计稿 docs/web-plans/raw-band-parallel.md）：
 * - 严格懒加载：未打开 RAW 前绝不创建 Worker，浏览器零下载 spektrum-web-raw.wasm；
 * - 模块只编译一次：主线程 `WebAssembly.compileStreaming` 后把 `WebAssembly.Module` 发给各 Worker 实例化；
 * - 协调 Worker 解包、线性化后按行带切开，交给 K 个带 Worker 各跑同一份去马赛克 → 裁切量化 → 两道汇合
 *   （直方图、二阶矩，主线程只当不透明字节转发）→ 高光恢复 → 转向，各块零拷贝交给 Render Worker；
 *   结果与单 Worker 整图解码逐位相同（spektrum-raw 的测试守着）；
 * - 不能分带（LinearRaw、OpcodeList3 里有几何校正等非逐点操作的 DNG）或像素太少时，协调 Worker 自己整图解完（单 Worker 路径）；
 * - 任一带 Worker 出错、崩溃或 OOM：全部终止，自动用单 Worker 重解一次；
 * - 切图立即 terminate() 全部 Worker 并 100% 回收线性内存；每次解完也全部 terminate()。
 */

import type { RawWorkerStatus } from './types';
import { rawWasmUrls } from './wasmUrls';

/** 带 Worker 最多几个（D-42 补充三第 3 条：6→8 只多约 11% 吞吐，内存却多三分之一）。 */
const MAX_BANDS = 6;
/**
 * 裁切后总像素少于这个走单 Worker（并行开销不划算）。带 Worker 认出 RAW 时就已预热，分带不多花启动时间；
 * 2026-12-02 实测 6 MP 的 Nikon D70s 单 Worker 约 660 ms、分带 325–365 ms，原先的 800 万门槛偏高。
 */
const MIN_BANDED_PIXELS = 2_000_000;
/** `navigator.deviceMemory` ≤ 8 GB 的机器，这么多像素以上最多 4 带。 */
const LOW_MEMORY_GB = 8;
const LOW_MEMORY_PIXELS = 40_000_000;
const LOW_MEMORY_MAX_BANDS = 4;

/** 开发用：`localStorage['spektrum.rawBands'] = '1'` 强制单 Worker，`'6'` 等强制带数（对比逐位与耗时）。 */
function forcedBands(): number | null {
  try {
    const v = globalThis.localStorage?.getItem('spektrum.rawBands');
    if (!v) return null;
    const n = Number(v);
    return Number.isInteger(n) && n >= 1 ? Math.min(n, 16) : null;
  } catch {
    return null;
  }
}

function deviceMemoryGb(): number | null {
  const mem = (navigator as Navigator & { deviceMemory?: number }).deviceMemory;
  return typeof mem === 'number' && mem > 0 ? mem : null;
}

/** 带数 K（设计稿第 5.2 节）：`pixels` 未知时按最保守的内存规则估，用于预热。 */
export function rawBandCount(pixels: number | null): number {
  const forced = forcedBands();
  if (forced !== null) return forced;
  const cores = navigator.hardwareConcurrency || 4;
  let k = Math.min(MAX_BANDS, Math.max(2, cores - 2));
  const mem = deviceMemoryGb();
  if (mem !== null && mem <= LOW_MEMORY_GB && (pixels === null || pixels >= LOW_MEMORY_PIXELS)) {
    k = Math.min(k, LOW_MEMORY_MAX_BANDS);
  }
  if (pixels !== null && pixels < MIN_BANDED_PIXELS) return 1;
  return k;
}

export class RawCancelledError extends Error {
  constructor() {
    super('RAW 解码已取消');
    this.name = 'RawCancelledError';
  }
}

/** 单 Worker 路径的结果：整张像素，由调用方交给 Render Worker（`openRawDecoded`）。 */
export interface RawWholeOutput {
  kind: 'whole';
  width: number;
  height: number;
  metaJson: string;
  wasmLoadMs: number;
  decodeMs: number;
  pixelsBuffer: ArrayBuffer;
  bands: 1;
  /** 为什么没分带（日志用）。 */
  reason: string;
}

/** 分带路径的结果：各块已经写进 Render Worker 的待提交纹理，调用方只需 `commit`。 */
export interface RawBandedOutput {
  kind: 'banded';
  width: number;
  height: number;
  metaJson: string;
  wasmLoadMs: number;
  decodeMs: number;
  bands: number;
  recoveredPixels: number;
  /** 各阶段耗时（ms，从 decode 开始算），日志与测量用。 */
  phases: { prepare: number; split: number; histograms: number; moments: number; blocks: number };
}

export type RawDecodeOutput = RawWholeOutput | RawBandedOutput;

/** 分带路径把各块交给 Render Worker 的出口。 */
export interface RawBlockSink {
  begin(metaJson: string): Promise<void>;
  block(x: number, y: number, width: number, height: number, buffer: ArrayBuffer): Promise<void>;
  abort(): void;
}

interface Pending {
  resolve: (v: Record<string, unknown>) => void;
  reject: (e: Error) => void;
}

/** 一个 RAW Worker（协调或带）：按 id 收发消息，崩溃时让所有在等的调用失败。 */
class RawWorker {
  readonly worker: Worker;
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private dead: Error | null = null;
  readonly ready: Promise<number>;

  constructor(module: WebAssembly.Module | null, wasmBaseUrl: string, onCrash: (msg: string) => void) {
    this.worker = new Worker(new URL('./raw.worker.ts', import.meta.url), { type: 'module' });
    this.worker.onmessage = (ev: MessageEvent) => {
      const msg = ev.data as { id: number; ok: boolean; error?: string } & Record<string, unknown>;
      const p = this.pending.get(msg.id);
      if (!p) return;
      this.pending.delete(msg.id);
      if (msg.ok) p.resolve(msg);
      else p.reject(new Error(String(msg.error)));
    };
    this.worker.onerror = (ev: ErrorEvent) => {
      // 隔离 wasm32 panic = "abort" 或 OOM：让在等的调用失败，由调度方终止并回退
      ev.preventDefault?.();
      const text = ev.message || 'RAW Worker 发生异常中止（已隔离）';
      this.fail(new Error(text));
      onCrash(text);
    };
    // 极少数浏览器不能结构化克隆 WebAssembly.Module（DataCloneError）：退回按 URL 加载
    this.ready = this.call({ type: 'init', module, wasmBaseUrl })
      .catch((err: unknown) => {
        if (module && err instanceof Error && err.name === 'DataCloneError') {
          return this.call({ type: 'init', module: null, wasmBaseUrl });
        }
        throw err;
      })
      .then((r) => Number(r.wasmLoadMs));
    // 预热了却没用上就被终止的 Worker：别让它的 ready 变成未处理的拒绝
    this.ready.catch(() => {});
  }

  call(msg: Record<string, unknown>, transfer: Transferable[] = []): Promise<Record<string, unknown>> {
    if (this.dead) return Promise.reject(this.dead);
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      try {
        this.worker.postMessage({ ...msg, id }, transfer);
      } catch (err) {
        this.pending.delete(id);
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  }

  fail(err: Error) {
    if (!this.dead) this.dead = err;
    for (const p of this.pending.values()) p.reject(err);
    this.pending.clear();
  }

  terminate(err: Error) {
    this.worker.terminate();
    this.fail(err);
  }
}

/** 编译好的 RAW 模块，按 URL 只编译一次，解码池和照片条缩略图共用。null：浏览器不能跨 Worker 传 Module，各自按 URL 加载。 */
const compiledModules = new Map<string, Promise<WebAssembly.Module | null>>();

function compiledRawModule(wasmBaseUrl: string): Promise<WebAssembly.Module | null> {
  const url = rawWasmUrls(wasmBaseUrl).wasm;
  let promise = compiledModules.get(url);
  if (!promise) {
    promise = (async () => {
      try {
        if (typeof WebAssembly.compileStreaming === 'function') {
          return await WebAssembly.compileStreaming(fetch(url));
        }
        const bytes = await (await fetch(url)).arrayBuffer();
        return await WebAssembly.compile(bytes);
      } catch {
        // MIME 不对、CSP 等：各 Worker 自己按 URL 加载（依赖 HTTP 缓存）；下次再试编译
        compiledModules.delete(url);
        return null;
      }
    })();
    compiledModules.set(url, promise);
  }
  return promise;
}

export class RawDecodePool {
  private readonly wasmBaseUrl: string;
  private workers = new Set<RawWorker>();
  /** 预热好的带 Worker（下次 decode 直接用）。 */
  private warm: RawWorker[] = [];
  /** 解码任务的代号：新任务或取消时加一，旧任务在每个 await 之后自查，过时就停。 */
  private generation = 0;
  /** terminateNow 的代号：预热只被它取消，不被新任务取消。 */
  private epoch = 0;
  private activeReject: ((e: Error) => void) | null = null;

  private status: RawWorkerStatus = {
    state: 'unloaded',
    wasmLoadedEver: false,
    terminateCount: 0,
    crashRecoverCount: 0,
    lastDecodeMs: null,
    lastError: null,
  };

  private listeners = new Set<(s: RawWorkerStatus) => void>();

  constructor(wasmBaseUrl: string) {
    this.wasmBaseUrl = wasmBaseUrl.replace(/\/?$/, '/');
  }

  getStatus(): RawWorkerStatus {
    return { ...this.status };
  }

  subscribe(cb: (s: RawWorkerStatus) => void): () => void {
    this.listeners.add(cb);
    cb(this.getStatus());
    return () => this.listeners.delete(cb);
  }

  private emit(patch: Partial<RawWorkerStatus>) {
    this.status = { ...this.status, ...patch };
    const snap = this.getStatus();
    for (const cb of this.listeners) cb(snap);
  }

  private compiledModule(): Promise<WebAssembly.Module | null> {
    return compiledRawModule(this.wasmBaseUrl);
  }

  private spawn(module: WebAssembly.Module | null): RawWorker {
    const w = new RawWorker(module, this.wasmBaseUrl, () => this.onCrash());
    this.workers.add(w);
    return w;
  }

  private onCrash() {
    this.emit({
      state: 'error',
      crashRecoverCount: this.status.crashRecoverCount + 1,
    });
  }

  private kill(w: RawWorker) {
    if (!this.workers.delete(w)) return;
    w.terminate(new RawCancelledError());
    this.emit({ terminateCount: this.status.terminateCount + 1 });
  }

  /** 预热的带 Worker 补到 k 个。 */
  private ensureWarm(module: WebAssembly.Module | null, k: number) {
    while (this.warm.length < k) this.warm.push(this.spawn(module));
  }

  private dropWarm() {
    for (const w of this.warm) this.kill(w);
    this.warm = [];
  }

  /** 认出是 RAW 时就调用：编译模块并预热带 Worker（与读文件、内嵌预览并行）。 */
  prewarm() {
    const k = rawBandCount(null);
    if (k < 2) return;
    const epoch = this.epoch;
    void this.compiledModule().then((module) => {
      if (epoch === this.epoch) this.ensureWarm(module, k);
    });
  }

  /** 立刻终止全部 RAW Worker 并释放全部线性内存；正在等的解码以 RawCancelledError 结束。 */
  terminateNow(_reason = 'manual') {
    this.generation++;
    this.epoch++;
    const reject = this.activeReject;
    this.activeReject = null;
    const had = this.workers.size > 0;
    for (const w of [...this.workers]) this.kill(w);
    this.warm = [];
    if (reject) reject(new RawCancelledError());
    if (had) this.emit({ state: 'terminated' });
  }

  /**
   * 解码 RAW 文件字节。分带路径下各块经 `sink` 写进 Render Worker 的待提交纹理（调用方随后 commit）；
   * 单 Worker 路径返回整张像素。`reload` 用于带 Worker 出错后单 Worker 重解（原缓冲已转交）。
   */
  async decode(
    buffer: ArrayBuffer,
    fileName: string,
    maxDimension: number,
    sink: RawBlockSink,
    reload: () => Promise<ArrayBuffer>,
  ): Promise<RawDecodeOutput> {
    // 新任务：先取消旧的（保留已预热的带 Worker）
    if (this.activeReject) {
      for (const w of [...this.workers]) if (!this.warm.includes(w)) this.kill(w);
      const reject = this.activeReject;
      this.activeReject = null;
      reject(new RawCancelledError());
    }
    const gen = ++this.generation;
    this.emit({ state: 'decoding', lastError: null });

    const cancelled = new Promise<never>((_, reject) => {
      this.activeReject = reject;
    });
    cancelled.catch(() => {});
    const race = <T>(p: Promise<T>) => Promise.race([p, cancelled]);
    /** 每个 await 之后调用：任务过时（切图、取消）就停，绝不再碰 Worker 或 Render Worker。 */
    const check = () => {
      if (gen !== this.generation) throw new RawCancelledError();
    };

    const t0 = performance.now();
    try {
      let out: RawDecodeOutput;
      try {
        out = await race(this.decodeOnce(buffer, fileName, maxDimension, sink, race, check, t0));
      } catch (err) {
        if (err instanceof RawCancelledError || gen !== this.generation) throw err;
        // 只有分带阶段出错（含带 Worker 崩溃、OOM）才回退；解包阶段的错误（文件坏、不支持）照常报
        if (!(err as { banded?: boolean }).banded) throw err;
        sink.abort();
        for (const w of [...this.workers]) this.kill(w);
        this.warm = [];
        const message = err instanceof Error ? err.message : String(err);
        console.warn('[Spektrum] RAW 分带解码失败，改用单 Worker 重解：', message);
        const again = await race(reload());
        check();
        out = await race(this.decodeSingle(again, fileName, maxDimension, t0, `分带失败：${message}`));
      }
      check();
      this.activeReject = null;
      this.dropWarm();
      this.emit({
        state: 'terminated',
        wasmLoadedEver: true,
        lastDecodeMs: out.decodeMs,
        lastError: null,
      });
      return out;
    } catch (err) {
      if (gen === this.generation) {
        this.activeReject = null;
        for (const w of [...this.workers]) this.kill(w);
        this.warm = [];
        if (!(err instanceof RawCancelledError)) {
          this.emit({
            state: 'error',
            wasmLoadedEver: true,
            lastError: err instanceof Error ? err.message : String(err),
          });
        }
      }
      throw err;
    }
  }

  /** 单 Worker：一个 Worker 整图解完。 */
  private async decodeSingle(
    buffer: ArrayBuffer,
    fileName: string,
    maxDimension: number,
    t0: number,
    reason: string,
  ): Promise<RawWholeOutput> {
    const module = await this.compiledModule();
    const w = this.spawn(module);
    try {
      const wasmLoadMs = await w.ready;
      const r = await w.call({ type: 'decode', fileName, maxDimension, buffer }, [buffer]);
      return {
        kind: 'whole',
        width: Number(r.width),
        height: Number(r.height),
        metaJson: String(r.metaJson),
        wasmLoadMs,
        decodeMs: performance.now() - t0,
        pixelsBuffer: r.pixelsBuffer as ArrayBuffer,
        bands: 1,
        reason,
      };
    } finally {
      this.kill(w);
    }
  }

  private async decodeOnce(
    buffer: ArrayBuffer,
    fileName: string,
    maxDimension: number,
    sink: RawBlockSink,
    race: <T>(p: Promise<T>) => Promise<T>,
    check: () => void,
    t0: number,
  ): Promise<RawDecodeOutput> {
    const module = await this.compiledModule();
    check();
    const coordinator = this.spawn(module);
    // 带 Worker 与协调 Worker 的解包并行实例化
    this.ensureWarm(module, rawBandCount(null));
    let coordinatorAlive = true;
    const releaseCoordinator = () => {
      if (coordinatorAlive) {
        coordinatorAlive = false;
        this.kill(coordinator);
      }
    };
    try {
      const wasmLoadMs = await coordinator.ready;
      check();
      const prep = await coordinator.call(
        { type: 'prepare', fileName, maxDimension, buffer },
        [buffer],
      );
      check();
      const tPrepare = performance.now() - t0;
      const pixels = Number(prep.pixelCount);
      const k = prep.bandable ? rawBandCount(pixels) : 1;
      if (k < 2) {
        // 单 Worker 路径：协调 Worker 自己整图解完，预热的带 Worker 用不上
        this.dropWarm();
        const r = await coordinator.call({ type: 'develop' });
        check();
        return {
          kind: 'whole',
          width: Number(r.width),
          height: Number(r.height),
          metaJson: String(r.metaJson),
          wasmLoadMs,
          decodeMs: performance.now() - t0,
          pixelsBuffer: r.pixelsBuffer as ArrayBuffer,
          bands: 1,
          reason: prep.bandable ? `像素少（${(pixels / 1e6).toFixed(1)} MP）` : '不能分带（LinearRaw 或 OpcodeList3 里有几何校正）',
        };
      }

      // 带 Worker：先用预热的，不够再起，多了就关
      const bandWorkers = this.warm.splice(0, k);
      this.dropWarm();
      while (bandWorkers.length < k) bandWorkers.push(this.spawn(module));

      const split = await coordinator.call({ type: 'split', bands: k });
      check();
      // 各带输入都已拷出：立即归还协调 Worker 的线性内存（约 670 MB）
      releaseCoordinator();
      const tSplit = performance.now() - t0;
      const metaJson = String(split.metaJson);
      const inputs = split.buffers as ArrayBuffer[];
      const used = bandWorkers.splice(0, inputs.length);
      for (const w of bandWorkers) this.kill(w);

      const begun = sink.begin(metaJson);
      const tagged = <T>(p: Promise<T>) =>
        p.catch((e: unknown) => {
          const err = e instanceof Error ? e : new Error(String(e));
          if (!(err instanceof RawCancelledError)) (err as { banded?: boolean }).banded = true;
          throw err;
        });

      const histograms = await race(
        tagged(
          Promise.all(
            used.map(async (w, i) => {
              await w.ready;
              check();
              const r = await w.call({ type: 'band', buffer: inputs[i] }, [inputs[i]]);
              return r.histogram as ArrayBuffer;
            }),
          ),
        ),
      );
      check();
      const tHist = performance.now() - t0;
      const moments = await race(
        tagged(
          Promise.all(
            used.map(async (w) => {
              const r = await w.call({ type: 'moments', histograms });
              return (r.moments as ArrayBuffer | null) ?? null;
            }),
          ),
        ),
      );
      check();
      const tMoments = performance.now() - t0;
      // 每一带算出来的“要不要恢复”都一样（同一份合并后的直方图）
      const allMoments = moments.every((m) => m !== null) ? (moments as ArrayBuffer[]) : null;
      await race(tagged(begun));
      check();
      let recoveredPixels = 0;
      await race(
        tagged(
          Promise.all(
            used.map(async (w) => {
              const r = await w.call({ type: 'finish', moments: allMoments });
              recoveredPixels += Number(r.recoveredPixels);
              const pixelsBuffer = r.pixelsBuffer as ArrayBuffer;
              // 交出矩形后立刻终止这个带 Worker，归还它的线性内存
              this.kill(w);
              check();
              await sink.block(
                Number(r.x),
                Number(r.y),
                Number(r.width),
                Number(r.height),
                pixelsBuffer,
              );
            }),
          ),
        ),
      );
      const tBlocks = performance.now() - t0;
      return {
        kind: 'banded',
        width: Number(split.width),
        height: Number(split.height),
        metaJson,
        wasmLoadMs,
        decodeMs: tBlocks,
        bands: used.length,
        recoveredPixels,
        phases: {
          prepare: tPrepare,
          split: tSplit,
          histograms: tHist,
          moments: tMoments,
          blocks: tBlocks,
        },
      };
    } finally {
      releaseCoordinator();
    }
  }
}

/** 一张照片条缩略图：RGBA 8 位，已按文件方向转正。 */
export interface RawThumbnail {
  width: number;
  height: number;
  rgba: ArrayBuffer;
}

/** 照片条缩略图的 Worker 闲置多久后终止（归还线性内存；下一批再按需创建，模块已编译好）。 */
const THUMBNAIL_IDLE_MS = 4000;

/**
 * 照片条缩略图（RAW、DNG、TIFF）：在一个独立的 RAW Worker 里跑 `filmstrip_thumbnail`，和桌面同一条规则
 * （先按文件结构取内嵌预览并按方向转正，取不到再从原始数据出小图）。
 * - 独立于解码池：切图时 `terminateNow` 不会打断它，它也不占解码用的 Worker；
 * - 一次只做一张，排队；闲置 `THUMBNAIL_IDLE_MS` 后终止，崩溃（畸形文件 panic）后下一张换新 Worker。
 */
export class RawThumbnailer {
  private readonly wasmBaseUrl: string;
  private worker: RawWorker | null = null;
  private queue: Promise<unknown> = Promise.resolve();
  private idleTimer: ReturnType<typeof setTimeout> | null = null;
  private pending = 0;

  constructor(wasmBaseUrl: string) {
    this.wasmBaseUrl = wasmBaseUrl.replace(/\/?$/, '/');
  }

  /** 取不到（不认识的格式、文件坏、Worker 崩溃）时是 null。 */
  thumbnail(file: File, longSide: number): Promise<RawThumbnail | null> {
    this.pending++;
    if (this.idleTimer !== null) {
      clearTimeout(this.idleTimer);
      this.idleTimer = null;
    }
    const run = this.queue.then(() => this.runOne(file, longSide));
    this.queue = run.catch(() => {});
    return run.finally(() => {
      this.pending--;
      if (this.pending === 0) {
        this.idleTimer = setTimeout(() => this.stop(), THUMBNAIL_IDLE_MS);
      }
    });
  }

  private async runOne(file: File, longSide: number): Promise<RawThumbnail | null> {
    if (!this.worker) {
      const module = await compiledRawModule(this.wasmBaseUrl);
      const worker = new RawWorker(module, this.wasmBaseUrl, () => {
        if (this.worker === worker) this.worker = null;
      });
      this.worker = worker;
    }
    const worker = this.worker;
    try {
      await worker.ready;
      const r = await worker.call({ type: 'thumbnail', file, longSide });
      if (!r.pixelsBuffer) return null;
      return {
        width: Number(r.width),
        height: Number(r.height),
        rgba: r.pixelsBuffer as ArrayBuffer,
      };
    } catch {
      // 崩溃的 Worker 已不能再用：终止，下一张换新的
      if (this.worker === worker) {
        this.worker = null;
        worker.terminate(new RawCancelledError());
      }
      return null;
    }
  }

  private stop() {
    this.idleTimer = null;
    if (this.pending > 0 || !this.worker) return;
    this.worker.terminate(new RawCancelledError());
    this.worker = null;
  }
}
