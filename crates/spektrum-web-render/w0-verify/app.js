// Spektrum W0 验证页主线程控制脚本（外置以保持零 unsafe-inline 的严格 CSP，PRV-01）。
// 优先在 Dedicated Web Worker 中使用 OffscreenCanvas；若浏览器不支持 Worker 内 OffscreenCanvas WebGPU，
// 自动回退到主线程 HtmlCanvasElement（同一份 spektrum-web-render.wasm，D-42）。
import initWasm, { W0Engine } from "./pkg/spektrum_web_render.js";

const FILM_FILES = [
  "kodak-portra-400.toml",
  "kodak-supra-endura.toml",
  "kodak-vision3-250d.toml",
  "kodak-endura-premier.toml",
  "kodak-tri-x-400.toml",
  "ilford-multigrade-v-rc.toml",
  "fujichrome-velvia-50.toml",
];

let canvas = document.getElementById("canvas");
const statusBadge = document.getElementById("statusBadge");
const gamutBadge = document.getElementById("gamutBadge");
const envLine = document.getElementById("envLine");
const frameLine = document.getElementById("frameLine");
const negSlider = document.getElementById("negSlider");
const printSlider = document.getElementById("printSlider");
const negVal = document.getElementById("negVal");
const printVal = document.getElementById("printVal");
const fileInput = document.getElementById("fileInput");
const btnSynthetic = document.getElementById("btnSynthetic");
const btnRunAll = document.getElementById("btnRunAll");
const btnBenchDrag = document.getElementById("btnBenchDrag");
const btnBench45mp = document.getElementById("btnBench45mp");
const btnBenchLut = document.getElementById("btnBenchLut");
const btnGolden = document.getElementById("btnGolden");
const btnSaveReport = document.getElementById("btnSaveReport");
const gateSummary = document.getElementById("gateSummary");
const reportOutput = document.getElementById("reportOutput");
const goldenLinks = document.getElementById("goldenLinks");

const preferDisplayP3 = window.matchMedia("(color-gamut: p3)").matches;
gamutBadge.textContent = `Display P3: ${preferDisplayP3 ? "Yes" : "No"}`;

function detectBrowserTag() {
  const ua = navigator.userAgent;
  if (ua.includes("Firefox/")) return "firefox-" + (ua.match(/Firefox\/([\d.]+)/)?.[1] || "unknown");
  if (ua.includes("Edg/")) return "edge-" + (ua.match(/Edg\/([\d.]+)/)?.[1] || "unknown");
  if (ua.includes("Chrome/")) return "chrome-" + (ua.match(/Chrome\/([\d.]+)/)?.[1] || "unknown");
  if (ua.includes("Safari/")) return "safari-" + (ua.match(/Version\/([\d.]+)/)?.[1] || "unknown");
  return "unknown";
}

const report = {
  timestamp: new Date().toISOString(),
  browserTag: detectBrowserTag(),
  userAgent: navigator.userAgent,
  devicePixelRatio: window.devicePixelRatio,
  screenDisplayP3: preferDisplayP3,
  workerMode: "offscreen-worker",
  workerFallbackReason: null,
  env: null,
  drag: null,
  gpuThroughput: null,
  rafDrag: null,
  export45mp: null,
  lutBuild: null,
  golden: null,
};

window.__SPEKTRUM_W0__ = {
  report,
  ready: false,
  done: false,
  error: null,
  runAll: null,
};

