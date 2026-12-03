// 物理毫米坐标晶体 / 染料云预计算瓦片颗粒 WGSL Compute 生成管线
// （docs/specs/film-model.md 第 26 节，Phase 4A / D-35、D-38、D-41）。
//
// 按单通道分批执行（彩色 ch=0,1,2 复用同一 4.25 MiB 临时缓冲；黑白仅 ch=0 并将元数据复制到三通道）：
//   1. grain_synthesize          : 晶胞 8×8 收集 5×5 邻域 300 颗晶体 → 17 档单调共享微观透射率 T
//   2. grain_mean_part / finish  : 两阶段树形规约每层均值 <T>
//   3. grain_max_part / finish   : 两阶段规约每层最大绝对相对残差 max|T/<T> - 1|
//   4. grain_quantize_part/finish: Q14 定点量化写入 sat_buf 并规约精确 i32 整数总和
//   5. grain_sat_rows / cols     : 位反转精确零均值配平（Σ q ≡ 0）+ 256 线程共享内存 i32 2D 前缀和
//   6. grain_calib_sample/reduce : 48 μm 精确圆孔径弦积分标定每层 scale 与相邻层相关系数 rho
//
// 共享内存不变量（原生端据此关掉 naga 的工作组清零，见 film/gpu.rs `make_compute_no_workgroup_zero`）：
// 本文件每个入口在读任何 `var<workgroup>` 元素之前，都由全体线程把它用到的整个数组写满，再过
// `workgroupBarrier()`；屏障之前没有提前 return。
//   - grain_synthesize：64 线程按步长 64 写满 wg_crystals 的 300 项（空位也写哨兵）。
//   - 其余 256 线程入口：每个线程先写 wg_f32 / wg_i32 / wg_v4 的第 tid 项（恰好写满 256 项）。
//   - grain_calib_sample 不用共享内存。
// 改动这些入口、或新加用共享内存的入口时，必须保持这条不变量，否则改回默认清零的 `make_compute`。

struct TileGenParams {
    // x = stock_seed, y = kind (0=color_neg, 1=reversal, 2=bw), z = channel (0..3), w = mono_replicate (0/1)
    info: vec4<u32>,
    // x = cloud_sigma_texels, y = aperture_texels, z = beta, w = pool_density
    geom: vec4<f32>,
    // xyz = strata_radius_mul, w = 1 / (1 - exp(-beta))
    strata_radius: vec4<f32>,
    // xyz = strata_peak, w = 1 / pool_density
    strata_peak: vec4<f32>,
    // 当前通道 17 档三速级单调显影概率 dev_prob[l].xyz = [p0, p1, p2]
    dev_prob: array<vec4<f32>, 17>,
}

struct LevelStats {
    mean: f32,
    max_abs: f32,
    sum_i32: i32,
    _pad: i32,
}

@group(0) @binding(0) var<uniform> tp: TileGenParams;
// 临时微观透射率缓冲：17 × 65536 个 f32（4.25 MiB，按通道复用）。
@group(0) @binding(1) var<storage, read_write> trans_buf: array<f32>;
// 临时行规约与 48 μm 孔径采样缓冲：17 × 1024 个 u32（68 KiB，分阶段复用；用 u32 搬运避免 FTZ）。
@group(0) @binding(2) var<storage, read_write> work_buf: array<u32>;
// 临时层级统计缓冲：17 个 LevelStats（mean, max_abs, sum_i32）。
@group(0) @binding(3) var<storage, read_write> stats_buf: array<LevelStats>;
// 常驻 Q14 i32 SAT 主缓冲：channels × 17 × 65536 个 i32（彩 12.75 MiB，黑白 4.25 MiB）。
@group(0) @binding(4) var<storage, read_write> sat_buf: array<i32>;
// 常驻标定元数据缓冲：3 × 17 个 vec4<f32>（.x = scale, .y = rho）。
@group(0) @binding(5) var<storage, read_write> meta_buf: array<vec4<f32>>;

