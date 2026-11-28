import { useCallback, useEffect, useRef, useState } from 'react';
import { SpektrumEngine } from './engine/transport';
import type {
  EditState,
  EngineInfo,
  ExportFormat,
  ExportProgress,
  ExportSpace,
  HistogramData,
  HistorySnapshot,
  ParamSpec,
  ParamSpecs,
  PhotoMeta,
  RawWorkerStatus,
  RenderFrameMetrics,
  StockGallery,
  ThumbnailResult,
  ZoomMode,
} from './engine/types';

function HistogramCanvas({ data }: { data: HistogramData | null }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const w = canvas.width;
    const h = canvas.height;
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = '#141414';
    ctx.fillRect(0, 0, w, h);
    if (!data) return;

    const drawCurve = (bins: number[], fill: string, stroke: string) => {
      ctx.beginPath();
      ctx.moveTo(0, h);
      const n = bins.length;
      for (let i = 0; i < n; i++) {
        const x = (i / (n - 1)) * w;
        const y = h - Math.min(1, Math.max(0, bins[i])) * (h - 4);
        ctx.lineTo(x, y);
      }
      ctx.lineTo(w, h);
      ctx.closePath();
      ctx.fillStyle = fill;
      ctx.fill();
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 1;
      ctx.stroke();
    };

    ctx.globalCompositeOperation = 'lighter';
    drawCurve(data.r, 'rgba(220,70,70,0.35)', 'rgba(235,90,90,0.85)');
    drawCurve(data.g, 'rgba(70,210,90,0.35)', 'rgba(90,230,110,0.85)');
    drawCurve(data.b, 'rgba(70,130,240,0.35)', 'rgba(95,155,250,0.85)');
    ctx.globalCompositeOperation = 'source-over';
    drawCurve(data.luma, 'rgba(255,255,255,0.12)', 'rgba(230,230,230,0.65)');
  }, [data]);

  return (
    <div className="relative rounded border border-neutral-800 bg-neutral-950 p-1.5">
      <canvas ref={ref} width={256} height={72} className="h-[72px] w-full block rounded-sm" />
      {data && (
        <div className="mt-1 flex justify-between text-[10px] text-neutral-400 font-mono-nums">
          <span className={data.shadowClip ? 'text-amber-400' : ''}>
            暗部溢出：{data.shadowClip ? '是' : '否'}
          </span>
          <span className={data.highlightClip ? 'text-rose-400' : ''}>
            高光溢出：{data.highlightClip ? '是' : '否'}
          </span>
        </div>
      )}
    </div>
  );
}

function ParamRow({
  label,
  spec,
  value,
  disabled,
  onPreview,
  onCommit,
}: {
  label: string;
  spec: ParamSpec;
  value: number;
  disabled: boolean;
  onPreview: (v: number) => void;
  onCommit: (v: number) => void;
}) {
  const formatted =
    spec.style === 'grade'
      ? value <= -1
        ? '00'
        : Number.isInteger(value)
          ? value.toFixed(0)
          : value.toFixed(1)
      : spec.signed && value > 0
        ? `+${value.toFixed(spec.decimals)}`
        : value.toFixed(spec.decimals);

  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between text-xs">
        <span className="text-neutral-300">{label}</span>
        <span className="font-mono text-[11px] text-neutral-400 font-mono-nums">{formatted}</span>
      </div>
      <input
        type="range"
        min={spec.min}
        max={spec.max}
        step={spec.step}
        value={value}
        disabled={disabled}
        onChange={(e) => onPreview(Number(e.target.value))}
        onPointerUp={(e) => onCommit(Number((e.target as HTMLInputElement).value))}
        onKeyUp={(e) => onCommit(Number((e.target as HTMLInputElement).value))}
        className="w-full accent-neutral-300 cursor-pointer disabled:opacity-40"
      />
    </div>
  );
}