function updateReportView() {
  reportOutput.textContent = JSON.stringify(report, null, 2);
  const parts = [];
  if (report.drag) {
    const p = report.drag.printDrag.p95Ms;
    const n = report.drag.negativeDrag.p95Ms;
    const ok = p <= 16.0 && n <= 16.0;
    parts.push(
      `逐帧同步拖动 p95：印放 ${p.toFixed(2)} ms / 负片 ${n.toFixed(2)} ms ` +
        `<span class="${ok ? "ok" : "warn"}">${ok ? "≤ 16 ms" : "> 16 ms"}</span>`
    );
  }
  if (report.gpuThroughput) {
    const p = report.gpuThroughput.printDrag.avgMs;
    const n = report.gpuThroughput.negativeDrag.avgMs;
    const s = report.gpuThroughput.settledFull.avgMs;
    const ok = p <= 14.0 && n <= 14.0;
    parts.push(
      `纯 GPU 批测均摊：印放 ${p.toFixed(2)} ms / 负片 ${n.toFixed(2)} ms / 松手 ${s.toFixed(2)} ms ` +
        `<span class="${ok ? "ok" : "fail"}">${ok ? "PASS ≤ 14 ms" : "> 14 ms"}</span>`
    );
  }
  if (report.rafDrag) {
    const pf = report.rafDrag.printDrag;
    const nf = report.rafDrag.negativeDrag;
    const ok = pf.interval.p95Ms <= 18.0 && nf.interval.p95Ms <= 18.0;
    parts.push(
      `真实 rAF 拖动 (120帧)：印放 ${pf.achievedFps} fps (间隔 p50/p95 ${pf.interval.p50Ms}/${pf.interval.p95Ms} ms, 均摊 ${pf.effectiveMsPerFrame} ms)；` +
        `负片 ${nf.achievedFps} fps (间隔 p50/p95 ${nf.interval.p50Ms}/${nf.interval.p95Ms} ms, 均摊 ${nf.effectiveMsPerFrame} ms) ` +
        `<span class="${ok ? "ok" : "warn"}">${ok ? "60+ Hz 流畅" : "见详细"}</span>`
    );
  }
  if (report.export45mp) {
    const t1536 = report.export45mp.tile1536.totalMs;
    const t1024 = report.export45mp.tile1024.totalMs;
    const ok = Math.min(t1536, t1024) <= 2000.0;
    parts.push(
      `45 MP 出图：tile1536 ${t1536.toFixed(1)} ms / tile1024 ${t1024.toFixed(1)} ms ` +
        `<span class="${ok ? "ok" : "warn"}">${ok ? "PASS ≤ 2000 ms" : "> 2000 ms"}</span>`
    );
  }
  if (report.lutBuild) {
    parts.push(
      `单线程冷建表：首对 ${report.lutBuild.coldPortraSupraMs.toFixed(1)} ms，` +
        `换负片 ${report.lutBuild.switchNegativeVision3Ms.toFixed(1)} ms，` +
        `换相纸 ${report.lutBuild.switchPaperEnduraPremierMs.toFixed(1)} ms，` +
        `直扫 ${report.lutBuild.directScanStandardMs.toFixed(1)} ms`
    );
  }
  if (report.golden) {
    const g0 = report.golden.cases[0];
    const g1 = report.golden.cases[1];
    const ok = report.golden.allPass;
    parts.push(
      `金样图 & QA-02：256×128 max8=${g0.maxAbsDiff8Bit} (${g0.mismatchPercent.toFixed(4)}%) qa02=${g0.qa02MaxCodes.toFixed(4)}；` +
        `151×75 max8=${g1.maxAbsDiff8Bit} (${g1.mismatchPercent.toFixed(4)}%) qa02=${g1.qa02MaxCodes.toFixed(4)} ` +
        `<span class="${ok ? "ok" : "fail"}">${ok ? "PASS" : "FAIL"}</span>`
    );
  }
  gateSummary.innerHTML = parts.length ? parts.join("<br/>") : "尚未运行验收。";
}

function setControlsEnabled(enabled) {
  for (const el of [
    negSlider,
    printSlider,
    btnSynthetic,
    btnRunAll,
    btnBenchDrag,
    btnBench45mp,
    btnBenchLut,
    btnGolden,
    btnSaveReport,
  ]) {
    el.disabled = !enabled;
  }
}

function setStatus(text, cls = "") {
  statusBadge.textContent = text;
  statusBadge.className = "badge " + cls;
}

async function postErrorReport(msg) {
  try {
    await fetch("/api/report", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ...report, error: msg }),
    });
  } catch (_) {}
}