const TILE_SIZE: u32 = 256u;
const TILE_PIXELS: u32 = 65536u;
const CELL_SIZE: u32 = 8u;
const CELL_COUNT: u32 = 32u;
const CRYSTALS_PER_CELL: u32 = 12u;
const NEIGHBOR_CRYSTALS: u32 = 300u; // 5 × 5 × 12
const LEVELS: u32 = 17u;
const Q_SCALE: f32 = 16384.0;
const CALIB_GRID: u32 = 32u;
const CALIB_SAMPLES: u32 = 1024u;
const SQRT_2: f32 = 1.4142135623730951;
const LOG2_10: f32 = 3.321928094887362;

const CRYSTAL_SALT: u32 = 0x632be5abu;
const CELL_SALT: u32 = 0x243f6a88u;
const CHANNEL_MUL: u32 = 0x9e3779b9u;
const HASH_M1: u32 = 0x85ebca6bu;
const HASH_M2: u32 = 0xc2b2ae35u;

// 截断泊松分布 Poisson(λ = 5.5) 在 0..=12 的 24 位累积概率阈值（与 grain.rs 逐位一致）。
const POISSON_CELL_U24 = array<u32, 12>(
    68565u, 445670u, 1482710u, 3383951u, 5998157u, 8873783u,
    11509774u, 13580909u, 15004815u, 15874980u, 16353570u, 16592866u,
);

fn lowbias32(x: u32) -> u32 {
    var v = x;
    v = v ^ (v >> 16u);
    v = v * 0x7feb352du;
    v = v ^ (v >> 15u);
    v = v * 0x846ca68bu;
    v = v ^ (v >> 16u);
    return v;
}

// ---------------------------------------------------------------------------
// Pass 1：晶胞收集 5×5 邻域 300 颗晶体 → 17 档单调共享微观透射率 T
// ---------------------------------------------------------------------------

struct CrystalWg {
    // x, y（相对当前晶胞原点的纹元坐标）, inv_2s2, r_cut2
    geo: vec4<f32>,
    peak: f32,
    first_level: u32,
    _pad0: u32,
    _pad1: u32,
}

// 先写后读：grain_synthesize 的 64 线程在屏障前写满全部 300 项（见文件头“共享内存不变量”）。
var<workgroup> wg_crystals: array<CrystalWg, 300>;

fn poisson_cell_count(stock_seed: u32, ch: u32, nx: u32, ny: u32) -> u32 {
    let key = stock_seed
        ^ (ch * CHANNEL_MUL)
        ^ lowbias32(nx + (ny << 8u) + CELL_SALT);
    let u24 = lowbias32(key) >> 8u;
    var thresh = POISSON_CELL_U24;
    for (var k = 0u; k < CRYSTALS_PER_CELL; k = k + 1u) {
        if u24 < thresh[k] {
            return k;
        }
    }
    return CRYSTALS_PER_CELL;
}

fn crystal_stratum_from_hash(h1: u32) -> u32 {
    let r = (h1 >> 16u) % 6u;
    if r == 0u {
        return 0u;
    }
    if r < 3u {
        return 1u;
    }
    return 2u;
}

