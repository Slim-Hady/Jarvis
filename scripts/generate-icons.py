#!/usr/bin/env python3
"""Generates Jarvis's original arc-reactor desktop icons (PNG set + multi-size ICO).

Requires Pillow (`python3 -m pip install pillow` or system python3-pil).
Run from the repository root: `python3 scripts/generate-icons.py`.
"""
import math
import os
from PIL import Image, ImageDraw, ImageFilter


def draw_reactor(size: int) -> Image.Image:
    S = 4
    W = size * S
    img = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    c = W / 2

    # Rounded dark navy tile background.
    radius = int(W * 0.22)
    d.rounded_rectangle([0, 0, W - 1, W - 1], radius=radius, fill=(11, 20, 36, 255))

    # Soft radial cyan glow behind the reactor.
    glow = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    for r, alpha in [(0.44, 16), (0.38, 26), (0.32, 40), (0.26, 58)]:
        rr = W * r
        gd.ellipse([c - rr, c - rr, c + rr, c + rr], fill=(56, 189, 248, alpha))
    glow = glow.filter(ImageFilter.GaussianBlur(W * 0.035))
    img = Image.alpha_composite(img, glow)
    d = ImageDraw.Draw(img)

    def ring(r_frac: float, width_frac: float, color):
        rr = W * r_frac
        w = max(1, int(W * width_frac))
        d.ellipse([c - rr, c - rr, c + rr, c + rr], outline=color, width=w)

    # Outer metallic housing + glowing cyan ring.
    ring(0.41, 0.018, (71, 85, 105, 255))
    ring(0.375, 0.022, (56, 189, 248, 255))
    ring(0.335, 0.010, (125, 211, 252, 255))

    # 10 segmented stator coils around the core.
    segments = 10
    seg_radius = W * 0.27
    seg_width = int(W * 0.042)
    for i in range(segments):
        start = -90 + i * (360 / segments) + 5
        end = -90 + (i + 1) * (360 / segments) - 5
        box = [c - seg_radius, c - seg_radius, c + seg_radius, c + seg_radius]
        d.arc(box, start=start, end=end, fill=(125, 211, 252, 255), width=seg_width)
        # Bright inner edge on each coil for depth.
        d.arc(box, start=start + 1, end=end - 1, fill=(224, 242, 254, 255), width=max(1, seg_width // 4))

    # Inner housing ring + bright glowing core.
    ring(0.205, 0.018, (56, 189, 248, 255))
    ring(0.175, 0.014, (186, 230, 253, 255))

    core_r = W * 0.13
    d.ellipse([c - core_r, c - core_r, c + core_r, c + core_r], fill=(224, 242, 254, 255))
    inner_r = W * 0.075
    d.ellipse([c - inner_r, c - inner_r, c + inner_r, c + inner_r], fill=(255, 255, 255, 255))

    return img.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    icons_dir = os.path.join(root, "src-tauri", "icons")
    media_dir = os.path.join(root, "docs", "media")
    os.makedirs(icons_dir, exist_ok=True)
    os.makedirs(media_dir, exist_ok=True)

    master = draw_reactor(512)
    master.save(os.path.join(icons_dir, "icon.png"))

    draw_reactor(32).save(os.path.join(icons_dir, "32x32.png"))
    draw_reactor(128).save(os.path.join(icons_dir, "128x128.png"))
    draw_reactor(256).save(os.path.join(icons_dir, "128x128@2x.png"))

    # Windows multi-resolution .ico (Pillow embeds PNG payloads for large sizes).
    master.save(
        os.path.join(icons_dir, "icon.ico"),
        format="ICO",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    master.save(os.path.join(media_dir, "logo.png"))
    print("Generated Jarvis icons in", icons_dir)


if __name__ == "__main__":
    main()
