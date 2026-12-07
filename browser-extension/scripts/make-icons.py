#!/usr/bin/env python3
"""Render Beeust's app icon (the rounded hexagon with a centred pointer, as in
design/beeust-settings.pen and site/public/favicon.svg) to the PNG sizes
browsers ask for. Needs Pillow.

  python3 browser-extension/scripts/make-icons.py

The committed output in browser-extension/icons/ is what the build uses; run
this only when the mark changes.
"""
import math
import os
import re

from PIL import Image, ImageDraw

# Paths in a 16x16 box, copied from the "App icon" section of design/beeust-settings.pen.
HEXAGON = ("M6.59 1.41Q8 0.6 9.41 1.41L12.99 3.49Q14.4 4.3 14.4 5.93L14.4 10.07Q14.4 11.7 12.99 12.51"
           "L9.41 14.59Q8 15.4 6.59 14.59L3.01 12.51Q1.6 11.7 1.6 10.07L1.6 5.93Q1.6 4.3 3.01 3.49Z")
POINTER = ("M6.96 5.38Q6.4 4.85 6.4 5.61L6.4 10.39Q6.4 11.15 6.59 10.98L7.76 9.87Q7.95 9.7 8.03 9.87"
           "L8.52 10.93Q8.6 11.1 8.73 11.05L9.52 10.7Q9.65 10.65 9.57 10.48L9.08 9.42Q9 9.25 9.25 9.25"
           "L10.85 9.25Q11.1 9.25 10.54 8.72Z")
# Linear gradient, light at the bottom right to dark at the top left (20° off vertical).
LIGHT, DARK = (0xA7, 0x8B, 0xFA), (0x7C, 0x3A, 0xED)
G0, G1 = (10.74, 15.52), (5.26, 0.48)
WHITE = (255, 255, 255, 255)
SUPERSAMPLE = 16


def polygon(path: str) -> list[tuple[float, float]]:
    """Flatten an absolute M/L/Q/Z path into points."""
    tokens = re.findall(r"[MLQZ]|-?[\d.]+", path)
    pts: list[tuple[float, float]] = []
    i, cmd = 0, ""
    while i < len(tokens):
        if tokens[i] in "MLQZ":
            cmd = tokens[i]
            i += 1
            continue
        if cmd in "ML":
            pts.append((float(tokens[i]), float(tokens[i + 1])))
            i += 2
        elif cmd == "Q":
            (x0, y0), cx, cy, x, y = pts[-1], *map(float, tokens[i:i + 4])
            for s in range(1, 13):
                t = s / 12
                pts.append(((1 - t) ** 2 * x0 + 2 * (1 - t) * t * cx + t * t * x,
                            (1 - t) ** 2 * y0 + 2 * (1 - t) * t * cy + t * t * y))
            i += 4
    return pts


def gradient(big: int) -> Image.Image:
    k = big / 16
    dx, dy = G1[0] - G0[0], G1[1] - G0[1]
    length2 = dx * dx + dy * dy
    # Render small, then scale: the gradient is smooth so 64 px is plenty.
    n = 64
    img = Image.new("RGBA", (n, n))
    px = img.load()
    for y in range(n):
        for x in range(n):
            u, v = (x + .5) * 16 / n, (y + .5) * 16 / n
            t = min(1, max(0, ((u - G0[0]) * dx + (v - G0[1]) * dy) / length2))
            px[x, y] = tuple(round(a + (b - a) * t) for a, b in zip(LIGHT, DARK)) + (255,)
    return img.resize((big, big), Image.BILINEAR)


def render(size: int) -> Image.Image:
    big = size * SUPERSAMPLE
    k = big / 16
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).polygon([(x * k, y * k) for x, y in polygon(HEXAGON)], fill=255)
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    img.paste(gradient(big), (0, 0), mask)
    ImageDraw.Draw(img).polygon([(x * k, y * k) for x, y in polygon(POINTER)], fill=WHITE)
    return img.resize((size, size), Image.LANCZOS)


out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "icons")
os.makedirs(out, exist_ok=True)
for size in (16, 32, 48, 128):
    path = os.path.join(out, f"icon-{size}.png")
    render(size).save(path, optimize=True)
    print("wrote", os.path.normpath(path))