@compute @workgroup_size(8, 8)
fn grain_synthesize(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
    @builtin(local_invocation_index) local_idx: u32,
) {
    let cx = i32(wg_id.x);
    let cy = i32(wg_id.y);
    let ch = tp.info.z;
    let is_bw = tp.info.y == 2u;

    // 64 线程协作生成周围 5×5 晶胞的泊松涂布晶体（每晶胞上限 12 颗，均值 5.5 颗）。
    for (var i = local_idx; i < NEIGHBOR_CRYSTALS; i = i + 64u) {
        let cell_idx = i / CRYSTALS_PER_CELL;
        let idx = i - cell_idx * CRYSTALS_PER_CELL;
        let dx_cell = i32(cell_idx % 5u) - 2;
        let dy_cell = i32(cell_idx / 5u) - 2;
        let nx = u32((cx + dx_cell + i32(CELL_COUNT)) & 31);
        let ny = u32((cy + dy_cell + i32(CELL_COUNT)) & 31);

        let cell_n = poisson_cell_count(tp.info.x, ch, nx, ny);
        if idx >= cell_n {
            wg_crystals[i] = CrystalWg(vec4<f32>(0.0), 0.0, LEVELS, 0u, 0u);
            continue;
        }

        let key = tp.info.x
            ^ (ch * CHANNEL_MUL)
            ^ lowbias32(nx + (ny << 8u) + (idx << 16u) + CRYSTAL_SALT);
        let h0 = lowbias32(key);
        let h1 = lowbias32(h0 + HASH_M1);
        let h2 = lowbias32(h1 + HASH_M2);
        let s = crystal_stratum_from_hash(h1);

        let ux = f32(h0 & 0xffffu) * (8.0 / 65536.0) + f32(dx_cell * i32(CELL_SIZE));
        let uy = f32((h0 >> 16u) & 0xffffu) * (8.0 / 65536.0) + f32(dy_cell * i32(CELL_SIZE));
        let u_sz = f32(h1 & 0xffffu) * (1.0 / 65536.0);
        let size_mul = 0.85 + 0.30 * u_sz;
        let u_dev = (f32(h2 >> 8u) + 0.5) * (1.0 / 16777216.0);

        let sigma = tp.geom.x * tp.strata_radius[s] * size_mul;
        let inv_2s2 = 0.5 / (sigma * sigma);
        let r_cut = select(3.0 * sigma, 2.45 * sigma, is_bw);

        var first_level = LEVELS;
        for (var l = 0u; l < LEVELS; l = l + 1u) {
            if u_dev < tp.dev_prob[l][s] {
                first_level = l;
                break;
            }
        }
        wg_crystals[i] = CrystalWg(
            vec4<f32>(ux, uy, inv_2s2, r_cut * r_cut),
            tp.strata_peak[s],
            first_level,
            0u,
            0u,
        );
    }
    workgroupBarrier();

    let px = f32(local_id.x) + 0.5;
    let py = f32(local_id.y) + 0.5;
    let gx = wg_id.x * CELL_SIZE + local_id.x;
    let gy = wg_id.y * CELL_SIZE + local_id.y;
    let pix = gy * TILE_SIZE + gx;

    var delta_d: array<f32, 17>;
    for (var l = 0u; l < LEVELS; l = l + 1u) {
        delta_d[l] = 0.0;
    }

    let beta = tp.geom.z;
    let inv_norm_beta = tp.strata_radius.w;
    for (var i = 0u; i < NEIGHBOR_CRYSTALS; i = i + 1u) {
        let cr = wg_crystals[i];
        let first_level = cr.first_level;
        if first_level >= LEVELS {
            continue;
        }
        let dx = px - cr.geo.x;
        let dy = py - cr.geo.y;
        let r2 = dx * dx + dy * dy;
        if r2 < cr.geo.w {
            var k: f32;
            if is_bw {
                let u = r2 * cr.geo.z;
                k = exp(-(u * u));
            } else {
                let g = exp(-r2 * cr.geo.z);
                k = (1.0 - exp(-beta * g)) * inv_norm_beta;
            }
            delta_d[first_level] = delta_d[first_level] + cr.peak * k;
        }
    }

    var acc = 0.0;
    let pool = tp.geom.w;
    let inv_pool = tp.strata_peak.w;
    for (var l = 0u; l < LEVELS; l = l + 1u) {
        acc = acc + delta_d[l];
        var d_micro = acc;
        if !is_bw {
            d_micro = pool * (1.0 - exp(-acc * inv_pool));
        }
        trans_buf[l * TILE_PIXELS + pix] = exp2(-d_micro * LOG2_10);
    }
}

// ---------------------------------------------------------------------------
// Pass 2 & 3：规约每层均值 <T> 与最大绝对相对残差 max|T/<T> - 1|
// ---------------------------------------------------------------------------

// 先写后读：用到它们的入口都是 256 线程，每个线程在第一个屏障前写第 tid 项（见文件头）。
var<workgroup> wg_f32: array<f32, 256>;
var<workgroup> wg_i32: array<i32, 256>;

