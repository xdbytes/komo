#!/usr/bin/env python3
"""把 USGS splib07a 和 NIST 皮肤反射率整理成光谱重建统计校正的训练集（380–780 nm，每 5 nm，81 点）。

胶片模型规格 `docs/specs/film-model.md` 第 4.6 节、决定记录 D-45；来源、许可和校验和见同目录的 README.md。
只用标准库。用法（下载的数据只当数据读，放在单独的目录里；在仓库根目录用 -I 运行）：

    python3 -I data/reconstruction/prep_training.py <ASCIIdata_splib07a 目录> <NIST skinrefl 文件> data/reconstruction/training.csv

输出和仓库里的 training.csv 逐字节相同（SHA-256 见 README.md）。

做法：
- USGS：只取实验室和野外光谱仪的绝对反射率（文件名 `_BECK*_AREF`、`_ASDFR*_AREF`、`_ASDHR*_AREF`、
  `_ASDNG*_AREF`）。Nicolet（只有红外）、AVIRIS 机载（`RTGC`，带大气残差）、透射率（`TRAN`）、
  `errorbars/` 都不要。380–780 nm 附近的删除值（-1.23e34）：两侧都有有效点、缺口不超过 20 nm、
  最多两段的按两侧线性补上（主要是野外光谱 760 nm 氧气吸收带和单个通道），其余（开头缺、缺口太宽、
  零碎的多段缺口）整条不要。
  同一块样品被几台仪器测过时只留一条，优先级 BECK > ASDFR > ASDNG > ASDHR。
- NIST：100 位受试者，每人取三次测量的平均（`Average` 列）。
- 重采样：每个网格点取 ±5 nm 内的原始点按三角权重平均（等效 5 nm 半高宽）；窗口内不足 2 个点时
  用两侧最近点线性插值。不外推。
- 剔除不是实测的派生谱（`LawnGrass_GDS91b_*`：同一条草地谱人为平移波长、加常数的变体）和
  最大反射率超过 1.05 的谱（低温有机物，定标可疑）；其余负值裁到 0、超过 1 的裁到 1。
"""

import csv
import math
import os
import re
import sys

GRID = [380 + 5 * i for i in range(81)]
MISSING = -1.0e30  # USGS 的删除值是 -1.23e34
SPEC_RE = re.compile(r"^(?P<key>.+)_(?P<inst>BECK|ASDFR|ASDHR|ASDNG|NIC4|AVIRIS)(?P<ver>[a-zA-Z]*)_(?P<kind>AREF|RREF|RTGC|TRAN)\.txt$")
WAVE_FILES = {
    "BECK": "splib07a_Wavelengths_BECK_Beckman_0.2-3.0_microns.txt",
    "ASDFR": "splib07a_Wavelengths_ASD_0.35-2.5_microns_2151_ch.txt",
    "ASDHR": "splib07a_Wavelengths_ASD_0.35-2.5_microns_2151_ch.txt",
    "ASDNG": "splib07a_Wavelengths_ASD_0.35-2.5_microns_2151_ch.txt",
}
PRIORITY = {"BECK": 0, "ASDFR": 1, "ASDNG": 2, "ASDHR": 3}
DERIVED_RE = re.compile(r"^splib07a_LawnGrass_GDS91b_")
MAX_REFLECTANCE = 1.05


def read_column(path):
    """USGS 单列文件：第一行是说明，之后每行一个数。"""
    with open(path, encoding="latin-1") as f:
        lines = f.read().splitlines()
    return lines[0].strip(), [float(x) for x in lines[1:] if x.strip()]


MAX_GAP_NM = 20.0
MAX_GAP_RUNS = 2
FILL_RANGE = (370.0, 790.0)


def fill_gaps(wl_nm, values):
    """把 FILL_RANGE 里两侧都有有效点、宽度不超过 MAX_GAP_NM 的删除值线性补上。

    返回 (补过的值, 补了几个点)；有补不上的缺口时返回 (None, 0)。
    """
    vals = list(values)
    n = len(vals)
    filled = 0
    runs = 0
    i = 0
    while i < n:
        if vals[i] > MISSING or not (FILL_RANGE[0] <= wl_nm[i] <= FILL_RANGE[1]):
            i += 1
            continue
        j = i
        while j < n and vals[j] <= MISSING:
            j += 1
        if i == 0 or j == n:
            return None, 0
        w0, v0, w1, v1 = wl_nm[i - 1], vals[i - 1], wl_nm[j], vals[j]
        runs += 1
        if w1 - w0 > MAX_GAP_NM or runs > MAX_GAP_RUNS:
            return None, 0
        for k in range(i, j):
            vals[k] = v0 + (v1 - v0) * (wl_nm[k] - w0) / (w1 - w0)
            filled += 1
        i = j
    return vals, filled


