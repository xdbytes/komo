/**
 * RAW Worker 生命周期管理器（D-42）：
 * - 严格懒加载：未打开 RAW 前绝不创建 Worker，浏览器零下载 spektrum-web-raw.wasm；
 * - 解码途中切图立即 terminate() 秒杀旧任务并 100% 回收线性内存；
 * - 解码完成后启动 15 秒空闲倒计时，超时自动 terminate() 将峰值内存归还操作系统；
 * - 捕获 worker.onerror（如 panic = "abort"）做故障隔离并自动清理，下次按需重建。
 */

import type { RawWorkerStatus } from './types';

const IDLE_TERMINATE_MS = 15_000;

export interface RawDecodeOutput {
  width: number;
  height: number;
  metaJson: string;
  wasmLoadMs: number;
  decodeMs: number;
  pixelsBuffer: ArrayBuffer;
}

export class RawCancelledError extends Error {
  constructor() {
    super('RAW 解码已取消');
    this.name = 'RawCancelledError';
  }
}

export class RawWorkerManager {
  private worker: Worker | null = null;
  private idleTimer: ReturnType<typeof setTimeout> | null = null;
  private nextJobId = 1;
  private activeJob: {
    id: number;
    resolve: (v: RawDecodeOutput) => void;
    reject: (e: Error) => void;
  } | null = null;

  private status: RawWorkerStatus = {
    state: 'unloaded',
    wasmLoadedEver: false,
    terminateCount: 0,
    crashRecoverCount: 0,
    lastDecodeMs: null,
    lastError: null,
  };

  private listeners = new Set<(s: RawWorkerStatus) => void>();
  private readonly wasmBaseUrl: string;

  constructor(wasmBaseUrl: string) {
    this.wasmBaseUrl = wasmBaseUrl;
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

  private clearIdleTimer() {
    if (this.idleTimer !== null) {
      clearTimeout(this.idleTimer);
      this.idleTimer = null;
    }
  }

  private armIdleTimer() {
    this.clearIdleTimer();
    this.idleTimer = setTimeout(() => {
      if (!this.activeJob && this.worker) {
        this.terminateNow('idle-timeout');
      }
    }, IDLE_TERMINATE_MS);
  }

  /** 立刻终止 RAW Worker 并释放全部 1.2 GB WASM 线性内存。 */
  terminateNow(_reason = 'manual') {
    this.clearIdleTimer();
    if (this.activeJob) {
      const job = this.activeJob;
      this.activeJob = null;
      job.reject(new RawCancelledError());
    }
    if (this.worker) {
      this.worker.terminate();
      this.worker = null;
      this.emit({
        state: 'terminated',
        terminateCount: this.status.terminateCount + 1,
      });
    }
  }

  private ensureWorker(): Worker {
    if (this.worker) return this.worker;
    const worker = new Worker(new URL('./raw.worker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = (ev: MessageEvent) => {
      const msg = ev.data;
      const job = this.activeJob;
      if (!job || msg.id !== job.id) return;
      this.activeJob = null;
      if (msg.ok) {
        this.emit({
          state: 'idle',
          wasmLoadedEver: true,
          lastDecodeMs: msg.decodeMs,
          lastError: null,
        });
        this.armIdleTimer();
        job.resolve({
          width: msg.width,
          height: msg.height,
          metaJson: msg.metaJson,
          wasmLoadMs: msg.wasmLoadMs,
          decodeMs: msg.decodeMs,
          pixelsBuffer: msg.pixelsBuffer as ArrayBuffer,
        });
      } else {
        this.emit({
          state: 'idle',
          wasmLoadedEver: true,
          lastError: msg.error,
        });
        this.armIdleTimer();
        job.reject(new Error(String(msg.error)));
      }
    };

    worker.onerror = (ev: ErrorEvent) => {
      // 隔离 wasm32 panic = "abort" 或 OOM：终止受损 Worker，主渲染器毫发无伤，下次自动重建
      this.clearIdleTimer();
      worker.terminate();
      if (this.worker === worker) {
        this.worker = null;
      }
      const errMsg = ev.message || 'RAW Worker 发生异常中止（已隔离并将在下次自动重建）';
      this.emit({
        state: 'error',
        terminateCount: this.status.terminateCount + 1,
        crashRecoverCount: this.status.crashRecoverCount + 1,
        lastError: errMsg,
      });
      if (this.activeJob) {
        const job = this.activeJob;
        this.activeJob = null;
        job.reject(new Error(errMsg));
      }
    };

    this.worker = worker;
    return worker;
  }

  /**
   * 解码内存中的 RAW 文件字节：
   * - 若已有旧任务在运行，立即 terminate() 秒取消并回收内存；
   * - 若上一次解的是高像素大图（> 24 MP），先回收再启新实例以防线性内存堆顶叠加 OOM；
   * - 常规尺寸且空闲时复用已加载好的 WASM 实例，避免每次切图重编译 4.3 MiB WASM。
   */
  private lastDecodedPixels = 0;

  decode(buffer: ArrayBuffer, fileName: string, maxDimension: number): Promise<RawDecodeOutput> {
    if (this.worker && (this.activeJob !== null || this.lastDecodedPixels > 24_000_000)) {
      this.terminateNow('switch-photo');
    }
    this.clearIdleTimer();
    const worker = this.ensureWorker();
    const id = this.nextJobId++;
    this.emit({ state: 'decoding', lastError: null });

    return new Promise<RawDecodeOutput>((resolve, reject) => {
      this.activeJob = {
        id,
        resolve: (out) => {
          this.lastDecodedPixels = out.width * out.height;
          resolve(out);
        },
        reject,
      };
      worker.postMessage(
        {
          id,
          wasmBaseUrl: this.wasmBaseUrl,
          fileName,
          maxDimension,
          buffer,
        },
        [buffer],
      );
    });
  }
}
