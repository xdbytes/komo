# 生成 Komo 的整套 logo SVG（圆头 KOMO 字标，末尾的 O 是光谱彩环）。只用标准库：python3 gen.py
# 所有 SVG 都由本脚本生成，不手改；光栅图标由 raster.py 生成。variants/ 是历史归档，不生成。
import math, os
OUT = os.path.dirname(os.path.abspath(__file__))
def f(v): return f"{v:.2f}".rstrip('0').rstrip('.')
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

# 彩环光谱：深蓝起，.36 处一道白光，之后黄、橙、红，沉到酒红
W = .36
SPECTRUM = [(p*W, c) for p, c in ((0, '#0A2090'), (.34, '#0A2FB0'), (.68, '#0B63FF'), (.90, '#45BEFF'), (1, '#FFFFFF'))]
SPECTRUM += [(W+p*(1-W), c) for p, c in ((.035, '#FFF4C4'), (.15, '#FFC936'), (.33, '#FF8418'), (.52, '#FF3B2A'), (.70, '#DB0533'), (.86, '#94062A'), (1, '#6A0820'))]
SLANT = .42    # 光带倾斜

# 字标，单位是字高 H = 100（圆头和 O 上下各多出 1，高 102）。笔画 27.2，字距按目测调匀
SW, R = 27.2, 51
KW, KO, GAP, MW = 93, 4.5, 8.5, 113
WW, WH = KW+KO+2*R+GAP+MW+GAP+2*R, 2*R
def letters(x, y, s, color):
    """K、第一个 O、M：一条圆头圆角的描边路径，左上角在 (x, y)，缩放 s"""
    X = lambda v: f(x+v*s); Y = lambda v: f(y+v*s); q = SW/2
    k0, k1, top, bot = q, KW-q, q, WH-q
    ax, ay, bx, by = k1-SW*.02, top, k0, WH*.68              # K 的上臂，落到竖笔 68% 高处
    jx, jy = bx+(ax-bx)*.36, by+(ay-by)*.36                    # K 的腿从臂上分出
    ox, r = KW+KO+R, R-q; mx = ox+R+GAP; m0, m1 = mx+q, mx+MW-q
    d = (f'M{X(k0)} {Y(top)}V{Y(bot)}M{X(ax)} {Y(ay)}L{X(bx)} {Y(by)}M{X(jx)} {Y(jy)}L{X(k1)} {Y(bot)}'
         f'M{X(ox-r)} {Y(R)}a{f(r*s)} {f(r*s)} 0 1 1 {f(2*r*s)} 0a{f(r*s)} {f(r*s)} 0 1 1 {f(-2*r*s)} 0Z'
         f'M{X(m0)} {Y(bot)}V{Y(top)}L{X((m0+m1)/2)} {Y(WH*.73-q*.55)}L{X(m1)} {Y(top)}V{Y(bot)}')
    return f'<path fill="none" stroke="{color}" stroke-width="{f(SW*s)}" stroke-linecap="round" stroke-linejoin="round" d="{d}"/>'
def ring(cx, cy, s, color=None):
    """光谱彩环 O；给 color 就是单色。返回 (渐变定义, 图形)"""
    c = f'<circle cx="{f(cx)}" cy="{f(cy)}" r="{f((R-SW/2)*s)}" fill="none" stroke="{color or "url(#s)"}" stroke-width="{f(SW*s)}"/>'
    if color: return '', c
    x1, l, n = cx-1.05*R*s, 2.2*R*s, 1+SLANT**2
    stops = ''.join(f'<stop offset="{i/32:.4f}" stop-color="{ramp(SPECTRUM, i/32)}"/>' for i in range(33))
    return f'<linearGradient id="s" gradientUnits="userSpaceOnUse" x1="{f(x1)}" y1="{f(cy)}" x2="{f(x1+l/n)}" y2="{f(cy-l*SLANT/n)}">{stops}</linearGradient>', c
def word(x, y, s, color, mono=False):
    d, c = ring(x+(WW-R)*s, y+R*s, s, color if mono else None); return d, letters(x, y, s, color)+c

def svg(b, d='', vb='0 0 512 512'): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}">{f"<defs>{d}</defs>" if d else ""}{b}</svg>'
BG = '<linearGradient id="bg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#17171a"/><stop offset=".55" stop-color="#0a0a0b"/><stop offset="1" stop-color="#050506"/></linearGradient>'
def tile(art): return svg(f'<rect width="512" height="512" rx="114" fill="url(#bg)"/>{art[1]}', BG+art[0])
S = 415/WW                                                    # 字标占底板宽 81%
FULL = lambda c='#fff', mono=False: word(256-WW*S/2, 256-R*S, S, c, mono)
def mac(s): return svg(f'<svg x="100" y="100" width="824" height="824" viewBox="0 0 512 512">{s[s.index(">")+1:-6]}</svg>', vb='0 0 1024 1024')
INK, LIGHT = '#1F1F1D', '#EDEDED'
def lockup(color): d, b = word(0, 0, 1, color); return svg(b, d, f'0 0 {f(WW)} {WH}')
if __name__ == '__main__':
    icon, cc = tile(FULL()), 'currentColor'
    files = {'icon': icon, 'icon-macos': mac(icon),
             'mark-mono': svg(FULL(cc, True)[1]),
             'wordmark': svg(word(0, 0, 1, cc, True)[1], vb=f'0 0 {f(WW)} {WH}'), 'lockup-light': lockup(INK), 'lockup-dark': lockup(LIGHT)}
    for k, s in files.items(): open(f'{OUT}/{k}.svg', 'w').write(s)
