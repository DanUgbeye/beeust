#!/usr/bin/env python3
"""Render Beeust's mark (the hexagon with a pointer, as in gnome-extension/icons
and the in-tab favicon) to the PNG sizes browsers ask for. Needs Pillow.

  python3 browser-extension/scripts/make-icons.py

The committed output in browser-extension/icons/ is what the build uses; run
this only when the mark changes.
"""
import os

from PIL import Image, ImageDraw

# Geometry in a 16x16 box, from gnome-extension/icons/beeust-active-symbolic.svg.
HEXAGON = [(8, 0.6), (14.4, 4.3), (14.4, 11.7), (8, 15.4), (1.6, 11.7), (1.6, 4.3)]
POINTER = [(6.2, 4.6), (6.2, 10.9), (7.75, 9.45), (8.85, 11.8), (9.9, 11.3), (8.8, 9.0), (10.9, 9.0)]
PURPLE = (139, 92, 246, 255)
WHITE = (255, 255, 255, 255)
SUPERSAMPLE = 16


def render(size: int) -> Image.Image:
    big = size * SUPERSAMPLE
    k = big / 16
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.polygon([(x * k, y * k) for x, y in HEXAGON], fill=PURPLE)
    d.polygon([(x * k, y * k) for x, y in POINTER], fill=WHITE)
    return img.resize((size, size), Image.LANCZOS)


out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "icons")
os.makedirs(out, exist_ok=True)
for size in (16, 32, 48, 128):
    path = os.path.join(out, f"icon-{size}.png")
    render(size).save(path, optimize=True)
    print("wrote", os.path.normpath(path))
