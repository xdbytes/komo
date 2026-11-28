// Spektrum W0 Dedicated Web Worker：持有 OffscreenCanvas WebGPU Surface 与 W0Engine。
import init, { W0Engine } from "./pkg/spektrum_web_render.js";

const FILM_FILES = [
  "kodak-portra-400.toml",
  "kodak-supra-endura.toml",
  "kodak-vision3-250d.toml",
  "kodak-endura-premier.toml",
  "kodak-tri-x-400.toml",
  "ilford-multigrade-v-rc.toml",
  "fujichrome-velvia-50.toml",
];

let engine = null;
let cachedFilmTomls = null;
let rendering = false;
let pendingRender = null;

async function fetchText(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`拉取 ${url} 失败：HTTP ${res.status}`);
  return await res.text();
}

async function fetchBytes(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`拉取 ${url} 失败：HTTP ${res.status}`);
  return new Uint8Array(await res.arrayBuffer());
}

async function ensureFilmTomls() {
  if (!cachedFilmTomls) {
    cachedFilmTomls = await Promise.all(
      FILM_FILES.map((name) => fetchText(`/data/films/${name}`))
    );
  }
  return cachedFilmTomls;
}

function summarizeSamples(arr) {
  const s = [...arr].sort((a, b) => a - b);
  const n = s.length;
  if (n === 0) return { count: 0, p50Ms: 0, p95Ms: 0, p99Ms: 0, maxMs: 0, meanMs: 0 };
  const pct = (p) => s[Math.min(n - 1, Math.max(0, Math.ceil(n * p) - 1))];
  const mean = s.reduce((a, b) => a + b, 0) / n;
  return {
    count: n,
    p50Ms: Number(pct(0.5).toFixed(3)),
    p95Ms: Number(pct(0.95).toFixed(3)),
    p99Ms: Number(pct(0.99).toFixed(3)),
    maxMs: Number(s[n - 1].toFixed(3)),
    meanMs: Number(mean.toFixed(3)),
  };
}

function nextWorkerRaf() {
  return new Promise((resolve) => {
    if (typeof self.requestAnimationFrame === "function") {
      self.requestAnimationFrame((ts) => resolve(ts));
    } else {
      setTimeout(() => resolve(performance.now()), 16);
    }
  });
}

async function runRafSequence(frames, varyNegative) {
  // 预热缓存并清空队列
  await engine.render_frame(0.0, 0.0, false, true);
  if (varyNegative) {
    await engine.render_frame(-1.0, 0.0, true, true);
  }
  const intervals = [];
  const submits = [];
  let prev = await nextWorkerRaf();
  const wallStart = performance.now();
  for (let i = 0; i < frames; i++) {
    const ev = -1.0 + 2.0 * (i / frames);
    const submitMs = engine.render_frame_nowait(varyNegative ? ev : 0.0, varyNegative ? 0.0 : ev, true);
    submits.push(submitMs);
    const now = await nextWorkerRaf();
    intervals.push(now - prev);
    prev = now;
  }
  const rafWallMs = performance.now() - wallStart;
  await engine.wait_gpu_idle();
  const totalWithFlushMs = performance.now() - wallStart;
  return {
    frames,
    hasWorkerRaf: typeof self.requestAnimationFrame === "function",
    rafWallMs: Number(rafWallMs.toFixed(2)),
    totalWithFlushMs: Number(totalWithFlushMs.toFixed(2)),
    achievedFps: Number(((frames * 1000) / Math.max(totalWithFlushMs, 1)).toFixed(1)),
    effectiveMsPerFrame: Number((totalWithFlushMs / frames).toFixed(3)),
    interval: summarizeSamples(intervals),
    submit: summarizeSamples(submits),
  };
}

async function runRafDragBenchmark(frames) {
  engine.resize_surface(2560, 1600);
  const printDrag = await runRafSequence(frames, false);
  const negativeDrag = await runRafSequence(frames, true);
  await engine.render_frame(0.0, 0.0, false, true);
  return { viewport: [2560, 1600], printDrag, negativeDrag };
}

async function drainRenderLoop() {
  if (rendering || !engine) return;
  rendering = true;
  try {
    while (pendingRender) {
      const req = pendingRender;
      pendingRender = null;
      const json = await engine.render_frame(
        req.negEv,
        req.printEv,
        req.interactive,
        true
      );
      self.postMessage({
        type: "renderResult",
        data: JSON.parse(json),
        negEv: req.negEv,
        printEv: req.printEv,
        interactive: req.interactive,
      });
    }
  } catch (err) {
    self.postMessage({ type: "error", message: String(err) });
  } finally {
    rendering = false;
  }
}