def resample(wl_nm, values):
    """返回 81 点，或 None（覆盖不够、窗口里有删除值）。"""
    pts = [(w, v) for w, v in zip(wl_nm, values)]
    out = []
    for g in GRID:
        win = [(w, v) for w, v in pts if abs(w - g) <= 5.0]
        if any(v <= MISSING for _, v in win):
            return None
        if len(win) >= 2:
            ws = [(1.0 - abs(w - g) / 5.0, v) for w, v in win]
            tot = sum(a for a, _ in ws)
            if tot <= 0:
                return None
            out.append(sum(a * v for a, v in ws) / tot)
            continue
        lo = [(w, v) for w, v in pts if w <= g]
        hi = [(w, v) for w, v in pts if w >= g]
        if not lo or not hi:
            return None
        (w0, v0), (w1, v1) = lo[-1], hi[0]
        if v0 <= MISSING or v1 <= MISSING:
            return None
        if w1 - w0 > 20.0:
            return None
        out.append(v0 if w1 == w0 else v0 + (v1 - v0) * (g - w0) / (w1 - w0))
    return out


def usgs(root):
    waves = {}
    for inst, name in WAVE_FILES.items():
        _, w = read_column(os.path.join(root, name))
        waves[inst] = [x * 1000.0 for x in w]
    stats = {"files": 0, "unmatched": 0, "skipped_kind": 0, "skipped_inst": 0, "bad_len": 0, "no_cover": 0,
             "derived": 0, "too_bright": 0}
    best = {}
    for chapter in sorted(os.listdir(root)):
        cdir = os.path.join(root, chapter)
        if not (chapter.startswith("Chapter") and os.path.isdir(cdir)):
            continue
        cat = chapter[len("Chapter")]
        for fn in sorted(os.listdir(cdir)):
            stats["files"] += 1
            m = SPEC_RE.match(fn)
            if not m:
                stats["unmatched"] += 1
                continue
            inst, kind = m.group("inst"), m.group("kind")
            if DERIVED_RE.match(fn):
                stats["derived"] = stats.get("derived", 0) + 1
                continue
            if kind != "AREF":
                stats["skipped_kind"] += 1
                continue
            if inst not in WAVE_FILES:
                stats["skipped_inst"] += 1
                continue
            _, vals = read_column(os.path.join(cdir, fn))
            if len(vals) != len(waves[inst]):
                stats["bad_len"] += 1
                continue
            vals, filled = fill_gaps(waves[inst], vals)
            r = None if vals is None else resample(waves[inst], vals)
            if r is None:
                stats["no_cover"] += 1
                continue
            if max(r) > MAX_REFLECTANCE:
                stats["too_bright"] = stats.get("too_bright", 0) + 1
                continue
            key = (cat, m.group("key"))
            rank = (PRIORITY[inst], m.group("ver"))
            if key not in best or rank < best[key][0]:
                best[key] = (rank, fn[:-4].replace("splib07a_", ""), inst, r, filled)
    rows = [(v[1], "usgs", k[0], v[2], v[3]) for k, v in sorted(best.items())]
    stats["filled"] = sum(1 for v in best.values() if v[4] > 0)
    return rows, stats


def nist(path):
    with open(path, encoding="latin-1", newline="") as f:
        table = list(csv.reader(f))
    head = next(i for i, r in enumerate(table) if r and r[0].startswith("Wavelength"))
    labels = table[head]
    subjects = table[head - 1]
    data = [r for r in table[head + 1:] if r and r[0].strip()]
    wl = [float(r[0]) for r in data]
    rows = []
    for c, lab in enumerate(labels):
        if lab.strip() != "Average":
            continue
        subj = subjects[c - 3].strip() or "Subject ?"
        vals = [float(r[c]) for r in data]
        r = resample(wl, vals)
        if r is None:
            raise SystemExit("NIST %s 覆盖不够" % subj)
        rows.append(("NIST_skin_" + subj.replace(" ", "_"), "nist", "skin", "NIST", r))
    return rows


def main():
    usgs_dir, nist_file, out = sys.argv[1:4]
    urows, stats = usgs(usgs_dir)
    nrows = nist(nist_file)
    rows = urows + nrows
    print("USGS 文件 %(files)d，名字对不上 %(unmatched)d，非 AREF %(skipped_kind)d，"
          "仪器不用 %(skipped_inst)d，长度不对 %(bad_len)d，380–780 覆盖不够 %(no_cover)d；"
          "留下的里补过缺口的 %(filled)d 条；派生谱 %(derived)d、反射率超过 1.05 的 %(too_bright)d 条剔除" % stats)
    cats = {}
    for r in rows:
        cats.setdefault((r[1], r[2], r[3]), 0)
        cats[(r[1], r[2], r[3])] += 1
    for k in sorted(cats):
        print("  %-5s %-5s %-6s %4d" % (k[0], k[1], k[2], cats[k]))
    print("合计 %d 条（USGS %d，NIST %d）" % (len(rows), len(urows), len(nrows)))
    neg = sum(1 for r in rows if min(r[4]) < 0)
    over = [(max(r[4]), r[0]) for r in rows if max(r[4]) > 1.0]
    print("有负值的 %d 条（裁到 0）；最大值 > 1 的 %d 条：" % (neg, len(over)))
    for v, name in sorted(over, reverse=True)[:15]:
        print("   %.4f  %s" % (v, name))
    with open(out, "w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["id", "source", "category", "instrument"] + [str(g) for g in GRID])
        for name, src, cat, inst, r in rows:
            w.writerow([name, src, cat, inst] + ["%.6f" % min(1.0, max(0.0, v)) for v in r])
    print("写到", out)


if __name__ == "__main__":
    main()
