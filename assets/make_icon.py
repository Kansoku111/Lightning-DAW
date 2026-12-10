"""Draws the app icon: a blue lightning bolt striking through a waveform.

Writes icon.png (256 px, window icon) and icon.ico (16-256 px, EXE icon)
next to this script. Run: python assets/make_icon.py
"""
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent
SS = 4  # supersampling factor

# Bolt outline on a unit square
BOLT = [
    (0.61, 0.07), (0.25, 0.56), (0.47, 0.56), (0.38, 0.93),
    (0.76, 0.41), (0.54, 0.41), (0.67, 0.07),
]
# Waveform bar heights (fraction of half-height), left to right
WAVE = [0.10, 0.22, 0.38, 0.26, 0.52, 0.34, 0.66, 0.44, 0.30, 0.56, 0.36, 0.20, 0.42, 0.24, 0.12]


def vgradient(size, top, bottom):
    g = Image.new("RGB", (1, size))
    for y in range(size):
        t = y / (size - 1)
        g.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    return g.resize((size, size))


def render(px):
    n = px * SS
    small = px <= 32
    margin = 0.0 if small else 0.06
    lo, hi = round(n * margin), round(n * (1 - margin))
    radius = round(n * (0.20 if small else 0.22))

    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))

    # Rounded tile with a soft vertical gradient
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([lo, lo, hi - 1, hi - 1], radius, fill=255)
    tile = vgradient(n, (46, 52, 62), (18, 20, 24)).convert("RGBA")
    img.paste(tile, (0, 0), mask)

    # Thin top highlight edge
    if not small:
        edge = Image.new("L", (n, n), 0)
        d = ImageDraw.Draw(edge)
        d.rounded_rectangle([lo, lo, hi - 1, hi - 1], radius, outline=60, width=max(1, n // 256))
        fade = vgradient(n, (255, 255, 255), (0, 0, 0)).convert("L")
        edge = ImageChops.multiply(edge, fade)
        img.paste((255, 255, 255, 255), (0, 0), edge)

    span = hi - lo

    def pt(x, y):
        return (lo + x * span, lo + y * span)

    # Waveform behind the bolt (dropped at small sizes where it turns to mush)
    if not small:
        wave = ImageDraw.Draw(img)
        count = len(WAVE)
        x0, x1 = 0.12, 0.88
        step = (x1 - x0) / count
        bar_w = step * 0.52
        mid = 0.50
        for i, h in enumerate(WAVE):
            cx = x0 + step * (i + 0.5)
            half = h * 0.30
            a, b = pt(cx - bar_w / 2, mid - half), pt(cx + bar_w / 2, mid + half)
            wave.rounded_rectangle([a, b], radius=bar_w * span / 2, fill=(84, 120, 160, 150))

    poly = [pt(x, y) for x, y in BOLT]

    # Glow
    glow = Image.new("L", (n, n), 0)
    ImageDraw.Draw(glow).polygon(poly, fill=255)
    glow = glow.filter(ImageFilter.GaussianBlur(n * (0.025 if small else 0.045)))
    glow = glow.point(lambda v: int(v * (0.55 if small else 0.75)))
    img.alpha_composite(Image.composite(
        Image.new("RGBA", (n, n), (72, 170, 240, 255)),
        Image.new("RGBA", (n, n), (0, 0, 0, 0)),
        ImageChops.multiply(glow, mask),
    ))

    # Bolt with a bright-to-accent gradient
    bolt_mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(bolt_mask).polygon(poly, fill=255)
    bolt_fill = vgradient(n, (190, 236, 255), (60, 150, 226)).convert("RGBA")
    img.paste(bolt_fill, (0, 0), bolt_mask)

    return img.resize((px, px), Image.LANCZOS)


def main():
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = {s: render(s) for s in sizes}
    frames[256].save(OUT / "icon.png")
    frames[256].save(OUT / "icon.ico", sizes=[(s, s) for s in sizes],
                     append_images=[frames[s] for s in sizes if s != 256])


if __name__ == "__main__":
    main()
