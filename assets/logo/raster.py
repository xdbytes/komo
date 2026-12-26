# 用本机 Chrome 把 SVG 光栅化成 PNG，再打包 .icns（iconutil）和 .ico。macOS 上运行：python3 raster.py
import base64, json, os, re, shutil, signal, struct, subprocess, tempfile, time
D = os.path.dirname(os.path.abspath(__file__)); CH = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
jobs = [(f'linux-{s}', 'icon', s, s) for s in (16, 24, 32, 48, 64, 128, 256, 512)]
jobs += [(f'lockup-{t}', f'lockup-{t}', 203, 48) for t in ('light', 'dark')]    # 桌面端顶栏、设置页的横排字标（12 px 高的 4 倍）
jobs += [(f'mac-{s}', 'icon-macos', s, s) for s in (16, 32, 64, 128, 256, 512, 1024)]
uri = {k: 'data:image/svg+xml;base64,'+base64.b64encode(open(f'{D}/{k}.svg', 'rb').read()).decode() for k in {j[1] for j in jobs}}
html = f'''<meta charset=utf-8><pre id=o></pre><script>const U={json.dumps(uri)},J={json.dumps(jobs)};Promise.all(J.map(([n,k,w,h])=>new Promise(r=>{{const i=new Image;i.onload=()=>{{const c=document.createElement('canvas');c.width=w;c.height=h;const x=c.getContext('2d');x.imageSmoothingQuality='high';x.drawImage(i,0,0,w,h);r(n+' '+c.toDataURL('image/png').split(',')[1])}};i.src=U[k]}}))).then(a=>{{document.getElementById('o').textContent='BEGIN\\n'+a.join('\\n')+'\\nFINISH'}})</script>'''
T = tempfile.mkdtemp()
open(T+'/r.html', 'w').write(html); out = open(T+'/out', 'w')
p = subprocess.Popen([CH, '--headless=new', f'--user-data-dir={T}/p', '--disable-gpu', '--virtual-time-budget=20000', '--dump-dom', 'file://'+T+'/r.html'], stdout=out, stderr=subprocess.DEVNULL, start_new_session=True)
txt = ''
for _ in range(120):
    time.sleep(.5); txt = open(T+'/out').read()
    if '\nFINISH' in txt.split('</script>')[-1] + txt.split('<script>')[0]: break
os.killpg(p.pid, signal.SIGKILL)
m = re.search(r'id="o">BEGIN\n(.*?)\nFINISH', txt, re.S); png = {}
for l in m.group(1).split('\n'): n, b = l.split(' '); png[n] = base64.b64decode(b)
assert len(png) == len(jobs)
shutil.rmtree(D+'/png', ignore_errors=True); os.makedirs(D+'/png')
for s in (16, 24, 32, 48, 64, 128, 256, 512): open(f'{D}/png/komo-{s}.png', 'wb').write(png[f'linux-{s}'])
for t in ('light', 'dark'): open(f'{D}/png/komo-lockup-{t}.png', 'wb').write(png[f'lockup-{t}'])
I = T+'/Komo.iconset'; os.makedirs(I)
for s in (16, 32, 128, 256, 512):
    open(f'{I}/icon_{s}x{s}.png', 'wb').write(png[f'mac-{s}']); open(f'{I}/icon_{s}x{s}@2x.png', 'wb').write(png[f'mac-{2*s}'])
subprocess.run(['iconutil', '-c', 'icns', I, '-o', D+'/Komo.icns'], check=True)
sz = (16, 24, 32, 48, 64, 128, 256); off = 6+16*len(sz); h, body = struct.pack('<HHH', 0, 1, len(sz)), b''
for s in sz:
    b = png[f'linux-{s}']; h += struct.pack('<BBBBHHII', s % 256, s % 256, 0, 0, 1, 32, len(b), off+len(body)); body += b
open(D+'/Komo.ico', 'wb').write(h+body); shutil.rmtree(T, ignore_errors=True)