self.onmessage = async (event) => {
  const msg = event.data;
  try {
    if (msg.type === "init") {
      await init();
      const films = await ensureFilmTomls();
      engine = await W0Engine.create_offscreen(
        msg.canvas,
        msg.width,
        msg.height,
        msg.preferDisplayP3,
        films
      );
      // 默认生成 3840×2400 合成 16 位测试图并渲染首帧。
      const loadJson = engine.load_synthetic_photo(3840, 2400);
      const firstJson = await engine.render_frame(0.0, 0.0, false, true);
      self.postMessage({
        type: "ready",
        info: JSON.parse(engine.info_json()),
        photo: JSON.parse(loadJson),
        firstFrame: JSON.parse(firstJson),
      });
      return;
    }

    if (!engine) {
      throw new Error("引擎尚未初始化");
    }

    if (msg.type === "resize") {
      engine.resize_surface(msg.width, msg.height);
      self.postMessage({ type: "resized", width: msg.width, height: msg.height });
      return;
    }

    if (msg.type === "loadPhoto") {
      const bytes = new Uint8Array(msg.buffer);
      const photo = JSON.parse(engine.load_photo_bytes(bytes));
      const frame = JSON.parse(await engine.render_frame(msg.negEv, msg.printEv, false, true));
      self.postMessage({ type: "photoLoaded", photo, frame });
      return;
    }

    if (msg.type === "loadSynthetic") {
      const photo = JSON.parse(engine.load_synthetic_photo(msg.width, msg.height));
      const frame = JSON.parse(await engine.render_frame(msg.negEv, msg.printEv, false, true));
      self.postMessage({ type: "photoLoaded", photo, frame });
      return;
    }

    if (msg.type === "render") {
      pendingRender = msg;
      await drainRenderLoop();
      return;
    }

    if (msg.type === "benchDrag") {
      self.postMessage({ type: "status", message: "正在运行 2560×1600 连续拖动基准（同步等待口径）..." });
      const data = JSON.parse(await engine.run_drag_benchmark(msg.iters || 120));
      self.postMessage({ type: "benchDragResult", data });
      return;
    }

    if (msg.type === "benchThroughput") {
      self.postMessage({ type: "status", message: "正在运行纯 GPU 批处理吞吐基准（剔除 IPC 轮询底噪）..." });
      const data = JSON.parse(await engine.run_gpu_throughput_benchmark(msg.batch || 60));
      self.postMessage({ type: "benchThroughputResult", data });
      return;
    }

    if (msg.type === "benchRaf") {
      self.postMessage({ type: "status", message: "正在运行真实 rAF 连续拖动呈现基准（120 帧）..." });
      const data = await runRafDragBenchmark(msg.frames || 120);
      self.postMessage({ type: "benchRafResult", data });
      return;
    }

    if (msg.type === "bench45mp") {
      self.postMessage({ type: "status", message: "正在运行 45 MP (8192×5464) 分块全分辨率出图..." });
      const r1536 = JSON.parse(await engine.run_45mp_export_benchmark(1536));
      const r1024 = JSON.parse(await engine.run_45mp_export_benchmark(1024));
      // 恢复 3840×2400 预览测试图便于继续互动
      engine.load_synthetic_photo(3840, 2400);
      await engine.render_frame(0.0, 0.0, false, true);
      self.postMessage({ type: "bench45mpResult", data: { tile1536: r1536, tile1024: r1024 } });
      return;
    }

    if (msg.type === "benchLut") {
      self.postMessage({ type: "status", message: "正在测量单线程 WASM 冷建表耗时..." });
      const films = await ensureFilmTomls();
      const data = JSON.parse(await engine.run_lut_build_benchmark(films));
      self.postMessage({ type: "benchLutResult", data });
      return;
    }

    if (msg.type === "checkGolden") {
      self.postMessage({ type: "status", message: "正在运行金样图逐像素与 QA-02 线性比对..." });
      const [g256, g151] = await Promise.all([
        fetchBytes("/testdata/golden/film_256x128.png"),
        fetchBytes("/testdata/golden/film_151x75.png"),
      ]);
      const data = JSON.parse(await engine.run_golden_qa02_check(g256, g151));
      const png256 = engine.take_golden_png(0);
      const png151 = engine.take_golden_png(1);
      const transfers = [];
      if (png256) transfers.push(png256.buffer);
      if (png151) transfers.push(png151.buffer);
      self.postMessage(
        {
          type: "goldenResult",
          data,
          png256: png256 ? png256.buffer : null,
          png151: png151 ? png151.buffer : null,
        },
        transfers
      );
      return;
    }
  } catch (err) {
    self.postMessage({
      type: "error",
      message: err instanceof Error ? `${err.message}\n${err.stack || ""}` : String(err),
    });
  }
};
