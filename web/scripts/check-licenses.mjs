#!/usr/bin/env node
/**
 * 检查 web/node_modules 中所有已安装 npm 包的许可证（底线 3 / D-42）：
 * 仅允许宽松许可（MIT / Apache-2.0 / BSD-2-Clause / BSD-3-Clause / ISC / Zlib / 0BSD / CC0-1.0 / Unlicense / BlueOak-1.0.0）。
 */

import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const NODE_MODULES = resolve(__dirname, '..', 'node_modules', '.pnpm');

const ALLOWED = new Set([
  'MIT',
  'Apache-2.0',
  'BSD-2-Clause',
  'BSD-3-Clause',
  'ISC',
  'Zlib',
  '0BSD',
  'CC0-1.0',
  'Unlicense',
  'BlueOak-1.0.0',
  'Python-2.0',
]);

function isAllowedExpression(expr) {
  if (!expr || typeof expr !== 'string') return false;
  const cleaned = expr.replace(/[()]/g, '').trim();
  // OR 表达式满足任一宽松许可即可
  const orParts = cleaned.split(/\s+OR\s+/i);
  return orParts.some((part) => {
    const andParts = part.split(/\s+AND\s+/i).map((s) => s.trim());
    return andParts.every((tok) => ALLOWED.has(tok));
  });
}

function scanNodeModulesDir(nmDir, found) {
  if (!existsSync(nmDir)) return;
  for (const entry of readdirSync(nmDir)) {
    if (entry.startsWith('.')) continue;
    const full = join(nmDir, entry);
    let st;
    try {
      st = statSync(full);
    } catch {
      continue;
    }
    if (!st.isDirectory()) continue;
    if (entry.startsWith('@')) {
      for (const sub of readdirSync(full)) {
        const pkgPath = join(full, sub, 'package.json');
        if (existsSync(pkgPath)) {
          const pkg = JSON.parse(readFileSync(pkgPath, 'utf8'));
          found.set(`${pkg.name}@${pkg.version}`, pkg.license ?? pkg.licenses);
        }
      }
    } else {
      const pkgPath = join(full, 'package.json');
      if (existsSync(pkgPath)) {
        const pkg = JSON.parse(readFileSync(pkgPath, 'utf8'));
        found.set(`${pkg.name}@${pkg.version}`, pkg.license ?? pkg.licenses);
      }
    }
  }
}

const found = new Map();
if (existsSync(NODE_MODULES)) {
  for (const storeEntry of readdirSync(NODE_MODULES)) {
    const nm = join(NODE_MODULES, storeEntry, 'node_modules');
    scanNodeModulesDir(nm, found);
  }
} else {
  scanNodeModulesDir(resolve(__dirname, '..', 'node_modules'), found);
}

const violations = [];
for (const [id, lic] of found.entries()) {
  const expr = typeof lic === 'string' ? lic : Array.isArray(lic) ? lic.map((x) => x.type || x).join(' OR ') : String(lic || '');
  if (!isAllowedExpression(expr)) {
    violations.push({ id, license: expr });
  }
}

console.log(`已扫描 ${found.size} 个 npm 依赖包。`);
if (violations.length > 0) {
  console.error('发现非宽松许可依赖：');
  for (const v of violations) {
    console.error(`  - ${v.id}: ${v.license}`);
  }
  process.exit(1);
}
console.log('npm 依赖许可证检查全部通过（100% 宽松许可）。');
