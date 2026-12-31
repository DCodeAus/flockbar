"""make-icon.py: draws Flockbar's app icon at every size it's used.

WHAT IT DOES
  Draws the icon: a dark plum rounded square with a rose kelpie (the
  Australian working sheepdog) standing side-on, herding three small
  terminal windows; the top window has an orange "busy" light. It saves
  one PNG per size into the folder you name.

  There are two versions of the drawing:
    * the full one, used at 128 pixels and up (Finder, the Dock, the
      website's big icon, the Linux app list);
    * a simpler one for 16, 32 and 64 pixels (Finder's list view, the
      website's tab icon), with a bolder dog and one bigger window, because
      the full drawing turns to mush that small.
  Each size is drawn from scratch rather than shrunk from the big one, so
  small icons stay sharp.

  It's drawn with code rather than in an image editor, so anyone can
  change the shapes or colours and rebuild it.

WHAT YOU NEED FIRST
  uv (https://docs.astral.sh/uv/). It fetches the Pillow imaging library
  for this one run; nothing is installed into your Python.

HOW TO RUN IT
  sh scripts/make-icon.sh     (runs this, then packs and copies the files)
  or on its own:
  uv run -q --no-project --with pillow python -I scripts/make-icon.py OUT_FOLDER

WHAT IT ASKS
  Nothing.

WHAT IT PRODUCES
  In OUT_FOLDER: AppIcon.iconset/ (the files macOS packs into an .icns),
  AppIcon.png (1024 px), AppIcon-512.png, icon.png (512 px, the website)
  and favicon.png (64 px, the website's tab icon). The PNGs carry no
  metadata (no dates or software names), so rebuilding gives the same
  bytes.

WHAT NEXT
  make-icon.sh copies the results into assets/ and site/. Look at them
  (at 16 px especially) before committing a change to the drawing.
"""

import os
import sys

from PIL import Image, ImageDraw, ImageFilter

# All shapes are written in a 1024 x 1024 "design space" and scaled to the
# size being drawn. Drawing happens at a bigger size (at least 2048 pixels,
# and at least 4 times the final size) and is then shrunk, which smooths
# the edges (supersampling).
DESIGN = 1024

# Colours (red, green, blue, opacity), matching the website and the
# previous icon.
ROSE = (221, 164, 192, 255)  # the dog and the busy window
ROSE_DARK = (176, 112, 148, 255)  # far legs, far ear, the other windows
ORANGE = (232, 167, 112, 255)  # the busy light
PLUM_DARK = (22, 16, 26, 255)  # the prompts and the eye
TILE_TOP = (58, 43, 63)  # background gradient, top
TILE_BOTTOM = (28, 22, 33)  # background gradient, bottom


