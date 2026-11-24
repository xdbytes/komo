# 生成 Spektrum logo 定稿（06 染料云 B 光谱色序）。只用标准库：python3 gen.py
# 光栅图标由 raster.py 用本机 Chrome 和 iconutil 生成。
import math, random, os, base64
OUT = os.path.dirname(os.path.abspath(__file__))
PAPER, INK, LIGHT = '#F1EADB', '#17161A', '#F4F1EA'
DYE = {'C': '#12A0D0', 'M': '#E0357A', 'Y': '#F7C414'}
MIX = {'CM': '#33409C', 'MY': '#E2432A', 'CY': '#2B9C5A', 'CMY': '#241C2E'}
TINT = {'C': '#A3D3E0', 'M': '#EDB2C5', 'Y': '#EFD99A'}
def f(v): return f"{v:.1f}".rstrip('0').rstrip('.')
def spath(r, a0, n=90, c=256):
    p = []
    for i in range(n+1):
        a = math.radians(a0-(270+a0)*i/n); p.append((c+r*math.cos(a), c-r+r*math.sin(a)))
    for i in range(1, n+1):
        a = math.radians(-90+(270+a0)*i/n); p.append((c+r*math.cos(a), c+r+r*math.sin(a)))
    return p
SK = spath(80, -22)
def near(x, y):   # 到 S 中线的距离，以及沿中线的位置 0–1
    d, i = min((math.hypot(x-a, y-b), i) for i, (a, b) in enumerate(SK)); return d, i/(len(SK)-1)
def lerp(t, ks):
    for (a, u), (b, v) in zip(ks, ks[1:]):
        if t <= b: return u+(v-u)*(t-a)/(b-a)
    return ks[-1][1]
SPEC = {'M': [(0, 1), (.16, .9), (.36, 0), (.64, 0), (.82, .9), (1, 1)],
        'Y': [(0, .6), (.2, 1), (.46, 1), (.68, 0), (1, 0)],
        'C': [(0, 0), (.26, 0), (.5, 1), (.8, 1), (1, .65)]}
def scatter(seed, weights, depth, half=44):
    """层内不重叠；层间允许重叠，但圆心距不小于 depth × 半径和，所以以单色颗粒为主，两色叠印点缀。"""
    rnd = random.Random(seed); L = {'C': [], 'M': [], 'Y': []}
    for n in range(60000):
        u = n/60000; hi = 19 if u < .12 else 14 if u < .4 else 9.5; lo = 14 if u < .12 else 9 if u < .4 else 5.5
        x, y, r = rnd.uniform(90, 422), rnd.uniform(40, 472), rnd.uniform(lo, hi)
        d, t = near(x, y)
        if d+r*.7 > half: continue
        w = [0 if lerp(t, weights[k]) < .12 else lerp(t, weights[k])**1.5 for k in 'CMY']; k = rnd.choices('CMY', w)[0]
        if any(math.hypot(x-a, y-b) < (r+c)*(1.02 if q == k else depth) for q in 'CMY' for a, b, c in L[q]): continue
        L[k].append((x, y, r))
    return L
def lens(a, b):
    (x0, y0, r0), (x1, y1, r1) = a, b; d = math.hypot(x1-x0, y1-y0)
    if d >= r0+r1-.2: return None
    if d <= abs(r0-r1): x, y, r = a if r0 < r1 else b; return f'M{f(x-r)} {f(y)}a{f(r)} {f(r)} 0 1 1 {f(2*r)} 0a{f(r)} {f(r)} 0 1 1 {f(-2*r)} 0Z'
    h = (r0*r0-r1*r1+d*d)/(2*d); w = math.sqrt(max(r0*r0-h*h, 0)); ux, uy = (x1-x0)/d, (y1-y0)/d
    mx, my = x0+ux*h, y0+uy*h; p, q = (mx-uy*w, my+ux*w), (mx+uy*w, my-ux*w)
    # 从 q 到 p 走圆 0（朝圆 1 一侧），再从 p 回 q 走圆 1
    return (f'M{f(q[0])} {f(q[1])}A{f(r0)} {f(r0)} 0 {int(h < 0)} 1 {f(p[0])} {f(p[1])}'
            f'A{f(r1)} {f(r1)} 0 {int(d-h < 0)} 1 {f(q[0])} {f(q[1])}Z')