@compute @workgroup_size(256)
fn grain_mean_part(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let row = wg_id.x;
    let l = wg_id.y;
    wg_f32[tid] = trans_buf[l * TILE_PIXELS + row * TILE_SIZE + tid];
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_f32[tid] = wg_f32[tid] + wg_f32[tid + stride];
        }
        workgroupBarrier();
    }
    if tid == 0u {
        work_buf[l * CALIB_SAMPLES + row] = bitcast<u32>(wg_f32[0]);
    }
}

@compute @workgroup_size(256)
fn grain_mean_finish(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let l = wg_id.x;
    wg_f32[tid] = bitcast<f32>(work_buf[l * CALIB_SAMPLES + tid]);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_f32[tid] = wg_f32[tid] + wg_f32[tid + stride];
        }
        workgroupBarrier();
    }
    if tid == 0u {
        stats_buf[l].mean = wg_f32[0] / f32(TILE_PIXELS);
    }
}

@compute @workgroup_size(256)
fn grain_max_part(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let row = wg_id.x;
    let l = wg_id.y;
    let mean = stats_buf[l].mean;
    let inv_mean = select(0.0, 1.0 / mean, mean > 1e-12);
    let t = trans_buf[l * TILE_PIXELS + row * TILE_SIZE + tid];
    wg_f32[tid] = abs(t * inv_mean - 1.0);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_f32[tid] = max(wg_f32[tid], wg_f32[tid + stride]);
        }
        workgroupBarrier();
    }
    if tid == 0u {
        work_buf[l * CALIB_SAMPLES + row] = bitcast<u32>(wg_f32[0]);
    }
}

@compute @workgroup_size(256)
fn grain_max_finish(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let l = wg_id.x;
    wg_f32[tid] = bitcast<f32>(work_buf[l * CALIB_SAMPLES + tid]);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_f32[tid] = max(wg_f32[tid], wg_f32[tid + stride]);
        }
        workgroupBarrier();
    }
    if tid == 0u {
        stats_buf[l].max_abs = wg_f32[0];
    }
}

// ---------------------------------------------------------------------------
// Pass 4：Q14 定点量化写入 sat_buf 并规约精确 i32 整数总和
// ---------------------------------------------------------------------------

@compute @workgroup_size(256)
fn grain_quantize_part(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let row = wg_id.x;
    let l = wg_id.y;
    let ch = tp.info.z;
    let mean = stats_buf[l].mean;
    let max_abs = stats_buf[l].max_abs;
    let inv_mean = select(0.0, 1.0 / mean, mean > 1e-12);
    let inv_max = select(0.0, Q_SCALE / max_abs, max_abs > 1e-12);
    let idx = row * TILE_SIZE + tid;
    let tau = trans_buf[l * TILE_PIXELS + idx] * inv_mean - 1.0;
    let q0 = i32(clamp(round(tau * inv_max), -Q_SCALE, Q_SCALE));
    let plane_base = (ch * LEVELS + l) * TILE_PIXELS;
    sat_buf[plane_base + idx] = q0;

    wg_i32[tid] = q0;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_i32[tid] = wg_i32[tid] + wg_i32[tid + stride];
        }
        workgroupBarrier();
    }
    if tid == 0u {
        work_buf[l * CALIB_SAMPLES + row] = bitcast<u32>(wg_i32[0]);
    }
}

@compute @workgroup_size(256)
fn grain_quantize_finish(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let l = wg_id.x;
    wg_i32[tid] = bitcast<i32>(work_buf[l * CALIB_SAMPLES + tid]);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_i32[tid] = wg_i32[tid] + wg_i32[tid + stride];
        }
        workgroupBarrier();
    }
    if tid == 0u {
        stats_buf[l].sum_i32 = wg_i32[0];
    }
}

// ---------------------------------------------------------------------------
// Pass 5：位反转精确零均值配平（Σ q ≡ 0）+ 256 线程共享内存 i32 2D 前缀和
// ---------------------------------------------------------------------------

