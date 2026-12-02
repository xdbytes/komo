# 生成 Spektrum logo 定稿（中性暗钛镜腔红晕）的配套文件。只用标准库：python3 gen.py
# icon.svg 是锁定的原稿：不生成、不改，本脚本只读它。光栅图标由 raster.py 生成。
import math, os, re
OUT = os.path.dirname(os.path.abspath(__file__))
def f(v): return f"{v:.1f}".rstrip('0').rstrip('.')
def hx(h): return [int(h[i:i+2], 16)/255 for i in (1, 3, 5)]
def lin(c): return c/12.92 if c <= .04045 else ((c+.055)/1.055)**2.4
def enc(c): c = min(max(c, 0), 1); return 12.92*c if c <= .0031308 else 1.055*c**(1/2.4)-.055
def tohex(l): return '#'+''.join(f'{round(255*enc(c)):02x}' for c in l)
def lab(l):
    r, g, b = l; q = [(.4122214708*r+.5363325363*g+.0514459929*b), (.2119034982*r+.6806995451*g+.1073969566*b), (.0883024619*r+.2817188376*g+.6299787005*b)]
    a, b_, c = [max(v, 0)**(1/3) for v in q]
    return (.2104542553*a+.7936177850*b_-.0040720468*c, 1.9779984951*a-2.4285922050*b_+.4505937099*c, .0259040371*a+.7827717662*b_-.8086757660*c)
def unlab(o):
    L, A, B = o; a, b, c = (L+.3963377774*A+.2158037573*B)**3, (L-.1055613458*A-.0638541728*B)**3, (L-.0894841775*A-1.2914855480*B)**3
    return (4.0767416621*a-3.3077115913*b+.2309699292*c, -1.2684380046*a+2.6097574011*b-.3413193965*c, -.0041960863*a-.7034186147*b+1.7076147010*c)
def ramp(stops, t):    # stops: [(位置, '#hex')]，在 OKLab 里插值
    t = min(max(t, stops[0][0]), stops[-1][0])
    for (a, u), (b, v) in zip(stops, stops[1:]):
        if t <= b:
            k = (t-a)/(b-a or 1); U, V = lab([lin(c) for c in hx(u)]), lab([lin(c) for c in hx(v)])
            return tohex(unlab([x+(y-x)*k for x, y in zip(U, V)]))
def dim(h, k, floor='#050507'):   # 在 OKLab 里压暗到近黑
    return ramp([(0, floor), (1, h)], k)
SQ = '<mask id="sq" maskUnits="userSpaceOnUse" x="0" y="0" width="512" height="512"><rect width="512" height="512" rx="114" fill="#fff"/></mask>'
def svg(b, vb='0 0 512 512'): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}">{b}</svg>'
def tile(body, defs='', bg='#050507'): return svg(f'<defs>{SQ}{defs}</defs><g mask="url(#sq)"><rect width="512" height="512" fill="{bg}"/>{body}</g>')
def lng(i, x1, y1, x2, y2, stops): return f'<linearGradient id="{i}" gradientUnits="userSpaceOnUse" x1="{f(x1)}" y1="{f(y1)}" x2="{f(x2)}" y2="{f(y2)}">' + ''.join(f'<stop offset="{o:.3f}" stop-color="{c}"/>' for o, c in stops) + '</linearGradient>'
# 小尺寸和单色用的 5 根主线：(所在列（16 像素网格），波长)；配色同步暗房红晕方案 (主体色, 光芯色)
COLS = {436: ('#554ce0', '#b8b3ff'), 486: ('#1e92cc', '#aae4fc'), 546: ('#26ad68', '#aef2cc'), 588: ('#de7832', '#ffd3a6'), 656: ('#f03e2e', '#ffb8a3')}
SMALL = ((3, 436), (5, 486), (8, 546), (10, 588), (12, 656))
def alng(i, y1, y2, col, p=0.82, peak=1.0):
    return f'<linearGradient id="{i}" gradientUnits="userSpaceOnUse" x1="0" y1="{f(y1)}" x2="0" y2="{f(y2)}">' + ''.join(f'<stop offset="{o/8:.3f}" stop-color="{col}" stop-opacity="{peak*(math.sin(math.pi*o/8)**p):.3f}"/>' for o in range(9)) + '</linearGradient>'