def circ(c, n=48): return [(c[0]+c[2]*math.cos(2*math.pi*i/n), c[1]+c[2]*math.sin(2*math.pi*i/n)) for i in range(n)]
def clip(P, c):   # 凸多边形和圆求交
    Q = circ(c)
    for i in range(len(Q)):
        (ax, ay), (bx, by) = Q[i], Q[(i+1) % len(Q)]
        side = lambda p: (bx-ax)*(p[1]-ay)-(by-ay)*(p[0]-ax)
        N = []
        for j in range(len(P)):
            u, v = P[j], P[(j+1) % len(P)]; su, sv = side(u), side(v)
            if su >= 0: N.append(u)
            if su*sv < 0: t = su/(su-sv); N.append((u[0]+(v[0]-u[0])*t, u[1]+(v[1]-u[1])*t))
        P = N
        if len(P) < 3: return None
    return P
def hit(a, b): return math.hypot(a[0]-b[0], a[1]-b[1]) < a[2]+b[2]
def draw(L):
    o = ''
    for k in 'YMC':
        if L[k]: o += f'<g fill="{DYE[k]}">' + ''.join(f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}"/>' for x, y, r in L[k]) + '</g>'
    for k in ('MY', 'CY', 'CM'):
        d = ''.join(filter(None, (lens(a, b) for a in L[k[0]] for b in L[k[1]] if hit(a, b))))
        if d: o += f'<path fill="{MIX[k]}" d="{d}"/>'
    d = ''
    for a in L['C']:
        for b in L['M']:
            if not hit(a, b): continue
            P = clip(circ(a), b)
            if not P: continue
            for c in L['Y']:
                if hit(a, c) and hit(b, c):
                    R = clip(P, c)
                    if R: d += 'M'+'L'.join(f'{f(x)} {f(y)}' for x, y in R)+'Z'
    return o + (f'<path fill="{MIX["CMY"]}" d="{d}"/>' if d else '')
def fog(seed=7, st=23, color=None, inside=lambda x, y: True):   # 片基上的灰雾颗粒
    rnd = random.Random(seed); o = ''
    for row in range(-1, 28):
        for col in range(-1, 25):
            x = col*st+(row % 2)*st/2+rnd.uniform(-5, 5); y = row*st*.866+rnd.uniform(-5, 5)
            r = rnd.uniform(1.8, 3.4); k = rnd.choice('CMY')
            if near(x, y)[0] > 52 and inside(x, y): o += f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}" fill="{color or TINT[k]}"/>'
    return o
def svg(body, vb='0 0 512 512', extra=''): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}"{extra}>{body}</svg>'
def tile(body, rx=114): return svg(f'<defs><clipPath id="sq"><rect width="512" height="512" rx="{rx}"/></clipPath></defs><g clip-path="url(#sq)"><rect width="512" height="512" fill="{PAPER}"/>{body}</g>')
def mac(body): return svg(f'<defs><clipPath id="sq"><rect x="100" y="100" width="824" height="824" rx="185.4"/></clipPath></defs><g clip-path="url(#sq)"><rect x="100" y="100" width="824" height="824" fill="{PAPER}"/><g transform="translate(100 100) scale({824/512:.5f})">{body}</g></g>', '0 0 1024 1024')
def solid(L, color): return f'<g fill="{color}">' + ''.join(f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}"/>' for k in 'CMY' for x, y, r in L[k]) + '</g>'
# 小尺寸版：沿 S 中线排一串大颗粒
def beads(r_s, a0, n, r, order):
    p = spath(r_s, a0); acc = [0]
    for a, b in zip(p, p[1:]): acc.append(acc[-1]+math.dist(a, b))
    L = {'C': [], 'M': [], 'Y': []}
    for i in range(n):
        s = acc[-1]*i/(n-1); j = min(max(k for k in range(len(acc)) if acc[k] <= s), len(p)-2)
        t = (s-acc[j])/(acc[j+1]-acc[j])
        L[order[i % len(order)]].append((p[j][0]+(p[j+1][0]-p[j][0])*t, p[j][1]+(p[j+1][1]-p[j][1])*t, r))
    return L
# 字标：自己画的笔画，不用任何字体
G = {'S': (60, 'M52 31C52 16 43 8 30 8C17 8 8 16 8 28C8 42 18 46 30 49.5C43 53 52 58 52 72C52 85 43 92 30 92C17 92 8 84 8 69'),
 'P': (56, 'M8 100V8H30C44 8 51 17 51 31C51 45 44 54 30 54H8'), 'E': (50, 'M50 8H8V92H50M8 50H45'),
 'K': (56, 'M8 0V100M57 -8L11 58M22 40L60 108'), 'T': (56, 'M0 8H56M28 8V100'),
 'R': (58, 'M8 100V8H30C44 8 51 17 51 31C51 45 44 54 30 54H8M29 54L57 110'),
 'U': (60, 'M8 0V62C8 82 16 92 30 92C44 92 52 82 52 62V0'), 'M': (78, 'M8 100V0M70 100V0M3 -10L39 70L75 -10')}