// 256 线程共享内存 inclusive prefix sum（Hillis-Steele，纯 i32 精确无漂移）。
fn workgroup_inclusive_scan_i32(tid: u32) {
    for (var offset = 1u; offset < 256u; offset = offset << 1u) {
        var addend = 0;
        if tid >= offset {
            addend = wg_i32[tid - offset];
        }
        workgroupBarrier();
        wg_i32[tid] = wg_i32[tid] + addend;
        workgroupBarrier();
    }
}

@compute @workgroup_size(256)
fn grain_sat_rows(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let row = wg_id.x;
    let l = wg_id.y;
    let ch = tp.info.z;
    let plane_base = (ch * LEVELS + l) * TILE_PIXELS;
    let idx = row * TILE_SIZE + tid;

    let total_sum = stats_buf[l].sum_i32;
    let base = total_sum >> 16u;
    let rem = u32(total_sum - base * 65536);
    let rank = reverseBits(idx) >> 16u;
    let q = sat_buf[plane_base + idx] - base - select(0, 1, rank < rem);

    wg_i32[tid] = q;
    workgroupBarrier();
    workgroup_inclusive_scan_i32(tid);
    sat_buf[plane_base + idx] = wg_i32[tid];
}

@compute @workgroup_size(256)
fn grain_sat_cols(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let col = wg_id.x;
    let l = wg_id.y;
    let ch = tp.info.z;
    let plane_base = (ch * LEVELS + l) * TILE_PIXELS;
    let idx = tid * TILE_SIZE + col;

    wg_i32[tid] = sat_buf[plane_base + idx];
    workgroupBarrier();
    workgroup_inclusive_scan_i32(tid);
    sat_buf[plane_base + idx] = wg_i32[tid];
}

// ---------------------------------------------------------------------------
// Pass 6：48 μm 精确圆孔径弦积分标定（scale 与相邻层相关系数 rho）
// ---------------------------------------------------------------------------

fn sat_row_prefix(plane_base: u32, y: u32, col: u32) -> i32 {
    if col == 0u {
        return 0;
    }
    let s1 = sat_buf[plane_base + (y << 8u) + (col - 1u)];
    if y == 0u {
        return s1;
    }
    let s0 = sat_buf[plane_base + ((y - 1u) << 8u) + (col - 1u)];
    return s1 - s0;
}

fn sat_row_prefix_ext(plane_base: u32, y: u32, i: i32) -> i32 {
    let kx = i >> 8u;
    let rx = u32(i & 255);
    var sum = sat_row_prefix(plane_base, y, rx);
    if kx != 0 {
        sum = sum + kx * sat_row_prefix(plane_base, y, TILE_SIZE);
    }
    return sum;
}

fn sat_row_strip_integral(plane_base: u32, y: u32, x0: f32, x1: f32) -> f32 {
    let m = f32(TILE_SIZE);
    let x0_m = x0 - m * floor(x0 / m);
    let x1_m = x0_m + (x1 - x0);
    let i0 = i32(floor(x0_m));
    let f0 = x0_m - f32(i0);
    let i1 = i32(floor(x1_m));
    let f1 = x1_m - f32(i1);

    let r0 = sat_row_prefix_ext(plane_base, y, i0);
    let r0_n = sat_row_prefix_ext(plane_base, y, i0 + 1);
    let r1 = sat_row_prefix_ext(plane_base, y, i1);
    let r1_n = sat_row_prefix_ext(plane_base, y, i1 + 1);
    let int_part = r1 - r0;
    let q0 = r0_n - r0;
    let q1 = r1_n - r1;
    return f32(int_part) + f1 * f32(q1) - f0 * f32(q0);
}