LINES = ((70.0, 13.2), (113.1, 20.0), (180.5, 20.0), (210.2, 11.6), (261.4, 20.0), (318.0, 18.5), (347.7, 12.4), (409.7, 20.0))   # 原稿里够亮的线：(中心 x, 宽)；去掉单色会粘连的两根
def half(x): return 200*math.sqrt(1-((x-256)/200)**2)
def glyphs(h):
    b = 100-h
    return {'S': (60, f'M55 26C52 12 43 {h} 30 {h}C16 {h} 7 13 7 26C7 41 18 45 30 49C43 53 55 58 55 74C55 88 45 {b} 30 {b}C16 {b} 6 88 4 74'),
     'P': (54, f'M{h} 100V{h}H28C42 {h} 51 15 51 29C51 43 42 52 28 52H{h}'), 'E': (48, f'M48 {h}H{h}V{b}H48M{h} 50H43'),
     'K': (56, f'M{h} 0V100M55 -5L{h} 60M21 43L60 106'), 'T': (58, f'M0 {h}H58M29 {h}V100'),
     'R': (56, f'M{h} 100V{h}H28C42 {h} 51 15 51 29C51 43 42 52 28 52H{h}M30 52L58 106'),
     'U': (62, f'M{h} 0V62C{h} 85 14 {b} 31 {b}C48 {b} {62-h} 85 {62-h} 62V0'), 'M': (80, f'M{h} 100V0M{80-h} 100V0M2 -6L40 72L78 -6')}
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
def wordpath(wt=7, track=44):
    d, cx = '', 0
    for ch in 'SPEKTRUM':
        a, p = glyphs(wt/2)[ch]
        for c in flat(p): d += 'M'+'L'.join(f'{g2(x+cx)} {g2(y)}' for x, y in outline(c, wt))+'Z'
        cx += a+track
    return d, cx-track