# 字标转轮廓：笔画两侧按斜接偏移，再裁到字高 0–100
import re
def flat(p, n=28):   # 展开 M/L/H/V/C（绝对坐标）为若干折线
    out, cur = [], []
    for c, a in re.findall(r'([MLHVC])([^MLHVC]*)', p):
        v = [float(x) for x in re.findall(r'-?[\d.]+', a)]
        if c == 'M': cur = [(v[0], v[1])]; out.append(cur); v = v[2:]; c = 'L'
        if c == 'L':
            for i in range(0, len(v), 2): cur.append((v[i], v[i+1]))
        elif c == 'H': cur.append((v[0], cur[-1][1]))
        elif c == 'V': cur.append((cur[-1][0], v[0]))
        elif c == 'C':
            for i in range(0, len(v), 6):
                P = [cur[-1]]+[(v[i+k], v[i+k+1]) for k in (0, 2, 4)]
                for s in range(1, n+1):
                    t = s/n; u = 1-t
                    cur.append(tuple(u**3*a+3*u*u*t*b+3*u*t*t*c_+t**3*d for a, b, c_, d in zip(*P)))
    return out
def outline(c, w):
    N = []
    for a, b in zip(c, c[1:]):
        L = math.dist(a, b); N.append((-(b[1]-a[1])/L, (b[0]-a[0])/L))
    A, B = [], []
    for i, (x, y) in enumerate(c):
        n0, n1 = N[max(i-1, 0)], N[min(i, len(N)-1)]
        k = w/2/(1+n0[0]*n1[0]+n0[1]*n1[1]); mx, my = (n0[0]+n1[0])*k, (n0[1]+n1[1])*k
        A.append((x+mx, y+my)); B.append((x-mx, y-my))
    P = A+B[::-1]
    for lim, sg in ((0, 1), (100, -1)):
        R = []
        for u, v in zip(P, P[1:]+P[:1]):
            su, sv = sg*(u[1]-lim), sg*(v[1]-lim)
            if su >= 0: R.append(u)
            if su*sv < 0: t = su/(su-sv); R.append((u[0]+(v[0]-u[0])*t, lim))
        P = R
    if sum(u[0]*v[1]-v[0]*u[1] for u, v in zip(P, P[1:]+P[:1])) < 0: P.reverse()   # 绕向统一，重叠处不会抵消
    return P
def g2(v): return f"{v:.2f}".rstrip('0').rstrip('.')
def wordpath(wt=14, track=15):
    d, cx = '', 0
    for ch in 'SPEKTRUM':
        a, p = G[ch]
        for c in flat(p): d += 'M'+'L'.join(f'{g2(x+cx)} {g2(y)}' for x, y in outline(c, wt))+'Z'
        cx += a+track
    return d, cx-track
WD, WW = wordpath()
def place(x, y, h, color): return f'<path fill="{color}" transform="translate({f(x)} {f(y)}) scale({h/100:g})" d="{WD}"/>', WW*h/100
def lockup(art, color):
    wd, wl = place(150, 43, 42, color); return svg(f'<svg width="128" height="128" viewBox="0 0 512 512">{art[art.index(">")+1:-6]}</svg>{wd}', f'0 0 {f(154+wl)} 128')
def lockup_bare(body, color):
    wd, wl = place(96, 43, 42, color); return svg(f'<svg width="80" height="128" viewBox="118 26 276 460">{body}</svg>{wd}', f'0 0 {f(100+wl)} 128')
if __name__ == '__main__':
    L = scatter(5219, SPEC, .6); B = draw(L); F = fog(); sm = beads(84, -18, 13, 44, 'YMYMYCYCYCMCM'); D = draw(sm)
    files = {'icon': tile(F+B), 'icon-small': tile(D), 'icon-macos': mac(F+B), 'icon-macos-small': mac(D),
             'mark': svg(B), 'mark-mono': svg(solid(L, 'currentColor')), 'mark-mono-small': svg(solid(sm, 'currentColor')),
             'wordmark': svg(f'<path fill="currentColor" d="{WD}"/>', f'0 0 {WW} 100'),
             'lockup-light': lockup(tile(F+B), INK), 'lockup-dark': lockup(tile(F+B), LIGHT), 'lockup-bare': lockup_bare(B, INK)}
    for k, s in files.items(): open(f'{OUT}/{k}.svg', 'w').write(s)
