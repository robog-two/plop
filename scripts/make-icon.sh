#!/bin/sh
# Builds the app icon from the window decor artwork.
#
# The artwork (crates/plop-app/assets/windowdecor.svg) is placed unchanged on a
# plain white rounded square, using Apple's icon grid: an 824 point square
# centered on a 1024 point canvas, with continuous corners. Every size is drawn
# from the SVG, never by enlarging a smaller picture.
#
# Needs rsvg-convert, python3 and iconutil. Writes:
#   crates/plop-app/assets/icon/plop-icon.svg   the composed icon source
#   crates/plop-app/assets/icon/Plop.icns       the finished icon
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
assets="$root/crates/plop-app/assets"
out="$assets/icon"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

# The artwork is 74.84 by 44.22 and fills this share of the square's width.
# It is a wide mark, so it is kept large to stay readable at 16 pixels.
share=0.84

python3 - "$assets/windowdecor.svg" "$out/plop-icon.svg" "$share" <<'PY'
import base64, math, re, sys
art_path, out_path, share = sys.argv[1], sys.argv[2], float(sys.argv[3])

# Apple's icon grid on a 1024 canvas.
canvas, body = 1024.0, 824.0
x0 = (canvas - body) / 2
radius = 0.2237 * body   # Apple's corner radius for this grid
smooth = 0.6             # continuous (squircle) corner

def corner(r, s):
    p = (1 + s) * r
    arc_measure = 90 * (1 - s)
    arc_len = math.sin(math.radians(arc_measure / 2)) * r * math.sqrt(2)
    alpha = (90 - arc_measure) / 2
    p3p4 = r * math.tan(math.radians(alpha / 2))
    beta = 45 * s
    c = p3p4 * math.cos(math.radians(beta))
    d = c * math.tan(math.radians(beta))
    b = (p - arc_len - c - d) / 3
    a = 2 * b
    return p, [
        ("c", [a, 0, a + b, 0, a + b + c, d]),
        ("a", [r, r, 0, 0, 1, arc_len, arc_len]),
        ("c", [d, c, d, b + c, d, a + b + c]),
    ]

def rotate(cmd, times):
    kind, v = cmd
    v = list(v)
    for _ in range(times):
        if kind == "c":
            v = [n for i in range(0, 6, 2) for n in (-v[i + 1], v[i])]
        else:
            v = v[:5] + [-v[6], v[5]]
    return kind, v

p, cmds = corner(radius, smooth)
left, top, right, bottom = x0, x0, x0 + body, x0 + body
d = [f"M {right - p:.3f} {top:.3f}"]
ends = [(right, bottom - p), (left + p, bottom), (left, top + p), (right - p, top)]
for k in range(4):
    for cmd in cmds:
        kind, v = rotate(cmd, k)
        if kind == "a":   # the two flags must be plain 0 or 1
            text = f"{v[0]:.4f} {v[1]:.4f} 0 0 1 {v[5]:.4f} {v[6]:.4f}"
        else:
            text = " ".join(f"{n:.4f}" for n in v)
        d.append(kind + " " + text)
    if k < 3:
        d.append(f"L {ends[k][0]:.3f} {ends[k][1]:.3f}")
d.append("Z")

with open(art_path) as f:
    head = f.read(2000)
w = float(re.search(r'\swidth="([\d.]+)"', head).group(1))
h = float(re.search(r'\sheight="([\d.]+)"', head).group(1))
art_w = body * share
art_h = art_w * h / w
with open(art_path, "rb") as f:
    art_b64 = base64.b64encode(f.read()).decode()   # the artwork, byte for byte
ax, ay = (canvas - art_w) / 2, (canvas - art_h) / 2

svg = f'''<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1024" height="1024" viewBox="0 0 1024 1024">
  <path d="{' '.join(d)}" fill="#ffffff"/>
  <image x="{ax:.3f}" y="{ay:.3f}" width="{art_w:.3f}" height="{art_h:.3f}" xlink:href="data:image/svg+xml;base64,{art_b64}"/>
</svg>
'''
with open(out_path, "w") as f:
    f.write(svg)
PY

set="$work/Plop.iconset"
mkdir -p "$set"
for spec in 16:icon_16x16 32:icon_16x16@2x 32:icon_32x32 64:icon_32x32@2x \
            128:icon_128x128 256:icon_128x128@2x 256:icon_256x256 512:icon_256x256@2x \
            512:icon_512x512 1024:icon_512x512@2x; do
  px=${spec%%:*}
  name=${spec#*:}
  rsvg-convert -w "$px" -h "$px" "$out/plop-icon.svg" -o "$set/$name.png"
done
iconutil -c icns "$set" -o "$out/Plop.icns"
echo "wrote $out/Plop.icns"
