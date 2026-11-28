#!/usr/bin/env node
/**
 * 统一构建 Spektrum Web 端双独立 WASM 与第 4 版胶片包资源（D-42）：
 * - 锁死本机 wasm-bindgen-cli 0.2.130 + wasm-opt 133，不依赖 wasm-pack；
 * - 编译 crates/spektrum-web-render -> web/public/wasm/render/（常驻，严禁含 rawler）；
 * - 编译 crates/spektrum-web-raw    -> web/public/wasm/raw/（按需懒加载 RAW Worker）；
 * - 复制 data/films/*.toml 中 34 款第 4 版胶片包（不复制 stocks.toml）至 web/public/films/
 *   并生成 manifest.json。
 */

import { execFileSync } from 'node:child_process';
import {
  copyFileSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { brotliCompressSync, constants as zlibConstants, gzipSync } from 'node:zlib';

const __dirname = dirname(fileURLToPath(import.meta.url));
const WEB_DIR = resolve(__dirname, '..');
const ROOT_DIR = resolve(WEB_DIR, '..');
const PUBLIC_WASM_DIR = join(WEB_DIR, 'public', 'wasm');
const PUBLIC_FILMS_DIR = join(WEB_DIR, 'public', 'films');

const EXPECTED_WASM_BINDGEN = '0.2.130';
const EXPECTED_WASM_OPT = '133';

function run(cmd, args, cwd = ROOT_DIR, extraEnv = {}) {
  execFileSync(cmd, args, {
    cwd,
    stdio: 'inherit',
    env: { ...process.env, ...extraEnv },
  });
}

function capture(cmd, args) {
  return execFileSync(cmd, args, { encoding: 'utf8' }).trim();
}

function formatSize(bytes) {
  if (bytes >= 1024 * 1024) {
    return `${(bytes / (1024 * 1024)).toFixed(2)} MiB (${bytes.toLocaleString()} B)`;
  }
  return `${(bytes / 1024).toFixed(1)} KiB (${bytes.toLocaleString()} B)`;
}

function checkTools() {
  const wbVer = capture('wasm-bindgen', ['--version']);
  const woVer = capture('wasm-opt', ['--version']);
  console.log(`==> 工具链校验：${wbVer} | ${woVer}`);
  if (!wbVer.includes(EXPECTED_WASM_BINDGEN)) {
    throw new Error(`wasm-bindgen 版本不匹配：期望 ${EXPECTED_WASM_BINDGEN}，实际 ${wbVer}`);
  }
  if (!woVer.includes(EXPECTED_WASM_OPT)) {
    throw new Error(`wasm-opt 版本不匹配：期望 ${EXPECTED_WASM_OPT}，实际 ${woVer}`);
  }
}

function buildWasmPair() {
  console.log(
    '==> 编译双 WASM (spektrum-web-render + spektrum-web-raw, --profile wasm-release wasm32 +simd128)...',
  );
  const existingRustflags = process.env.RUSTFLAGS ? `${process.env.RUSTFLAGS} ` : '';
  run(
    'cargo',
    [
      'build',
      '--manifest-path',
      join(ROOT_DIR, 'Cargo.toml'),
      '-p',
      'spektrum-web-render',
      '-p',
      'spektrum-web-raw',
      '--profile',
      'wasm-release',
      '--target',
      'wasm32-unknown-unknown',
    ],
    ROOT_DIR,
    { RUSTFLAGS: `${existingRustflags}-C target-feature=+simd128` },
  );

  const targets = [
    {
      crateName: 'spektrum_web_render',
      outSubdir: 'render',
      label: '常驻渲染 WASM (spektrum-web-render)',
    },
    {
      crateName: 'spektrum_web_raw',
      outSubdir: 'raw',
      label: '懒加载 RAW WASM (spektrum-web-raw)',
    },
  ];

  const report = {};

  for (const t of targets) {
    const rawWasm = join(
      ROOT_DIR,
      'target',
      'wasm32-unknown-unknown',
      'wasm-release',
      `${t.crateName}.wasm`,
    );
    const outDir = join(PUBLIC_WASM_DIR, t.outSubdir);
    rmSync(outDir, { recursive: true, force: true });
    mkdirSync(outDir, { recursive: true });

    console.log(`==> wasm-bindgen: ${t.label}...`);
    run('wasm-bindgen', ['--target', 'web', '--no-typescript', '--out-dir', outDir, rawWasm]);

    const bgWasm = join(outDir, `${t.crateName}_bg.wasm`);
    const beforeBytes = statSync(bgWasm).size;

    console.log(`==> wasm-opt -O3: ${t.label}...`);
    const optWasm = `${bgWasm}.opt`;
    run('wasm-opt', [
      '-O3',
      '--enable-bulk-memory',
      '--enable-nontrapping-float-to-int',
      '--enable-sign-ext',
      '--enable-mutable-globals',
      '--enable-simd',
      bgWasm,
      '-o',
      optWasm,
    ]);
    rmSync(bgWasm);
    copyFileSync(optWasm, bgWasm);
    rmSync(optWasm);

    const buf = readFileSync(bgWasm);
    const afterBytes = buf.length;
    const gzipBytes = gzipSync(buf, { level: 9 }).length;
    const brotliBytes = brotliCompressSync(buf, {
      params: { [zlibConstants.BROTLI_PARAM_QUALITY]: 9 },
    }).length;

    report[t.outSubdir] = { beforeBytes, afterBytes, gzipBytes, brotliBytes };
    console.log(`    ${t.label}:`);
    console.log(`      bindgen 后: ${formatSize(beforeBytes)}`);
    console.log(`      wasm-opt:   ${formatSize(afterBytes)}`);
    console.log(`      gzip -9:    ${formatSize(gzipBytes)}`);
    console.log(`      brotli -9:  ${formatSize(brotliBytes)}`);
  }

  writeFileSync(join(PUBLIC_WASM_DIR, 'sizes.json'), `${JSON.stringify(report, null, 2)}\n`);
}

function parseTopField(tomlText, key) {
  const m = tomlText.match(new RegExp(`^${key}\\s*=\\s*"([^"]+)"`, 'm'));
  return m ? m[1] : null;
}

function parseTopInt(tomlText, key) {
  const m = tomlText.match(new RegExp(`^${key}\\s*=\\s*(\\d+)`, 'm'));
  return m ? Number(m[1]) : null;
}

function syncFilmPackages() {
  const srcDir = join(ROOT_DIR, 'data', 'films');
  rmSync(PUBLIC_FILMS_DIR, { recursive: true, force: true });
  mkdirSync(PUBLIC_FILMS_DIR, { recursive: true });

  const entries = readdirSync(srcDir)
    .filter((f) => f.endsWith('.toml') && f !== 'stocks.toml')
    .sort();

  const stocks = [];
  for (const file of entries) {
    const srcPath = join(srcDir, file);
    const text = readFileSync(srcPath, 'utf8');
    const format = parseTopInt(text, 'format');
    const id = parseTopField(text, 'id');
    const name = parseTopField(text, 'name');
    const kind = parseTopField(text, 'kind');
    const dataVersion = parseTopField(text, 'data_version');
    if (format !== 4 || !id || !name || !kind) {
      throw new Error(`胶片包 ${file} 格式异常（format=${format}, id=${id}, kind=${kind}）`);
    }
    copyFileSync(srcPath, join(PUBLIC_FILMS_DIR, file));
    stocks.push({ id, name, kind, dataVersion, file });
  }

  const manifest = {
    format: 4,
    count: stocks.length,
    defaultPair: ['kodak-portra-400', 'kodak-supra-endura'],
    stocks,
  };
  writeFileSync(join(PUBLIC_FILMS_DIR, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(`==> 已复制 ${stocks.length} 款第 4 版胶片包至 web/public/films/（已排除 stocks.toml）`);
}

checkTools();
syncFilmPackages();
buildWasmPair();