WD, WW = wordpath()
INK, LIGHT = '#1F1F1D', '#EDEDED'
ORIG = open(OUT+'/icon.svg').read(); INNER = ORIG[ORIG.index('>')+1:-6]
def inner(s): return s[s.index('>')+1:-6]
def mac(s): return svg(f'<svg x="100" y="100" width="824" height="824" viewBox="0 0 512 512">{inner(s)}</svg>', '0 0 1024 1024')
def lockup(color): return svg(f'<svg width="128" height="128" viewBox="0 0 512 512">{INNER}</svg><path fill="{color}" transform="translate(160 50) scale(.28)" d="{WD}"/>', f'0 0 {f(164+WW*.28)} 128')
if __name__ == '__main__':
    d = (
        '<clipPath id="slc"><circle cx="256" cy="256" r="192"/></clipPath>'
        '<linearGradient id="sbg" x1="0" y1="0" x2="0" y2="512" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#1e1e1e"/><stop offset="0.38" stop-color="#111111"/><stop offset="1" stop-color="#080808"/></linearGradient>'
        '<linearGradient id="sbo" x1="256" y1="42" x2="256" y2="470" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#040404"/><stop offset="0.48" stop-color="#121212"/><stop offset="1" stop-color="#2e2e2e"/></linearGradient>'
        '<radialGradient id="swell" cx="256" cy="248" r="192" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#090909"/><stop offset="0.80" stop-color="#040404"/><stop offset="1" stop-color="#000000"/></radialGradient>'
        '<linearGradient id="sbi" x1="256" y1="64" x2="256" y2="448" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff" stop-opacity="0.24"/><stop offset="0.28" stop-color="#ffffff" stop-opacity="0.04"/><stop offset="0.72" stop-color="#000000" stop-opacity="0.50"/><stop offset="1" stop-color="#f0f0f0" stop-opacity="0.14"/></linearGradient>'
        '<radialGradient id="sbw" cx="424" cy="264" r="98" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ec442a" stop-opacity="0.28"/><stop offset="0.58" stop-color="#c83322" stop-opacity="0.09"/><stop offset="1" stop-color="#000000" stop-opacity="0"/></radialGradient>'
        '<radialGradient id="shr" cx="376" cy="256" r="160" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#e33018" stop-opacity="0.34"/><stop offset="0.48" stop-color="#a82010" stop-opacity="0.14"/><stop offset="1" stop-color="#1a0302" stop-opacity="0"/></radialGradient>'
        '<radialGradient id="sha" cx="310" cy="256" r="128" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#d4681c" stop-opacity="0.19"/><stop offset="1" stop-color="#200b02" stop-opacity="0"/></radialGradient>'
        '<linearGradient id="srim" x1="256" y1="0" x2="256" y2="512" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff" stop-opacity="0.22"/><stop offset="0.24" stop-color="#ffffff" stop-opacity="0.055"/><stop offset="1" stop-color="#ffffff" stop-opacity="0.08"/></linearGradient>'
    )
    b = '<circle cx="310" cy="256" r="128" fill="url(#sha)"/><circle cx="376" cy="256" r="160" fill="url(#shr)"/>'
    c_bars = ms = ''
    for i, (col, l) in enumerate(SMALL):
        x = (col+.5)*32
        hh_mono = min(half(x), 190)
        hh = min(182*math.sqrt(max(0.0, 1-((x-256)/182)**2)), 170)
        body_c, core_c = COLS[l]
        d += alng(f's{i}', 256-hh, 256+hh, body_c, 0.80, 0.98)
        d += alng(f'sc{i}', 256-hh*.86, 256+hh*.86, core_c, 1.30, 0.90)
        b += f'<rect x="{f(x-15)}" y="{f(256-hh)}" width="30" height="{f(2*hh)}" rx="10" fill="url(#s{i})"/>'
        c_bars += f'<rect x="{f(x-5.5)}" y="{f(256-hh*.86)}" width="11" height="{f(1.72*hh)}" rx="5.5" fill="url(#sc{i})"/>'
        ms += f'<rect x="{f(x-16)}" y="{f(256-hh_mono*.94)}" width="32" height="{f(2*hh_mono*.94)}"/>'
    barrel_body = (
        '<circle cx="256" cy="256" r="214" fill="url(#sbo)"/>'
        '<circle cx="256" cy="256" r="192" fill="url(#swell)"/>'
        f'<g clip-path="url(#slc)">{b}<g style="mix-blend-mode:screen">{c_bars}</g></g>'
        '<circle cx="256" cy="256" r="192" fill="none" stroke="url(#sbi)" stroke-width="3.5"/>'
        '<circle cx="256" cy="256" r="192" fill="none" stroke="url(#sbw)" stroke-width="4" style="mix-blend-mode:screen"/>'
        '<rect x="2" y="2" width="508" height="508" rx="112" fill="none" stroke="url(#srim)" stroke-width="4"/>'
    )
    small = tile(barrel_body, d, bg='url(#sbg)')
    m = ''.join(f'<rect x="{f(x-w/2)}" y="{f(256-half(x)*.94)}" width="{f(w)}" height="{f(2*half(x)*.94)}"/>' for x, w in LINES)
    mono = lambda s: svg(f'<g fill="currentColor">{s}</g>')
    files = {'icon-small': small, 'icon-macos': mac(ORIG), 'icon-macos-small': mac(small), 'mark-mono': mono(m), 'mark-mono-small': mono(ms),
             'wordmark': svg(f'<path fill="currentColor" d="{WD}"/>', f'0 0 {WW} 100'), 'lockup-light': lockup(INK), 'lockup-dark': lockup(LIGHT)}
    for k, s in files.items(): open(f'{OUT}/{k}.svg', 'w').write(s)