@compute @workgroup_size(64)
fn grain_calib_sample(
    @builtin(global_invocation_id) gid: vec3<u32>,
) {
    let sample_idx = gid.x;
    let l = gid.y;
    if sample_idx >= CALIB_SAMPLES || l >= LEVELS {
        return;
    }
    let ch = tp.info.z;
    let plane_base = (ch * LEVELS + l) * TILE_PIXELS;
    let gx = sample_idx % CALIB_GRID;
    let gy = sample_idx / CALIB_GRID;
    let cx = f32(gx * CELL_SIZE);
    let cy = i32(gy * CELL_SIZE);

    let radius = 0.5 * tp.geom.y;
    let half_rows = i32(ceil(radius));
    var total_area = 0.0;
    var acc = 0.0;
    for (var dy = -half_rows; dy < half_rows; dy = dy + 1) {
        let ym = f32(dy) + 0.5;
        let rem = radius * radius - ym * ym;
        if rem > 0.0 {
            let hx = sqrt(rem);
            total_area = total_area + 2.0 * hx;
            let y = u32((cy + dy + i32(TILE_SIZE)) & 255);
            acc = acc + sat_row_strip_integral(plane_base, y, cx - hx, cx + hx);
        }
    }
    let inv_area = select(0.0, 1.0 / total_area, total_area > 1e-12);
    work_buf[l * CALIB_SAMPLES + sample_idx] = bitcast<u32>(acc * inv_area);
}

// 先写后读：grain_calib_reduce 两轮规约都由 256 线程先各写第 tid 项、过屏障再读（见文件头）。
var<workgroup> wg_v4: array<vec4<f32>, 256>;

@compute @workgroup_size(256)
fn grain_calib_reduce(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_index) tid: u32,
) {
    let l = wg_id.x;
    let ch = tp.info.z;
    let has_next = l + 1u < LEVELS;
    let base_a = l * CALIB_SAMPLES;
    let base_b = select(base_a, (l + 1u) * CALIB_SAMPLES, has_next);

    // 第一轮规约：sum_a, sum_b（每线程累加 4 个样本，共 1024 样本）。
    var sa = 0.0;
    var sb = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let idx = tid + k * 256u;
        sa = sa + bitcast<f32>(work_buf[base_a + idx]);
        sb = sb + bitcast<f32>(work_buf[base_b + idx]);
    }
    wg_v4[tid] = vec4<f32>(sa, sb, 0.0, 0.0);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_v4[tid] = wg_v4[tid] + wg_v4[tid + stride];
        }
        workgroupBarrier();
    }
    let mean_a = wg_v4[0].x / f32(CALIB_SAMPLES);
    let mean_b = wg_v4[0].y / f32(CALIB_SAMPLES);
    workgroupBarrier();

    // 第二轮规约：var_a, var_b, cov_ab。
    var va = 0.0;
    var vb = 0.0;
    var cov = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let idx = tid + k * 256u;
        let da = bitcast<f32>(work_buf[base_a + idx]) - mean_a;
        let db = bitcast<f32>(work_buf[base_b + idx]) - mean_b;
        va = va + da * da;
        vb = vb + db * db;
        cov = cov + da * db;
    }
    wg_v4[tid] = vec4<f32>(va, vb, cov, 0.0);
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride = stride >> 1u) {
        if tid < stride {
            wg_v4[tid] = wg_v4[tid] + wg_v4[tid + stride];
        }
        workgroupBarrier();
    }

    if tid == 0u {
        let inv_n = 1.0 / f32(CALIB_SAMPLES);
        let std_a = sqrt(wg_v4[0].x * inv_n);
        let std_b = sqrt(wg_v4[0].y * inv_n);
        let cov_ab = wg_v4[0].z * inv_n;
        let scale = select(0.0, 1.0 / std_a, std_a > 1e-9);
        var rho = 1.0;
        if has_next {
            let denom = std_a * std_b;
            if denom > 1e-12 {
                rho = clamp(cov_ab / denom, -0.95, 1.0);
            }
        }
        let val = vec4<f32>(scale, rho, 0.0, 0.0);
        if tp.info.w != 0u {
            meta_buf[0u * LEVELS + l] = val;
            meta_buf[1u * LEVELS + l] = val;
            meta_buf[2u * LEVELS + l] = val;
        } else {
            meta_buf[ch * LEVELS + l] = val;
        }
    }
}