export function App() {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const engineRef = useRef<SpektrumEngine | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const [initError, setInitError] = useState<string | null>(null);
  const [info, setInfo] = useState<EngineInfo | null>(null);
  const [specs, setSpecs] = useState<ParamSpecs | null>(null);
  const [gallery, setGallery] = useState<StockGallery | null>(null);
  const [history, setHistory] = useState<HistorySnapshot | null>(null);
  const [liveState, setLiveState] = useState<EditState | null>(null);

  const [photoMeta, setPhotoMeta] = useState<PhotoMeta | null>(null);
  const [photoName, setPhotoName] = useState<string>('');
  const [fileQueue, setFileQueue] = useState<File[]>([]);
  const [embeddedMs, setEmbeddedMs] = useState<number | null>(null);
  const [rawDecodeMs, setRawDecodeMs] = useState<number | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  const [isOpening, setIsOpening] = useState(false);

  const [rawStatus, setRawStatus] = useState<RawWorkerStatus>({
    state: 'unloaded',
    wasmLoadedEver: false,
    terminateCount: 0,
    crashRecoverCount: 0,
    lastDecodeMs: null,
    lastError: null,
  });
  const [histogram, setHistogram] = useState<HistogramData | null>(null);
  const [lastFrame, setLastFrame] = useState<RenderFrameMetrics | null>(null);

  const [zoomMode, setZoomMode] = useState<ZoomMode>('fit');
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [compareOriginal, setCompareOriginal] = useState(false);
  const draggingPanRef = useRef<{ startX: number; startY: number; origX: number; origY: number } | null>(null);

  const [exportFormat, setExportFormat] = useState<ExportFormat>('jpeg8');
  const [exportSpace, setExportSpace] = useState<ExportSpace>('display_p3');
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [isExporting, setIsExporting] = useState(false);

  const [thumbs, setThumbs] = useState<Map<number, string>>(new Map());
  const [isRenderingThumbs, setIsRenderingThumbs] = useState(false);
  const [logs, setLogs] = useState<string[]>([]);

  const pushLog = useCallback((line: string) => {
    const ts = new Date().toLocaleTimeString('zh-CN', { hour12: false });
    setLogs((prev) => [`[${ts}] ${line}`, ...prev].slice(0, 80));
  }, []);

  useEffect(() => {
    let cancelled = false;
    const container = stageRef.current;
    if (!container) return;

    const dpr = window.devicePixelRatio || 1;
    const rect = container.getBoundingClientRect();
    const initW = Math.max(320, Math.round(rect.width * dpr));
    const initH = Math.max(240, Math.round(rect.height * dpr));

    SpektrumEngine.create(container, initW, initH)
      .then(({ engine }) => {
        if (cancelled) {
          engine.dispose();
          return;
        }
        engineRef.current = engine;
        setInfo(engine.info);
        setSpecs(engine.paramSpecs);
        setGallery(engine.gallery);
        setHistory(engine.history);
        setLiveState(engine.history.state);
        engine.transport.onHistogram((h) => setHistogram(h));
        engine.transport.onFrame((m) => setLastFrame(m));
        engine.onRawWorkerStatus((s) => setRawStatus(s));
        pushLog(
          `引擎就绪：${engine.info.backendMode} · ${engine.info.surfaceColorSpace} · maxTex ${engine.info.maxTextureDimension2d} · 首屏已载 ${engine.info.loadedStockCount} 卷（零 RAW WASM）`,
        );

        const ro = new ResizeObserver((entries) => {
          const entry = entries[0];
          if (!entry || !engineRef.current) return;
          const curDpr = window.devicePixelRatio || 1;
          const w = Math.max(1, Math.round(entry.contentRect.width * curDpr));
          const h = Math.max(1, Math.round(entry.contentRect.height * curDpr));
          engineRef.current.transport.resize(w, h);
        });
        ro.observe(container);
      })
      .catch((err) => {
        if (!cancelled) {
          setInitError(err instanceof Error ? err.message : String(err));
        }
      });

    return () => {
      cancelled = true;
      engineRef.current?.dispose();
      engineRef.current = null;
    };
  }, [pushLog]);

  const handleOpenFile = useCallback(
    async (file: File) => {
      const eng = engineRef.current;
      if (!eng) return;
      setIsOpening(true);
      setOpenError(null);
      setPhotoName(file.name);
      setEmbeddedMs(null);
      setRawDecodeMs(null);
      setZoomMode('fit');
      setPan({ x: 0, y: 0 });
      eng.transport.setViewport('fit', 0, 0, false, 'settled');

      try {
        const res = await eng.openFile(file, {
          autoExpose: true,
          onEmbeddedPreview: (meta, ms) => {
            setPhotoMeta(meta);
            setEmbeddedMs(ms);
          },
          onLog: pushLog,
        });
        if (res.cancelled) {
          pushLog(`已取消旧图解码：${file.name}`);
          return;
        }
        setPhotoMeta(res.meta);
        setEmbeddedMs(res.embeddedPreviewMs);
        setRawDecodeMs(res.rawDecodeMs);
        if (res.autoExposureEv !== null) {
          const base = liveState ?? eng.history.state;
          const next: EditState = {
            ...base,
            film: { ...base.film, exposure: res.autoExposureEv },
          };
          const snap = await eng.transport.commitState(next);
          eng.history = snap;
          setHistory(snap);
          setLiveState(snap.state);
          pushLog(`入片自动测光：${res.autoExposureEv >= 0 ? '+' : ''}${res.autoExposureEv.toFixed(2)} EV`);
        }
        pushLog(
          `照片就绪：${file.name} (${res.meta.width}×${res.meta.height}, ${res.meta.pixelFormat}, ${res.meta.colorSource}, GPU 上传 ${res.meta.uploadMs.toFixed(1)} ms)`,
        );
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setOpenError(`${file.name}：${msg}`);
        pushLog(`打开失败 (${file.name})：${msg}`);
      } finally {
        setIsOpening(false);
      }
    },
    [liveState, pushLog],
  );

  const updatePreview = (next: EditState) => {
    setLiveState(next);
    engineRef.current?.transport.previewState(next);
  };

  const commitChange = async (next: EditState) => {
    const eng = engineRef.current;
    if (!eng) return;
    setLiveState(next);
    const snap = await eng.transport.commitState(next);
    setHistory(snap);
    setLiveState(snap.state);
  };

  const handleLoadAllStocks = async () => {
    const eng = engineRef.current;
    if (!eng) return;
    const t0 = performance.now();
    const g = await eng.loadAllStocks();
    setGallery(g);
    setInfo({ ...eng.info });
    pushLog(
      `动态注入全部 ${eng.info.loadedStockCount} 款第 4 版胶片包（共 ${g.total_tiles} 槽位），耗时 ${(performance.now() - t0).toFixed(1)} ms`,
    );
  };

  const handleStockChange = async (stockId: string) => {
    const eng = engineRef.current;
    if (!eng || !liveState) return;
    await eng.ensureStocksLoaded([stockId]);
    setGallery(eng.gallery);
    const recPaper = await eng.transport.getRecommendedPaper(stockId);
    if (!history?.paperLocked) {
      await eng.ensureStocksLoaded([recPaper]);
    }
    const next: EditState = {
      ...liveState,
      film: { ...liveState.film, stock: stockId },
      print: history?.paperLocked ? liveState.print : { ...liveState.print, paper: recPaper },
    };
    await commitChange(next);
    pushLog(`切换胶片：${stockId}（印放介质：${next.print.paper}）`);
  };

  const handlePaperChange = async (paperId: string) => {
    const eng = engineRef.current;
    if (!eng || !liveState) return;
    await eng.ensureStocksLoaded([paperId]);
    eng.transport.setPaperLocked(true);
    const next: EditState = {
      ...liveState,
      print: { ...liveState.print, paper: paperId },
    };
    await commitChange(next);
    pushLog(`切换并锁定相纸：${paperId}`);
  };

  const handleAutoExposure = async () => {
    const eng = engineRef.current;
    if (!eng || !liveState) return;
    const ev = await eng.transport.computeAutoExposure();
    await commitChange({ ...liveState, film: { ...liveState.film, exposure: ev } });
    pushLog(`手动自动测光：${ev >= 0 ? '+' : ''}${ev.toFixed(2)} EV`);
  };

  const handleToggleZoom = () => {
    const eng = engineRef.current;
    if (!eng) return;
    const nextZoom: ZoomMode = zoomMode === 'fit' ? 'actual' : 'fit';
    setZoomMode(nextZoom);
    setPan({ x: 0, y: 0 });
    eng.transport.setViewport(nextZoom, 0, 0, compareOriginal, 'settled');
  };

  const handleCompareOriginal = (active: boolean) => {
    setCompareOriginal(active);
    engineRef.current?.transport.setViewport(zoomMode, pan.x, pan.y, active, 'settled');
  };

  const handleRenderThumbnails = async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    setIsRenderingThumbs(true);
    const map = new Map<number, string>();
    const t0 = performance.now();
    let count = 0;
    try {
      await eng.transport.renderThumbnails(160, Boolean(history?.paperLocked), (f: ThumbnailResult) => {
        const c = document.createElement('canvas');
        c.width = f.width;
        c.height = f.height;
        const cctx = c.getContext('2d');
        if (cctx) {
          cctx.putImageData(
            new ImageData(new Uint8ClampedArray(f.rgba), f.width, f.height),
            0,
            0,
          );
          map.set(f.index, c.toDataURL('image/jpeg', 0.85));
          count++;
          if (count % 4 === 0 || count === 1) {
            setThumbs(new Map(map));
          }
        }
      });
      setThumbs(new Map(map));
      pushLog(`批量缩略图渲染完成：${count} 张（关颗粒），耗时 ${(performance.now() - t0).toFixed(1)} ms`);
    } finally {
      setIsRenderingThumbs(false);
    }
  };

  const handleExport = async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    const effectiveSpace: ExportSpace =
      exportFormat === 'jpeg8' && exportSpace === 'adobe_rgb' ? 'display_p3' : exportSpace;
    setIsExporting(true);
    setExportProgress({ completedTiles: 0, totalTiles: 1 });
    const t0 = performance.now();
    try {
      const bytes = await eng.transport.exportPhoto(exportFormat, effectiveSpace, 1024, (p) => {
        setExportProgress(p);
      });
      if (!bytes) {
        pushLog('导出已取消');
        return;
      }
      const ext = exportFormat === 'jpeg8' ? 'jpg' : 'tif';
      const mime = exportFormat === 'jpeg8' ? 'image/jpeg' : 'image/tiff';
      const blob = new Blob([new Uint8Array(bytes)], { type: mime });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      const stem = (photoName || 'spektrum').replace(/\.[^.]+$/, '');
      a.href = url;
      a.download = `${stem}-spektrum.${ext}`;
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
      pushLog(
        `导出成功：${a.download}（${(bytes.byteLength / 1048576).toFixed(2)} MiB，${effectiveSpace}，耗时 ${(performance.now() - t0).toFixed(0)} ms）`,
      );
    } catch (err) {
      pushLog(`导出失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setIsExporting(false);
      setExportProgress(null);
    }
  };

  const handleExportToml = async () => {
    const eng = engineRef.current;
    if (!eng) return;
    const toml = await eng.transport.exportToml();
    await navigator.clipboard?.writeText(toml).catch(() => {});
    pushLog(`已生成第 8 版 .spektrum TOML（${toml.length} 字符，已尝试复制剪贴板）`);
  };

  const allFilms = gallery
    ? [
        ...gallery.negative_groups.flatMap(([, list]) => list),
        ...gallery.reversal_groups.flatMap(([, list]) => list),
        ...gallery.bw_negative_groups.flatMap(([, list]) => list),
      ]
    : [];
  const allPapers = gallery
    ? [...gallery.print_tiles, ...gallery.direct_scan_tiles, ...gallery.bw_paper_tiles]
    : [];

  return (
    <div
      className="flex h-screen w-screen flex-col overflow-hidden bg-[#181818] text-neutral-200"
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        const files = Array.from(e.dataTransfer.files ?? []);
        if (files.length > 0) {
          setFileQueue((prev) => {
            const existing = new Set(prev.map((f) => `${f.name}:${f.size}`));
            return [...prev, ...files.filter((f) => !existing.has(`${f.name}:${f.size}`))];
          });
          void handleOpenFile(files[0]);
        }
      }}
    >
      {/* 顶栏（W1 验证壳） */}
      <header className="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-neutral-800 bg-neutral-900/90 px-3 text-xs whitespace-nowrap overflow-x-auto">
        <div className="flex items-center gap-2">
          <span className="font-semibold tracking-tight text-white">Spektrum Web · W1</span>
          <input
            ref={fileInputRef}
            type="file"
            multiple
            className="hidden"
            accept=".jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,.cr3,.nef,.nrw,.arw,.rw2,.orf,.ori,.pef,.raf"
            onChange={(e) => {
              const files = Array.from(e.target.files ?? []);
              if (files.length > 0) {
                setFileQueue((prev) => {
                  const existing = new Set(prev.map((f) => `${f.name}:${f.size}`));
                  return [...prev, ...files.filter((f) => !existing.has(`${f.name}:${f.size}`))];
                });
                void handleOpenFile(files[0]);
              }
              e.target.value = '';
            }}
          />
          <button
            onClick={() => fileInputRef.current?.click()}
            className="rounded bg-neutral-100 px-2.5 py-1 font-medium text-neutral-900 hover:bg-white cursor-pointer"
          >
            打开照片 / RAW
          </button>
          <button
            onClick={handleLoadAllStocks}
            disabled={!info}
            className="rounded border border-neutral-700 bg-neutral-800 px-2 py-1 text-neutral-200 hover:bg-neutral-700 disabled:opacity-40 cursor-pointer"
          >
            载入全量 34 卷（当前 {info?.loadedStockCount ?? 0}）
          </button>
          <button
            onClick={handleToggleZoom}
            disabled={!photoMeta}
            className="rounded border border-neutral-700 bg-neutral-800 px-2 py-1 hover:bg-neutral-700 disabled:opacity-40 cursor-pointer"
          >
            缩放：{zoomMode === 'fit' ? '适应' : '100%'}
          </button>
          <button
            disabled={!photoMeta}
            onPointerDown={() => handleCompareOriginal(true)}
            onPointerUp={() => handleCompareOriginal(false)}
            onPointerLeave={() => compareOriginal && handleCompareOriginal(false)}
            className="rounded border border-neutral-700 bg-neutral-800 px-2 py-1 hover:bg-neutral-700 disabled:opacity-40 cursor-pointer"
          >
            按住原图对比
          </button>
        </div>

        <div className="flex items-center gap-2 font-mono text-[11px] text-neutral-400">
          {info && (
            <span className="rounded bg-neutral-800 px-2 py-0.5 text-neutral-300">
              {info.backendMode} · {info.surfaceColorSpace} · maxTex {info.maxTextureDimension2d}
            </span>
          )}
          <span
            className={`rounded px-2 py-0.5 ${
              rawStatus.state === 'decoding'
                ? 'bg-amber-900/60 text-amber-200'
                : rawStatus.state === 'error'
                  ? 'bg-rose-900/60 text-rose-200'
                  : 'bg-neutral-800 text-neutral-300'
            }`}
          >
            RAW Worker: {rawStatus.state} (销毁 {rawStatus.terminateCount} 次
            {rawStatus.wasmLoadedEver ? ' · 已拉取过' : ' · 零下载'})
          </span>
          <button
            onClick={() => engineRef.current?.rawManager.terminateNow('manual-btn')}
            className="rounded border border-neutral-700 px-2 py-0.5 hover:bg-neutral-800 cursor-pointer"
          >
            立即销毁 RAW Worker
          </button>
          <button
            onClick={() => {
              engineRef.current?.transport.releaseCaches();
              pushLog('已调用 release_caches() 释放 GPU 中间纹理与颗粒缓存');
            }}
            className="rounded border border-neutral-700 px-2 py-0.5 hover:bg-neutral-800 cursor-pointer"
          >
            释放缓存
          </button>
        </div>
      </header>

      {/* 主体：左暗房画布 + 右验证控制栏 */}
      <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
        <main className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[#2e2e2e]">
          {initError && (
            <div className="m-6 shrink-0 rounded border border-rose-700 bg-rose-950/60 p-4 text-sm text-rose-200">
              WebGPU 初始化失败：{initError}
            </div>
          )}
          {openError && (
            <div className="z-20 flex shrink-0 items-center justify-between gap-2 border-b border-rose-800/80 bg-rose-950/90 px-3 py-1.5 text-xs text-rose-100">
              <span className="truncate">
                {photoMeta?.isEmbeddedPreview
                  ? `16-bit RAW 解码失败（当前仅显示 8-bit 内嵌预览，已禁止导出）— ${openError}`
                  : `打开失败 — ${openError}`}
              </span>
              <button
                onClick={() => setOpenError(null)}
                className="shrink-0 rounded border border-rose-700 px-1.5 py-0.5 text-[11px] text-rose-200 hover:bg-rose-900 cursor-pointer"
              >
                关闭
              </button>
            </div>
          )}

          {/* 主画布视口：独立 min-h-0 flex-1 容器，绝不把底部样本条顶出视口 */}
          <div className="relative min-h-0 w-full flex-1 overflow-hidden">
            <div
              ref={stageRef}
              className={`relative h-full w-full ${zoomMode === 'actual' ? 'cursor-grab active:cursor-grabbing' : ''}`}
              onPointerDown={(e) => {
                if (zoomMode !== 'actual') return;
                (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
                draggingPanRef.current = {
                  startX: e.clientX,
                  startY: e.clientY,
                  origX: pan.x,
                  origY: pan.y,
                };
              }}
              onPointerMove={(e) => {
                const d = draggingPanRef.current;
                if (!d || zoomMode !== 'actual') return;
                const dpr = window.devicePixelRatio || 1;
                const nx = d.origX + (e.clientX - d.startX) * dpr;
                const ny = d.origY + (e.clientY - d.startY) * dpr;
                setPan({ x: nx, y: ny });
                engineRef.current?.transport.setViewport('actual', nx, ny, compareOriginal, 'interactive');
              }}
              onPointerUp={() => {
                if (!draggingPanRef.current) return;
                draggingPanRef.current = null;
                engineRef.current?.transport.setViewport('actual', pan.x, pan.y, compareOriginal, 'settled');
              }}
            />

            {/* 左下状态浮标（内嵌预览/解码进度/解码失败状态区分） */}
            {(isOpening || photoMeta?.isEmbeddedPreview) && (
              <div
                className={`pointer-events-none absolute bottom-4 left-4 rounded-full px-3 py-1 text-xs backdrop-blur ${
                  openError && photoMeta?.isEmbeddedPreview
                    ? 'bg-rose-950/85 text-rose-100 border border-rose-700/70'
                    : 'bg-black/70 text-neutral-200'
                }`}
              >
                {openError && photoMeta?.isEmbeddedPreview
                  ? '16-bit RAW 解码失败，当前仅显示内嵌预览'
                  : photoMeta?.isEmbeddedPreview
                    ? `内嵌预览已先显（${embeddedMs?.toFixed(1) ?? '?'} ms），后台 16-bit RAW 解码中…`
                    : '正在打开照片…'}
              </div>
            )}
            {!photoMeta && !initError && (
              <div className="pointer-events-none absolute inset-0 flex items-center justify-center px-6 text-center text-sm text-neutral-400">
                拖入任意 JPEG / PNG / 16-bit TIFF / DNG / CR2 / CR3 / NEF / ARW / RW2 / ORF / PEF 开始 W1 验证（支持多选快速切换测取消与内存回收）
              </div>
            )}
          </div>

          {/* 多图快速切换条（固定贴底且独立横向滚动，绝不被长文件名撑破） */}
          {fileQueue.length > 0 && (
            <div className="flex h-10 w-full shrink-0 items-center gap-1.5 overflow-x-auto border-t border-neutral-800 bg-neutral-900/95 px-2.5 text-[11px]">
              <span className="shrink-0 text-neutral-500">已选样本 ({fileQueue.length}):</span>
              <button
                onClick={() => setFileQueue([])}
                className="shrink-0 rounded border border-neutral-700 px-1.5 py-0.5 text-[10px] text-neutral-400 hover:bg-neutral-800 hover:text-neutral-200 cursor-pointer"
              >
                清空
              </button>
              {fileQueue.map((f) => {
                const active = f.name === photoName;
                return (
                  <button
                    key={`${f.name}:${f.size}`}
                    onClick={() => void handleOpenFile(f)}
                    className={`shrink-0 rounded px-2 py-0.5 font-mono cursor-pointer ${
                      active
                        ? 'bg-neutral-100 text-neutral-900 font-semibold'
                        : 'bg-neutral-800 text-neutral-300 hover:bg-neutral-700'
                    }`}
                  >
                    {f.name} ({(f.size / 1048576).toFixed(1)}M)
                  </button>
                );
              })}
            </div>
          )}
        </main>

        {/* 右侧 W1 调试验证栏 */}
        <aside className="flex w-[340px] shrink-0 flex-col gap-3 overflow-y-auto border-l border-neutral-800 bg-neutral-900 p-3 text-xs">
          {/* 照片元信息与耗时 */}
          <section className="rounded border border-neutral-800 bg-neutral-950/60 p-2.5">
            <div className="mb-1.5 font-semibold text-neutral-300">照片与 W1 链路遥测</div>
            {photoMeta ? (
              <div className="space-y-1 font-mono text-[11px] text-neutral-400 font-mono-nums">
                <div className="truncate text-neutral-200">{photoName}</div>
                <div>
                  {photoMeta.width}×{photoMeta.height} · {photoMeta.pixelFormat} ·{' '}
                  {photoMeta.isEmbeddedPreview ? '内嵌预览' : photoMeta.colorSource}
                </div>
                {photoMeta.cameraName && <div>机身：{photoMeta.cameraName}</div>}
                {photoMeta.shootingSummary && <div>EXIF：{photoMeta.shootingSummary}</div>}
                <div>
                  内嵌预览：{embeddedMs !== null ? `${embeddedMs.toFixed(1)} ms` : '—'} | RAW 解码：
                  {rawDecodeMs !== null ? `${rawDecodeMs.toFixed(0)} ms` : '—'}
                </div>
                <div>
                  GPU 上传：{photoMeta.uploadMs.toFixed(1)} ms | 帧提交：
                  {lastFrame?.submitMs !== undefined ? `${lastFrame.submitMs.toFixed(2)} ms` : '—'}
                </div>
                {photoMeta.recoveredPixels > 0 && (
                  <div>高光恢复像素：{photoMeta.recoveredPixels.toLocaleString()}</div>
                )}
              </div>
            ) : (
              <div className="text-neutral-500">未打开照片</div>
            )}
          </section>

          {/* 实时 GPU 直方图 */}
          <section>
            <div className="mb-1 font-semibold text-neutral-300">实时 GpuHistogram (1,040 B)</div>
            <HistogramCanvas data={histogram} />
          </section>

          {/* 胶片与相纸 */}
          {liveState && gallery && (
            <section className="space-y-2 rounded border border-neutral-800 bg-neutral-950/60 p-2.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-neutral-300">胶片与相纸（StockGallery）</span>
                <button
                  onClick={handleRenderThumbnails}
                  disabled={!photoMeta || isRenderingThumbs}
                  className="rounded border border-neutral-700 px-1.5 py-0.5 text-[11px] hover:bg-neutral-800 disabled:opacity-40 cursor-pointer"
                >
                  {isRenderingThumbs ? '渲染中…' : `测缩略图 (${gallery.total_tiles})`}
                </button>
              </div>
              <label className="block">
                <span className="text-[11px] text-neutral-400">胶片</span>
                <select
                  value={liveState.film.stock}
                  onChange={(e) => void handleStockChange(e.target.value)}
                  className="mt-0.5 w-full rounded border border-neutral-700 bg-neutral-800 px-2 py-1 text-xs"
                >
                  {allFilms.map((t) => (
                    <option key={t.id} value={t.id}>
                      [{t.brand}] {t.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block">
                <span className="text-[11px] text-neutral-400">相纸 / 直扫</span>
                <select
                  value={liveState.print.paper}
                  onChange={(e) => void handlePaperChange(e.target.value)}
                  className="mt-0.5 w-full rounded border border-neutral-700 bg-neutral-800 px-2 py-1 text-xs"
                >
                  {allPapers.map((t) => (
                    <option key={t.id} value={t.id}>
                      [{t.brand}] {t.name}
                    </option>
                  ))}
                </select>
              </label>
              {thumbs.size > 0 && (
                <div className="grid grid-cols-4 gap-1 pt-1 max-h-36 overflow-y-auto">
                  {Array.from(thumbs.entries()).map(([idx, src]) => (
                    <img
                      key={idx}
                      src={src}
                      alt={`tile-${idx}`}
                      className="h-10 w-full rounded-sm object-cover"
                    />
                  ))}
                </div>
              )}
            </section>
          )}

          {/* 核心参数与历史 */}
          {liveState && specs && (
            <section className="space-y-2 rounded border border-neutral-800 bg-neutral-950/60 p-2.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-neutral-300">参数（ParamSpec）</span>
                <div className="flex gap-1">
                  <button
                    onClick={handleAutoExposure}
                    disabled={!photoMeta}
                    className="rounded border border-neutral-700 px-1.5 py-0.5 text-[11px] hover:bg-neutral-800 disabled:opacity-40 cursor-pointer"
                  >
                    自动测光
                  </button>
                  <button
                    disabled={!history?.canUndo}
                    onClick={async () => {
                      const s = await engineRef.current?.transport.undo();
                      if (s) {
                        setHistory(s);
                        setLiveState(s.state);
                      }
                    }}
                    className="rounded border border-neutral-700 px-1.5 py-0.5 text-[11px] disabled:opacity-30 cursor-pointer"
                  >
                    撤销
                  </button>
                  <button
                    disabled={!history?.canRedo}
                    onClick={async () => {
                      const s = await engineRef.current?.transport.redo();
                      if (s) {
                        setHistory(s);
                        setLiveState(s.state);
                      }
                    }}
                    className="rounded border border-neutral-700 px-1.5 py-0.5 text-[11px] disabled:opacity-30 cursor-pointer"
                  >
                    重做
                  </button>
                  <button
                    onClick={handleExportToml}
                    className="rounded border border-neutral-700 px-1.5 py-0.5 text-[11px] hover:bg-neutral-800 cursor-pointer"
                  >
                    TOML
                  </button>
                </div>
              </div>
              <ParamRow
                label="负片曝光 (EV)"
                spec={specs.negativeExposure}
                value={liveState.film.exposure}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, film: { ...liveState.film, exposure: v } })}
                onCommit={(v) => void commitChange({ ...liveState, film: { ...liveState.film, exposure: v } })}
              />
              <ParamRow
                label="印放曝光 (EV)"
                spec={specs.printExposure}
                value={liveState.print.exposure}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, print: { ...liveState.print, exposure: v } })}
                onCommit={(v) => void commitChange({ ...liveState, print: { ...liveState.print, exposure: v } })}
              />
              <ParamRow
                label="青滤色 (CC)"
                spec={specs.filter}
                value={liveState.print.cyan}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, print: { ...liveState.print, cyan: v } })}
                onCommit={(v) => void commitChange({ ...liveState, print: { ...liveState.print, cyan: v } })}
              />
              <ParamRow
                label="品滤色 (CC)"
                spec={specs.filter}
                value={liveState.print.magenta}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, print: { ...liveState.print, magenta: v } })}
                onCommit={(v) => void commitChange({ ...liveState, print: { ...liveState.print, magenta: v } })}
              />
              <ParamRow
                label="黄滤色 (CC)"
                spec={specs.filter}
                value={liveState.print.yellow}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, print: { ...liveState.print, yellow: v } })}
                onCommit={(v) => void commitChange({ ...liveState, print: { ...liveState.print, yellow: v } })}
              />
              <ParamRow
                label="物理颗粒"
                spec={specs.effect}
                value={liveState.film.grain}
                disabled={!photoMeta}
                onPreview={(v) => updatePreview({ ...liveState, film: { ...liveState.film, grain: v } })}
                onCommit={(v) => void commitChange({ ...liveState, film: { ...liveState.film, grain: v } })}
              />
            </section>
          )}

          {/* 分块异步导出 */}
          <section className="space-y-2 rounded border border-neutral-800 bg-neutral-950/60 p-2.5">
            <div className="font-semibold text-neutral-300">分块异步导出（ICC.1:2022 + EXIF）</div>
            <div className="flex gap-2">
              <select
                value={exportFormat}
                onChange={(e) => {
                  const fmt = e.target.value as ExportFormat;
                  setExportFormat(fmt);
                  if (fmt === 'jpeg8' && exportSpace === 'adobe_rgb') setExportSpace('display_p3');
                }}
                className="flex-1 rounded border border-neutral-700 bg-neutral-800 px-2 py-1 text-xs"
              >
                <option value="jpeg8">JPEG 8-bit (Q95)</option>
                <option value="tiff16">TIFF 16-bit 无损</option>
              </select>
              <select
                value={exportSpace}
                onChange={(e) => setExportSpace(e.target.value as ExportSpace)}
                className="flex-1 rounded border border-neutral-700 bg-neutral-800 px-2 py-1 text-xs"
              >
                <option value="srgb">sRGB</option>
                <option value="display_p3">Display P3</option>
                {exportFormat === 'tiff16' && <option value="adobe_rgb">Adobe RGB</option>}
              </select>
            </div>
            <div className="flex gap-2">
              <button
                onClick={handleExport}
                disabled={!photoMeta || isExporting || photoMeta.isEmbeddedPreview}
                className="flex-1 rounded bg-neutral-100 py-1 font-medium text-neutral-900 hover:bg-white disabled:opacity-40 cursor-pointer"
              >
                {isExporting && exportProgress
                  ? `导出中 ${exportProgress.completedTiles}/${exportProgress.totalTiles} 块…`
                  : '开始导出'}
              </button>
              {isExporting && (
                <button
                  onClick={() => engineRef.current?.transport.cancelExport()}
                  className="rounded border border-rose-700 px-2 py-1 text-rose-300 hover:bg-rose-950 cursor-pointer"
                >
                  取消
                </button>
              )}
            </div>
          </section>

          {/* 诊断日志 */}
          <section className="flex-1 rounded border border-neutral-800 bg-neutral-950 p-2 font-mono text-[10px] text-neutral-400">
            <div className="mb-1 text-neutral-300">W1 诊断日志</div>
            <div className="max-h-40 space-y-0.5 overflow-y-auto">
              {logs.map((line, i) => (
                <div key={i} className="break-all">
                  {line}
                </div>
              ))}
            </div>
          </section>
        </aside>
      </div>
    </div>
  );
}
