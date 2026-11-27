"""Draws the xmage-rust app icon and writes every size the packages need.

The icon is two emerald cards crossed into an X on the app's dark tile. Run it from the
repository root after changing the design:

    python3 packaging/icons/make_icons.py

It needs Pillow and writes the PNG, Windows .ico and macOS .icns files next to this script.
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

S = 4096  # drawn large, then scaled down for smooth edges
BG_TOP, BG_BOTTOM = (22, 32, 46), (9, 13, 18)
ACCENT = (52, 211, 153)
OUT = Path(__file__).resolve().parent


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def gradient(width, height, top, bottom):
    column = Image.new("RGBA", (1, height))
    for y in range(height):
        column.putpixel((0, y), lerp(top, bottom, y / height) + (255,))
    return column.resize((width, height))


def tile():
    """The rounded dark tile with a soft emerald glow, like the table felt."""
    base = gradient(S, S, BG_TOP, BG_BOTTOM)
    glow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    radius = S * 0.42
    ImageDraw.Draw(glow).ellipse(
        (S / 2 - radius, S * 0.46 - radius, S / 2 + radius, S * 0.46 + radius),
        fill=ACCENT + (70,),
    )
    base = Image.alpha_composite(base, glow.filter(ImageFilter.GaussianBlur(S * 0.12)))
    margin = S * 0.055
    box = (margin, margin, S - margin, S - margin)
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius=S * 0.2, fill=255)
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    out.paste(base, (0, 0), mask)
    # A faint rim catches the light.
    ImageDraw.Draw(out).rounded_rectangle(
        box, radius=S * 0.2, outline=(255, 255, 255, 28), width=round(S * 0.006)
    )
    return out


def card(width, top, bottom, rim, frame):
    """A rounded card with a gradient face, an art window and text box, and a bright rim."""
    height = round(width * 680 / 488)
    radius = width * 0.09
    mask = Image.new("L", (width, height), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, width - 1, height - 1), radius=radius, fill=255)
    out = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    out.paste(gradient(width, height, top, bottom), (0, 0), mask)
    # The frame details go on their own layer and blend onto the face.
    layer = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    draw = ImageDraw.Draw(layer)
    inset = width * 0.12
    draw.rounded_rectangle((inset, inset, width - inset, height * 0.55), radius=width * 0.04, fill=frame)
    draw.rounded_rectangle((inset, height * 0.62, width - inset, height - inset), radius=width * 0.04, fill=frame)
    out = Image.alpha_composite(out, Image.composite(layer, Image.new("RGBA", (width, height)), mask))
    ImageDraw.Draw(out).rounded_rectangle(
        (0, 0, width - 1, height - 1), radius=radius, outline=rim, width=max(2, round(width * 0.035))
    )
    return out


def place(canvas, image, center, angle):
    """Turns a card, drops a soft shadow under it and lays it on the canvas."""
    turned = image.rotate(angle, resample=Image.BICUBIC, expand=True)
    x, y = round(center[0] - turned.width / 2), round(center[1] - turned.height / 2)
    shadow = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    black = Image.new("RGBA", turned.size, (0, 0, 0, 255))
    black.putalpha(turned.split()[3].point(lambda alpha: alpha * 0.55))
    shadow.paste(black, (x + round(S * 0.012), y + round(S * 0.03)), black)
    canvas.alpha_composite(shadow.filter(ImageFilter.GaussianBlur(S * 0.025)))
    canvas.alpha_composite(turned, (x, y))


def icon():
    canvas = tile()
    width = round(S * 0.33)
    back = card(width, (24, 132, 98), (12, 84, 62), (120, 240, 200, 200), (255, 255, 255, 26))
    front = card(width, (88, 232, 180), (30, 170, 120), (220, 255, 240, 255), (10, 40, 30, 46))
    place(canvas, back, (S * 0.5, S * 0.52), 28)
    place(canvas, front, (S * 0.5, S * 0.52), -28)
    return canvas


def main():
    master = icon().resize((1024, 1024), Image.LANCZOS)
    for size in (1024, 256, 64):
        master.resize((size, size), Image.LANCZOS).save(OUT / f"xmage-rust-{size}.png", optimize=True)
    master.save(
        OUT / "xmage-rust.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    master.save(OUT / "xmage-rust.icns")


if __name__ == "__main__":
    main()
