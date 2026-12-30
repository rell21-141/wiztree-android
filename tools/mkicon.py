#!/usr/bin/env python3
"""Generate launcher icon PNG (mipmap) untuk WizTree Android — pure python, no deps."""
import struct, zlib, os, math, sys

def png_bytes(w, h, rgb):
    """rgb: list of rows, each row = bytearray of w*3 bytes"""
    def chunk(t, d):
        c = struct.pack('>I', len(d)) + t + d
        return c + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
    sig = b'\x89PNG\r\n\x1a\n'
    ihdr = chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
    raw = b''.join(b'\x00' + bytes(r) for r in rgb)
    idat = chunk(b'IDAT', zlib.compress(raw, 9))
    iend = chunk(b'IEND', b'')
    return sig + ihdr + idat + iend

def dist_seg(px, py, x1, y1, x2, y2):
    dx, dy = x2 - x1, y2 - y1
    L2 = dx*dx + dy*dy
    if L2 == 0:
        return math.hypot(px - x1, py - y1)
    t = max(0.0, min(1.0, ((px - x1)*dx + (py - y1)*dy) / L2))
    return math.hypot(px - (x1 + t*dx), py - (y1 + t*dy))

def draw_icon(size, rounded=False, fg_only=False, scale=1.0):
    """WizTree icon: dark bg, orange 'W', blue underline bar."""
    img = [[(0, 0, 0, 0)] * size for _ in range(size)]  # RGBA tuples
    s = float(size)
    # W polyline (dalam koordinat 0..1, y ke bawah)
    pts = [(0.16, 0.22), (0.31, 0.74), (0.50, 0.34), (0.69, 0.74), (0.84, 0.22)]
    th = 0.085 * scale
    rad = size * 0.12
    for y in range(size):
        for x in range(size):
            u, v = x / s, y / s
            # corner rounding utk legacy icon
            if not fg_only and rounded:
                cx = min(x, size - 1 - x)
                cy = min(y, size - 1 - y)
                if cx < rad and cy < rad:
                    d = math.hypot(rad - cx, rad - cy)
                    if d > rad:
                        img[y][x] = (0, 0, 0, 0)
                        continue
            col = None
            if not fg_only:
                # background
                col = (30, 30, 30)
                # blue bar bawah
                if 0.80 <= v <= 0.88 and 0.10 <= u <= 0.90:
                    col = (68, 170, 255)
            # W shape
            dmin = min(dist_seg(u, v, *pts[i], *pts[i+1]) for i in range(len(pts)-1))
            if dmin < th:
                col = (255, 136, 0)
            if col:
                img[y][x] = (col[0], col[1], col[2], 255)
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            r, g, b, a = img[y][x]
            if a == 0:
                row += bytes(3)
            else:
                row += bytes((r, g, b))
        rows.append(row)
    return png_bytes(size, size, rows)

SIZES = {'mdpi': 48, 'hdpi': 72, 'xhdpi': 96, 'xxhdpi': 144, 'xxxhdpi': 192}
BASE = os.path.join(os.path.dirname(__file__), '..', 'app', 'res')

for dpi, sz in SIZES.items():
    d = os.path.join(BASE, 'mipmap-' + dpi)
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, 'ic_launcher.png'), 'wb') as f:
        f.write(draw_icon(sz, rounded=True))
    with open(os.path.join(d, 'ic_launcher_round.png'), 'wb') as f:
        f.write(draw_icon(sz, rounded=True))
    # foreground adaptive: W lebih kecil, transparan
    with open(os.path.join(d, 'ic_fg.png'), 'wb') as f:
        f.write(draw_icon(sz, rounded=False, fg_only=True, scale=0.62))
    print(dpi, sz, 'ok')
print('DONE')