class Canvas:
    """A supersampled drawing surface that takes design-space numbers."""

    def __init__(self, px):
        self.px = px
        self.size = px * max(4, -(-2048 // px))
        self.k = self.size / DESIGN
        self.img = Image.new("RGBA", (self.size, self.size), (0, 0, 0, 0))

    def s(self, v):
        """Design units to canvas pixels."""
        return v * self.k

    def pts(self, points):
        return [(self.s(x), self.s(y)) for x, y in points]

    def finish(self):
        """Shrink to the final size. BOX averages each block of pixels,
        which (unlike sharper filters) adds no halo at tiny sizes."""
        out = self.img.resize((self.px, self.px), Image.BOX)
        # A fresh image has no metadata attached.
        clean = Image.new("RGBA", out.size)
        clean.frombytes(out.tobytes())
        return clean


# ---------------------------------------------------------------------------
# Shape helpers
# ---------------------------------------------------------------------------


def smooth(points, rounds=3):
    """Round off a polygon's corners (Chaikin's method). A point given as
    (x, y, True) stays a sharp corner: ear tips, nose, paws."""
    p = [(q[0], q[1], len(q) > 2 and q[2]) for q in points]
    for _ in range(rounds):
        new = []
        for i in range(len(p)):
            a, b = p[i], p[(i + 1) % len(p)]
            if a[2]:
                new.append(a)
            else:
                new.append((0.75 * a[0] + 0.25 * b[0], 0.75 * a[1] + 0.25 * b[1], False))
            if not b[2]:
                new.append((0.25 * a[0] + 0.75 * b[0], 0.25 * a[1] + 0.75 * b[1], False))
        p = new
    return [(x, y) for x, y, _ in p]


def place(points, ox, oy, scale):
    """Move and scale a shape, keeping any sharp-corner marks."""
    return [(ox + q[0] * scale, oy + q[1] * scale) + tuple(q[2:]) for q in points]


def shape(c, d, points, fill, rounds=3):
    d.polygon(c.pts(smooth(points, rounds)), fill=fill)


def circle(c, d, x, y, r, fill):
    d.ellipse([c.s(x - r), c.s(y - r), c.s(x + r), c.s(y + r)], fill=fill)


def prompt(c, d, x, y, h, w, col, weight=0.27):
    """A ">_" prompt with rounded strokes. (x, y) is the chevron's top
    left, h its height, w the cursor's width."""
    lw = h * weight
    p1, p2, p3 = (x, y), (x + h * 0.62, y + h / 2), (x, y + h)
    for a, b in ((p1, p2), (p2, p3)):
        d.line([c.pts([a])[0], c.pts([b])[0]], fill=col, width=max(1, round(c.s(lw))))
    for p in (p1, p2, p3):
        circle(c, d, p[0], p[1], lw / 2, col)
    ux = x + h * 0.82
    d.rounded_rectangle(
        [c.s(ux), c.s(y + h - lw), c.s(ux + w), c.s(y + h)], c.s(lw / 2), fill=col
    )


def window(c, d, x, y, w, col, busy=False, weight=0.27, light=0.15):
    """A small terminal window with a ">_" prompt, and the orange busy
    light on its top-right corner when `busy` (its radius is `light` times
    the window's width). `weight` is how thick the prompt's strokes are."""
    d.rounded_rectangle(
        [c.s(x), c.s(y), c.s(x + w), c.s(y + w * 0.78)], c.s(w * 0.16), fill=col
    )
    prompt(c, d, x + w * 0.2, y + w * 0.24, w * 0.32, w * 0.24, PLUM_DARK, weight)
    if busy:
        circle(c, d, x + w, y, w * light, ORANGE)


def tile(c, inset, radius, shadow):
    """The rounded plum square, with a soft shadow under it at big sizes.
    Returns its outline as a mask, so the drawing can be kept inside it."""
    lo, hi = c.s(inset), c.s(DESIGN - inset)
    if shadow:
        sh = Image.new("L", c.img.size, 0)
        ImageDraw.Draw(sh).rounded_rectangle(
            [lo, lo + c.s(12), hi, hi + c.s(12)], c.s(radius), fill=110
        )
        sh = sh.filter(ImageFilter.GaussianBlur(c.s(14)))
        c.img.paste(Image.new("RGBA", c.img.size, (0, 0, 0, 255)), (0, 0), sh)
    grad = Image.new("RGBA", c.img.size)
    gd = ImageDraw.Draw(grad)
    for y in range(c.size):
        t = min(max((y - lo) / (hi - lo), 0), 1)
        colour = tuple(int(TILE_TOP[i] + (TILE_BOTTOM[i] - TILE_TOP[i]) * t) for i in range(3))
        gd.line([(0, y), (c.size, y)], fill=colour + (255,))
    mask = Image.new("L", c.img.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([lo, lo, hi, hi], c.s(radius), fill=255)
    c.img.paste(grad, (0, 0), mask)
    return mask


def inside(c, mask, draw):
    """Run `draw` on a clear layer, then lay it on the tile, trimmed to it."""
    layer = Image.new("RGBA", c.img.size, (0, 0, 0, 0))
    draw(ImageDraw.Draw(layer))
    clear = Image.new("RGBA", c.img.size, (0, 0, 0, 0))
    c.img.alpha_composite(Image.composite(layer, clear, mask))


# ---------------------------------------------------------------------------
# The full drawing (128 px and up)
# ---------------------------------------------------------------------------

# The kelpie, standing side-on and facing right. (x, y, True) marks a sharp
# corner. Its far legs and far ear are separate, drawn darker behind it.
BODY = [
    (252, 704, True), (240, 650), (246, 600), (270, 556), (304, 526), (380, 516),
    (460, 512), (504, 504), (536, 488), (560, 470), (576, 362, True), (612, 462),
    (642, 478), (690, 496), (726, 512, True), (720, 528), (688, 534), (644, 540),
    (604, 560), (588, 600), (580, 650), (576, 720), (578, 752), (598, 770, True),
    (548, 772, True), (548, 720), (544, 660), (520, 650), (460, 644), (420, 640),
    (412, 680), (420, 740), (426, 754), (436, 772, True), (390, 772, True),
    (386, 730), (372, 690), (338, 640), (318, 596), (296, 586), (278, 610),
    (268, 650),
]
FAR_EAR = [(536, 480), (548, 372, True), (588, 470)]
FAR_LEGS = [
    [(496, 640), (514, 700), (512, 750), (530, 770, True), (488, 772, True), (486, 720), (476, 650)],
    [(352, 640), (366, 700), (360, 750), (374, 770, True), (334, 772, True), (334, 720), (330, 660)],
]


def full(px):
    c = Canvas(px)
    mask = tile(c, inset=100, radius=185, shadow=True)

    def draw(d):
        ox, oy, sc = -110, -140, 1.12
        for leg in FAR_LEGS:
            shape(c, d, place(leg, ox, oy, sc), ROSE_DARK, 2)
        shape(c, d, place(FAR_EAR, ox, oy, sc), ROSE_DARK, 2)
        shape(c, d, place(BODY, ox, oy, sc), ROSE)
        circle(c, d, ox + 650 * sc, oy + 498 * sc, 10, PLUM_DARK)  # the eye
        window(c, d, 712, 290, 124, ROSE, busy=True)
        window(c, d, 762, 462, 104, ROSE_DARK)
        window(c, d, 704, 614, 104, ROSE_DARK)

    inside(c, mask, draw)
    return c.finish()


# ---------------------------------------------------------------------------
# The simple drawing (16, 32 and 64 px)
# ---------------------------------------------------------------------------

# A chunkier kelpie: thick legs (two, not four), a solid tail and a short
# muzzle, so it still reads as a dog when it's only a dozen pixels across.
SMALL_DOG = [
    (110, 820, True),  # tail tip
    (130, 720), (185, 630), (260, 590),  # tail's top edge up to the rump
    (360, 572), (470, 568), (540, 556),  # back
    (580, 530), (585, 480),  # neck, back of the far ear
    (600, 330, True),  # far ear tip
    (650, 450),  # between the ears
    (690, 345, True),  # near ear tip
    (720, 470), (750, 490),  # near ear's front edge, top of the head
    (810, 520), (860, 545, True),  # muzzle and nose
    (830, 580), (760, 598), (700, 620),  # under the muzzle, throat
    (668, 670), (664, 770), (668, 880, True),  # chest, front leg
    (560, 880, True), (560, 770), (536, 735),  # back of the front leg
    (430, 735), (410, 775), (414, 880, True),  # belly, back leg
    (306, 880, True), (302, 780), (292, 710),  # back of the back leg
    (246, 720), (200, 770), (165, 840),  # tail's under edge
]


def small(px):
    c = Canvas(px)
    mask = tile(c, inset=48, radius=200, shadow=False)

    def draw(d):
        # The dog sits low, leaving room for the window above its nose.
        shape(c, d, place(SMALL_DOG, -10, 40, 1.0), ROSE, 2)
        # A bigger busy light and bolder prompt than the full drawing.
        window(c, d, 650, 140, 230, ROSE, busy=True, weight=0.3, light=0.2)

    inside(c, mask, draw)
    return c.finish()


# ---------------------------------------------------------------------------
# Every size, and where it goes
# ---------------------------------------------------------------------------

# The macOS iconset: file name and pixel size. "@2x" files are the
# double-size versions for Retina screens.
ICONSET = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

# Up to this size the simple drawing is used; above it, the full one.
SMALL_UP_TO = 64


def draw_at(px, cache={}):
    if px not in cache:
        cache[px] = small(px) if px <= SMALL_UP_TO else full(px)
    return cache[px]


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: make-icon.py OUT_FOLDER")
    out = sys.argv[1]
    iconset = os.path.join(out, "AppIcon.iconset")
    os.makedirs(iconset, exist_ok=True)
    for name, px in ICONSET:
        draw_at(px).save(os.path.join(iconset, name), optimize=True)
    for name, px in [
        ("AppIcon.png", 1024),
        ("AppIcon-512.png", 512),  # Linux app list (see release.yml)
        ("icon.png", 512),  # the website's big icon
        ("favicon.png", 64),  # the website's tab icon
    ]:
        draw_at(px).save(os.path.join(out, name), optimize=True)
    print(f"Drew the icon into {out}")


if __name__ == "__main__":
    main()