function setGoldenLinks(png256, png151) {
  goldenLinks.innerHTML = "";
  if (png256) {
    const url = URL.createObjectURL(new Blob([png256], { type: "image/png" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `web-golden-${report.browserTag}-film_256x128.png`;
    a.textContent = "下载 film_256x128.png";
    goldenLinks.appendChild(a);
  }
  if (png151) {
    const url = URL.createObjectURL(new Blob([png151], { type: "image/png" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `web-golden-${report.browserTag}-film_151x75.png`;
    a.textContent = "下载 film_151x75.png";
    goldenLinks.appendChild(a);
  }
}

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

// 统一传输抽象：优先 Dedicated Worker + OffscreenCanvas，失败自动回退主线程 HtmlCanvasElement。
let transport = null;

function createWorkerTransport() {
  return new Promise((resolve, reject) => {
    if (typeof canvas.transferControlToOffscreen !== "function") {
      reject(new Error("不支持 OffscreenCanvas.transferControlToOffscreen"));
      return;
    }
    const worker = new Worker("./worker.js", { type: "module" });
    const waiters = new Map();
    let settledInit = false;

    const waitFor = (type) =>
      new Promise((res, rej) => {
        waiters.set(type, { res, rej });
      });

    worker.onmessage = (e) => {
      const msg = e.data;
      if (msg.type === "status") {
        setStatus(msg.message);
        return;
      }
      if (msg.type === "error") {
        if (!settledInit) {
          settledInit = true;
          worker.terminate();
          reject(new Error(msg.message));
          return;
        }
        for (const [, w] of waiters) w.rej(new Error(msg.message));
        waiters.clear();
        return;
      }
      if (msg.type === "ready") {
        settledInit = true;
        resolve({
          mode: "offscreen-worker",
          info: msg.info,
          firstFrame: msg.firstFrame,
          render(negEv, printEv, interactive) {
            worker.postMessage({ type: "render", negEv, printEv, interactive });
          },
          async loadPhoto(buf, negEv, printEv) {
            const p = waitFor("photoLoaded");
            worker.postMessage({ type: "loadPhoto", buffer: buf, negEv, printEv }, [buf]);
            return await p;
          },
          async loadSynthetic(width, height, negEv, printEv) {
            const p = waitFor("photoLoaded");
            worker.postMessage({ type: "loadSynthetic", width, height, negEv, printEv });
            return await p;
          },
          async benchDrag(iters) {
            const p = waitFor("benchDragResult");
            worker.postMessage({ type: "benchDrag", iters });
            return (await p).data;
          },
          async benchThroughput(batch) {
            const p = waitFor("benchThroughputResult");
            worker.postMessage({ type: "benchThroughput", batch });
            return (await p).data;
          },
          async benchRaf(frames) {
            const p = waitFor("benchRafResult");
            worker.postMessage({ type: "benchRaf", frames });
            return (await p).data;
          },
          async bench45mp() {
            const p = waitFor("bench45mpResult");
            worker.postMessage({ type: "bench45mp" });
            return (await p).data;
          },
          async benchLut() {
            const p = waitFor("benchLutResult");
            worker.postMessage({ type: "benchLut" });
            return (await p).data;
          },
          async checkGolden() {
            const p = waitFor("goldenResult");
            worker.postMessage({ type: "checkGolden" });
            return await p;
          },
        });
        return;
      }
      if (msg.type === "renderResult") {
        frameLine.textContent =
          `${msg.interactive ? "drag" : "settled"} ${msg.data.renderWidth}×${msg.data.renderHeight} · ` +
          `gpu ${msg.data.gpuMs.toFixed(2)} ms (submit ${msg.data.submitMs.toFixed(2)} ms)`;
        return;
      }
      const w = waiters.get(msg.type);
      if (w) {
        waiters.delete(msg.type);
        w.res(msg);
      }
    };

    worker.onerror = (err) => {
      const e = new Error(`Worker 异常：${err.message || err}`);
      if (!settledInit) {
        settledInit = true;
        worker.terminate();
        reject(e);
        return;
      }
      for (const [, w] of waiters) w.rej(e);
      waiters.clear();
    };

    const offscreen = canvas.transferControlToOffscreen();
    worker.postMessage(
      { type: "init", canvas: offscreen, width: 2560, height: 1600, preferDisplayP3 },
      [offscreen]
    );
  });
}

async function createMainThreadTransport() {
  // 原 canvas 已经 transferControlToOffscreen，替换为全新 <canvas>
  const fresh = document.createElement("canvas");
  fresh.id = "canvas";
  fresh.width = 2560;
  fresh.height = 1600;
  canvas.replaceWith(fresh);
  canvas = fresh;

  await initWasm();
  const films = await Promise.all(FILM_FILES.map((name) => fetchText(`/data/films/${name}`)));
  const engine = await W0Engine.create_canvas(canvas, 2560, 1600, preferDisplayP3, films);
  engine.load_synthetic_photo(3840, 2400);
  const firstFrame = JSON.parse(await engine.render_frame(0.0, 0.0, false, true));
  const info = JSON.parse(engine.info_json());

  let busy = false;
  let pending = null;
  async function drain() {
    if (busy) return;
    busy = true;
    try {
      while (pending) {
        const req = pending;
        pending = null;
        const data = JSON.parse(await engine.render_frame(req.negEv, req.printEv, req.interactive, true));
        frameLine.textContent =
          `${req.interactive ? "drag" : "settled"} ${data.renderWidth}×${data.renderHeight} · ` +
          `gpu ${data.gpuMs.toFixed(2)} ms (submit ${data.submitMs.toFixed(2)} ms)`;
      }
    } finally {
      busy = false;
    }
  }

  return {
    mode: "main-thread-fallback",
    info,
    firstFrame,
    render(negEv, printEv, interactive) {
      pending = { negEv, printEv, interactive };
      drain();
    },
    async loadPhoto(buf, negEv, printEv) {
      const photo = JSON.parse(engine.load_photo_bytes(new Uint8Array(buf)));
      const frame = JSON.parse(await engine.render_frame(negEv, printEv, false, true));
      return { photo, frame };
    },
    async loadSynthetic(width, height, negEv, printEv) {
      const photo = JSON.parse(engine.load_synthetic_photo(width, height));
      const frame = JSON.parse(await engine.render_frame(negEv, printEv, false, true));
      return { photo, frame };
    },
    async benchDrag(iters) {
      setStatus("正在运行 2560×1600 连续拖动基准...");
      return JSON.parse(await engine.run_drag_benchmark(iters));
    },
    async benchThroughput(batch) {
      setStatus("正在运行纯 GPU 批处理吞吐基准...");
      return JSON.parse(await engine.run_gpu_throughput_benchmark(batch));
    },
    async benchRaf(frames) {
      setStatus("正在运行真实 rAF 连续拖动呈现基准...");
      const summarize = (arr) => {
        const s = [...arr].sort((a, b) => a - b);
        const n = s.length;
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
      };
      const nextRaf = () => new Promise((r) => requestAnimationFrame(r));
      const runSeq = async (varyNegative) => {
        await engine.render_frame(0.0, 0.0, false, true);
        if (varyNegative) await engine.render_frame(-1.0, 0.0, true, true);
        const intervals = [];
        const submits = [];
        let prev = await nextRaf();
        const wallStart = performance.now();
        for (let i = 0; i < frames; i++) {
          const ev = -1.0 + 2.0 * (i / frames);
          submits.push(engine.render_frame_nowait(varyNegative ? ev : 0.0, varyNegative ? 0.0 : ev, true));
          const now = await nextRaf();
          intervals.push(now - prev);
          prev = now;
        }
        const rafWallMs = performance.now() - wallStart;
        await engine.wait_gpu_idle();
        const totalWithFlushMs = performance.now() - wallStart;
        return {
          frames,
          hasWorkerRaf: false,
          rafWallMs: Number(rafWallMs.toFixed(2)),
          totalWithFlushMs: Number(totalWithFlushMs.toFixed(2)),
          achievedFps: Number(((frames * 1000) / Math.max(totalWithFlushMs, 1)).toFixed(1)),
          effectiveMsPerFrame: Number((totalWithFlushMs / frames).toFixed(3)),
          interval: summarize(intervals),
          submit: summarize(submits),
        };
      };
      engine.resize_surface(2560, 1600);
      const printDrag = await runSeq(false);
      const negativeDrag = await runSeq(true);
      await engine.render_frame(0.0, 0.0, false, true);
      return { viewport: [2560, 1600], printDrag, negativeDrag };
    },
    async bench45mp() {
      setStatus("正在运行 45 MP (8192×5464) 分块全分辨率出图...");
      const tile1536 = JSON.parse(await engine.run_45mp_export_benchmark(1536));
      const tile1024 = JSON.parse(await engine.run_45mp_export_benchmark(1024));
      engine.load_synthetic_photo(3840, 2400);
      await engine.render_frame(0.0, 0.0, false, true);
      return { tile1536, tile1024 };
    },
    async benchLut() {
      setStatus("正在测量单线程 WASM 冷建表耗时...");
      return JSON.parse(await engine.run_lut_build_benchmark(films));
    },
    async checkGolden() {
      setStatus("正在运行金样图逐像素与 QA-02 线性比对...");
      const [g256, g151] = await Promise.all([
        fetchBytes("/testdata/golden/film_256x128.png"),
        fetchBytes("/testdata/golden/film_151x75.png"),
      ]);
      const data = JSON.parse(await engine.run_golden_qa02_check(g256, g151));
      const p256 = engine.take_golden_png(0);
      const p151 = engine.take_golden_png(1);
      return { data, png256: p256 ? p256.buffer : null, png151: p151 ? p151.buffer : null };
    },
  };
}

async function boot() {
  if (!navigator.gpu) {
    const msg = "当前浏览器不支持 WebGPU（navigator.gpu 未定义）";
    setStatus("无 WebGPU", "fail");
    envLine.textContent = msg;
    window.__SPEKTRUM_W0__.error = msg;
    await postErrorReport(msg);
    return;
  }

  try {
    transport = await createWorkerTransport();
  } catch (workerErr) {
    report.workerFallbackReason = String(workerErr);
    setStatus("Worker 回退主线程...", "warn");
    try {
      transport = await createMainThreadTransport();
    } catch (mainErr) {
      const msg = `Worker 与主线程均初始化失败：Worker=${workerErr}; Main=${mainErr}`;
      setStatus("初始化失败", "fail");
      envLine.textContent = msg;
      window.__SPEKTRUM_W0__.error = msg;
      await postErrorReport(msg);
      return;
    }
  }

  report.workerMode = transport.mode;
  report.env = transport.info;
  envLine.textContent =
    `${transport.info.adapterName || "WebGPU"} (${transport.mode}) · ${transport.info.surfaceFormat} · ` +
    `colorSpace=${transport.info.surfaceColorSpace} · maxTex2D=${transport.info.maxTextureDimension2d}`;
  frameLine.textContent =
    `first: ${transport.firstFrame.renderWidth}×${transport.firstFrame.renderHeight} ${transport.firstFrame.gpuMs.toFixed(2)} ms`;
  setStatus(transport.mode === "offscreen-worker" ? "就绪 (Worker)" : "就绪 (主线程回退)", "ok");
  setControlsEnabled(true);
  updateReportView();
  window.__SPEKTRUM_W0__.ready = true;

  if (new URLSearchParams(location.search).get("autorun") === "1") {
    await runAllGateTests();
  }
}

function sendRender(interactive) {
  if (!transport) return;
  const negEv = parseFloat(negSlider.value);
  const printEv = parseFloat(printSlider.value);
  negVal.textContent = `${negEv >= 0 ? "+" : ""}${negEv.toFixed(2)} EV`;
  printVal.textContent = `${printEv >= 0 ? "+" : ""}${printEv.toFixed(2)} EV`;
  transport.render(negEv, printEv, interactive);
}

negSlider.addEventListener("input", () => sendRender(true));
negSlider.addEventListener("change", () => sendRender(false));
printSlider.addEventListener("input", () => sendRender(true));
printSlider.addEventListener("change", () => sendRender(false));

fileInput.addEventListener("change", async () => {
  const file = fileInput.files?.[0];
  if (!file || !transport) return;
  setControlsEnabled(false);
  setStatus(`解码 ${file.name}...`);
  try {
    const buf = await file.arrayBuffer();
    const res = await transport.loadPhoto(buf, parseFloat(negSlider.value), parseFloat(printSlider.value));
    frameLine.textContent =
      `photo ${res.photo.width}×${res.photo.height} (${res.photo.bits}b, ${res.photo.loadMs.toFixed(1)} ms) · ` +
      `gpu ${res.frame.gpuMs.toFixed(2)} ms`;
    setStatus("已加载照片", "ok");
  } catch (err) {
    setStatus("加载失败", "fail");
    envLine.textContent = String(err);
  } finally {
    setControlsEnabled(true);
  }
});

btnSynthetic.addEventListener("click", async () => {
  if (!transport) return;
  setControlsEnabled(false);
  setStatus("生成 3840×2400 合成图...");
  try {
    const res = await transport.loadSynthetic(3840, 2400, parseFloat(negSlider.value), parseFloat(printSlider.value));
    frameLine.textContent =
      `photo ${res.photo.width}×${res.photo.height} (${res.photo.bits}b, ${res.photo.loadMs.toFixed(1)} ms) · ` +
      `gpu ${res.frame.gpuMs.toFixed(2)} ms`;
    setStatus("就绪", "ok");
  } catch (err) {
    setStatus("生成失败", "fail");
    envLine.textContent = String(err);
  } finally {
    setControlsEnabled(true);
  }
});

async function runWrapped(fn) {
  setControlsEnabled(false);
  try {
    await fn();
  } catch (err) {
    setStatus("测试失败", "fail");
    envLine.textContent = String(err);
    window.__SPEKTRUM_W0__.error = String(err);
    await postErrorReport(String(err));
    throw err;
  } finally {
    setControlsEnabled(true);
  }
}

btnBenchDrag.addEventListener("click", () =>
  runWrapped(async () => {
    report.drag = await transport.benchDrag(120);
    updateReportView();
    setStatus("拖动基准完成", "ok");
  })
);
btnBench45mp.addEventListener("click", () =>
  runWrapped(async () => {
    report.export45mp = await transport.bench45mp();
    updateReportView();
    setStatus("45 MP 出图完成", "ok");
  })
);
btnBenchLut.addEventListener("click", () =>
  runWrapped(async () => {
    report.lutBuild = await transport.benchLut();
    updateReportView();
    setStatus("冷建表计时完成", "ok");
  })
);
btnGolden.addEventListener("click", () =>
  runWrapped(async () => {
    const res = await transport.checkGolden();
    report.golden = res.data;
    updateReportView();
    setGoldenLinks(res.png256, res.png151);
    setStatus("金样图比对完成", res.data.allPass ? "ok" : "fail");
  })
);

async function saveReport() {
  const res = await fetch("/api/report", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(report),
  });
  const json = await res.json();
  setStatus("已保存报告", "ok");
  return json;
}

btnSaveReport.addEventListener("click", () => saveReport());

async function runAllGateTests() {
  await runWrapped(async () => {
    report.lutBuild = await transport.benchLut();
    updateReportView();
    const g = await transport.checkGolden();
    report.golden = g.data;
    updateReportView();
    setGoldenLinks(g.png256, g.png151);
    report.gpuThroughput = await transport.benchThroughput(60);
    updateReportView();
    report.rafDrag = await transport.benchRaf(120);
    updateReportView();
    report.drag = await transport.benchDrag(120);
    updateReportView();
    report.export45mp = await transport.bench45mp();
    updateReportView();
    await saveReport();
    window.__SPEKTRUM_W0__.done = true;
    setStatus("全部 W0 测试完成并已保存", "ok");
  });
}

btnRunAll.addEventListener("click", runAllGateTests);
window.__SPEKTRUM_W0__.runAll = runAllGateTests;

boot();
