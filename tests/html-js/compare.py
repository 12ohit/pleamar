#!/usr/bin/env python3
"""Compare pleamar's output of the corpus with the Chromium reference.
usage: compare.py <ours dir> <corpus dir with reference.png + reference-probe.txt> [report.md]
A case passes if the DOM probe is identical AND the pictures agree after a blur (fonts differ between the
engines, so edges are tolerated: a pixel counts only if the blurred difference is large) on at most 4 % of pixels."""
import sys, os
import numpy as np
from PIL import Image, ImageFilter

ours, ref = sys.argv[1], sys.argv[2]
report = sys.argv[3] if len(sys.argv) > 3 else None
rows, passed = [], 0
names = sorted(d for d in os.listdir(ref) if os.path.exists(os.path.join(ref, d, 'reference.png')))

def blur(p):
    return np.asarray(Image.open(p).convert('RGB').filter(ImageFilter.GaussianBlur(2.5)), dtype=np.int16)

def first_diff(a, b):
    la, lb = a.split('\n'), b.split('\n')
    for i in range(max(len(la), len(lb))):
        x = la[i] if i < len(la) else '<missing>'
        y = lb[i] if i < len(lb) else '<missing>'
        if x != y:
            return f'line {i+1}: ours `{x.strip()}` vs chromium `{y.strip()}`'
    return ''

for n in names:
    o, r = os.path.join(ours, n), os.path.join(ref, n)
    why = []
    if not os.path.exists(os.path.join(o, 'shot.png')):
        rows.append((n, False, '-', 'no output (crash?)')); continue
    po, pr = open(os.path.join(o, 'probe.txt')).read(), open(os.path.join(r, 'reference-probe.txt')).read()
    probe_ok = po.strip() == pr.strip()
    if not probe_ok:
        why.append('DOM: ' + first_diff(po, pr))
    a, b = blur(os.path.join(o, 'shot.png')), blur(os.path.join(r, 'reference.png'))
    if a.shape != b.shape:
        pix = 100.0; why.append(f'size {a.shape} vs {b.shape}')
    else:
        d = np.abs(a - b).max(axis=2) > 60
        pix = 100.0 * d.mean()
        if pix > 4.0:
            why.append(f'pixels differ {pix:.1f} %')
            diff = Image.fromarray((d * 255).astype(np.uint8))
            diff.save(os.path.join(o, 'diff.png'))
    lo = [l for l in open(os.path.join(o, 'logs.txt')).read().split('\n') if l.startswith('Error')]
    if lo:
        why.append('JS error: ' + lo[0][:120])
    ok = probe_ok and pix <= 4.0 and not lo
    passed += ok
    rows.append((n, ok, f'{pix:.2f}', '; '.join(why)))

out = [f'**{passed}/{len(names)} pass**', '', '| case | pass | pixels % | why not |', '|---|---|---|---|']
for n, ok, pix, why in rows:
    out.append(f'| {n} | {"yes" if ok else "NO"} | {pix} | {why} |')
txt = '\n'.join(out)
print(txt)
if report:
    open(report, 'w').write(txt + '\n')
