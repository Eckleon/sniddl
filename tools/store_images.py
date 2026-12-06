"""Makes the Microsoft Store package's tile and taskbar images from assets/logo.png.
Run from the repo root: python tools/store_images.py (needs Pillow). The output is committed,
so this only needs running again when the logo changes."""
from PIL import Image

logo = Image.open("assets/logo.png").convert("RGBA")
out = "store/images/"

def save(name, w, h, pad=0.0):
    """The logo centred on a transparent w x h image, with `pad` (a fraction of the height) around it."""
    side = round(h * (1 - 2 * pad))
    img = Image.new("RGBA", (w, h))
    img.alpha_composite(logo.resize((side, side), Image.LANCZOS), ((w - side) // 2, (h - side) // 2))
    img.save(out + name, optimize=True)

for scale in (100, 200):
    k = scale / 100
    save(f"Square44x44Logo.scale-{scale}.png", round(44 * k), round(44 * k))
    save(f"Square71x71Logo.scale-{scale}.png", round(71 * k), round(71 * k), 0.12)
    save(f"Square150x150Logo.scale-{scale}.png", round(150 * k), round(150 * k), 0.18)
    save(f"Wide310x150Logo.scale-{scale}.png", round(310 * k), round(150 * k), 0.18)
    save(f"StoreLogo.scale-{scale}.png", round(50 * k), round(50 * k))
# taskbar, Start list and file explorer sizes, drawn without a tile behind them
for size in (16, 24, 32, 48, 256):
    save(f"Square44x44Logo.targetsize-{size}.png", size, size)
    save(f"Square44x44Logo.targetsize-{size}_altform-unplated.png", size, size)
