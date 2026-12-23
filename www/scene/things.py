"""Furniture and small things of the paper world, each a function that puts one of them somewhere."""

import math

import bpy
from mathutils import Matrix, Vector

from paper import RNG, Kit, box, cone, dark, group, joined, limb, move, paper, poly, put, sheet, tube, white


def light(name, position, power, size):
    """A lamp for the baker."""
    data = bpy.data.lights.new(name, "POINT")
    data.energy = power
    data.shadow_soft_size = size
    obj = bpy.data.objects.new(name, data)
    obj.location = position
    bpy.context.scene.collection.objects.link(obj)
    return obj


def screen(name, centre, width, height):
    """A screen that faces the viewer (towards -Y)."""
    w, h = width / 2, height / 2
    points = [Vector(centre) + Vector(p) for p in ((-w, 0, -h), (w, 0, -h), (w, 0, h), (-w, 0, h))]
    was, Kit.role = Kit.role, f"screen:{name}"
    mesh = bpy.data.meshes.new(f"screen {name}")
    mesh.from_pydata([tuple(p) for p in points], [], [(0, 1, 2, 3)])
    uv = mesh.uv_layers.new(name="UVMap")
    for loop, corner in zip(uv.data, ((0, 0), (1, 0), (1, 1), (0, 1))):
        loop.uv = corner

    obj = put(f"screen {name}", mesh, paper("#ffffff", f"screen {name}", glow=1.0))
    Kit.role = was
    return obj


def gamepad(centre):
    x, y, z = centre
    pad = dark()
    box("pad", (x - 0.062, y - 0.028, z - 0.014), (x + 0.062, y + 0.034, z + 0.017), pad, 0.012)
    for side in (-1, 1):
        tube("grip", [(x + side * 0.05, y + 0.022, z), (x + side * 0.075, y - 0.012, z), (x + side * 0.088, y - 0.052, z - 0.012), (x + side * 0.088, y - 0.075, z - 0.018)],
             [0.024, 0.027, 0.022, 0.013], 7, pad)
        cone("stick", (x + side * 0.032, y - 0.006, z + 0.016), 0.008, 0.011, 0.014, pad, 7)


def plant(x, y, z, size=1.0, leaves=9):
    with group() as made:
        cone("pot", (x, y, z), 0.09, 0.125, 0.2, white(), 8)
        for i in range(leaves):
            a = i * 2.399 + RNG.uniform(-0.2, 0.2)
            tall = RNG.uniform(0.32, 0.62)
            out = RNG.uniform(0.16, 0.36)
            root = Vector((x, y, z + 0.19))
            tip = root + Vector((math.cos(a) * out, math.sin(a) * out, tall))
            mid = root.lerp(tip, 0.55) + Vector((0, 0, 0.09))
            side = Vector((-math.sin(a), math.cos(a), 0)) * RNG.uniform(0.045, 0.075)
            poly("leaf", [root, mid + side, tip, mid - side, mid + Vector((0, 0, -0.03))],
                 [(0, 1, 4), (1, 2, 4), (2, 3, 4), (3, 0, 4)], white())
    return move(made.objects, about=(x, y, z), scale=size)


def books(x0, x1, y, z, tall=0.26, deep=0.18):
    x = x0
    while x < x1 - 0.03:
        thick = RNG.uniform(0.028, 0.062)
        if RNG.random() < 0.1:
            x += thick * 1.6
            continue
        high = tall * RNG.uniform(0.72, 1.0)
        box("book", (x, y - deep, z), (x + thick * 0.92, y, z + high), white())
        x += thick


def frame(x, z, w, h, y, hills=2):
    """A small picture on the back wall: layered paper hills."""
    with group() as made:
        box("frame", (x - w / 2 - 0.03, y - 0.035, z - h / 2 - 0.03), (x + w / 2 + 0.03, y, z + h / 2 + 0.03), white(), 0.008)
        box("picture", (x - w / 2, y - 0.042, z - h / 2), (x + w / 2, y - 0.03, z + h / 2), white())
        for i in range(hills):
            base = z - h / 2
            level = h * (0.62 - 0.2 * i)
            pts = [(x - w / 2, base)] + [(x - w / 2 + w * k / 6, base + level * RNG.uniform(0.62, 1.0)) for k in range(7)] + [(x + w / 2, base)]
            sheet("hill", pts, y - 0.048 - 0.006 * i, y - 0.04, white())
    joined(made.objects)


def window(x, z, w, h, y, bars=(1, 1)):
    """Frame, bars and sill for an opening in the back wall. Pieces that cross differ a little in depth."""
    f = white()
    t = 0.05
    for a, b in ((x - w / 2, x - w / 2 + t), (x + w / 2 - t, x + w / 2)):
        box("window frame", (a, y + 0.02, z - h / 2 + t), (b, y + 0.1, z + h / 2 - t), f)
    for a, b in ((z - h / 2, z - h / 2 + t), (z + h / 2 - t, z + h / 2)):
        box("window frame", (x - w / 2, y + 0.02, a), (x + w / 2, y + 0.1, b), f)
    for i in range(1, bars[0] + 1):
        bx = x - w / 2 + w * i / (bars[0] + 1)
        box("bar", (bx - 0.016, y + 0.036, z - h / 2 + t), (bx + 0.016, y + 0.084, z + h / 2 - t), f)
    for i in range(1, bars[1] + 1):
        bz = z - h / 2 + h * i / (bars[1] + 1)
        box("bar", (x - w / 2 + t, y + 0.044, bz - 0.016), (x + w / 2 - t, y + 0.076, bz + 0.016), f)
    box("sill", (x - w / 2 - 0.07, y - 0.1, z - h / 2 - 0.05), (x + w / 2 + 0.07, y + 0.018, z - h / 2), f, 0.01)


def curtain(x, z0, z1, y, width, folds=5):
    pts, faces = [], []
    for i in range(folds * 2 + 1):
        px = x + width * i / (folds * 2)
        py = y - (0.075 if i % 2 else 0.0)
        spread = 1.0 + 0.10 * (i / (folds * 2) - 0.5)
        pts += [(x + (px - x) * spread, py - 0.02, z0), (px, py, z1)]
    for i in range(folds * 2):
        a = i * 2
        faces.append((a, a + 2, a + 3, a + 1))
    poly("curtain", pts, faces, white())


def joint(x0, y0, x1, y1, z):
    """What is seen between two boards: a strip of card just below their upper side. The floor under them stays hidden."""
    poly("joint", [(x0, y0, z), (x1, y0, z), (x1, y1, z), (x0, y1, z)], [(0, 1, 2, 3)], white())


def boards(x0, x1, y0, y1, z, count):
    """A floor of long strips."""
    wide = (x1 - x0) / count
    for i in range(count):
        x = x0 + i * wide
        box("board", (x + 0.004, y0, z), (x + wide - 0.004, y1, z + 0.012), white())
        if i:
            joint(x - 0.006, y0, x + 0.006, y1, z + 0.006)


def mug(x, y, z):
    cone("mug", (x, y, z), 0.036, 0.042, 0.09, white(), 8)
    cone("drink", (x, y, z + 0.082), 0.034, 0.036, 0.009, dark(), 8)


def laptop(x, y, z, name):
    """An open laptop, its lid leaned back, with the screen `name` in it."""
    card = white()
    box("laptop base", (x - 0.18, y - 0.12, z), (x + 0.18, y + 0.115, z + 0.014), card, 0.004)
    box("laptop keys", (x - 0.155, y - 0.03, z + 0.014), (x + 0.155, y + 0.09, z + 0.017), dark())
    box("laptop pad", (x - 0.05, y - 0.105, z + 0.014), (x + 0.05, y - 0.045, z + 0.0155), white())
    with group() as lid:
        sheet("laptop lid", [(x + a, z + 0.125 + b) for a, b in rounded(0.18, 0.115, 0.012)], y + 0.12, y + 0.129, card)
        sheet("laptop glass", [(x + a, z + 0.127 + b) for a, b in rounded(0.174, 0.109, 0.008)], y + 0.1185, y + 0.121, dark())
        screen(name, (x, y + 0.1175, z + 0.127), 0.335, 0.2094)
    lean(lid.objects, (x, y + 0.12, z + 0.01), 0.26)


def stool(x, y, z=0.0):
    cone("stool seat", (x, y, z + 0.42), 0.19, 0.2, 0.045, white(), 10)
    for a in (0.8, 2.35, 3.93, 5.5):
        limb("stool leg", (x + math.cos(a) * 0.2, y + math.sin(a) * 0.2, z + 0.004), (x + math.cos(a) * 0.12, y + math.sin(a) * 0.12, z + 0.42), 0.014, 0.02, white(), 5)


def pc(x, y, z):
    """The PC: a dark card case with an open side; the ruby inside is exported on its own."""
    case = dark()
    w, d, h = 0.42, 0.42, 0.52
    x0, x1, y0, y1 = x - w / 2, x + w / 2, y - d / 2, y + d / 2
    t = 0.016
    box("pc bottom", (x0, y0, z), (x1, y1, z + t), case)
    box("pc top", (x0, y0, z + h - t), (x1, y1, z + h), case)
    box("pc left", (x0, y0, z), (x0 + t, y1, z + h), case)
    box("pc right", (x1 - t, y0, z), (x1, y1, z + h), case)
    box("pc back", (x0, y1 - t, z), (x1, y1, z + h), case)
    # the inside is folded towards the ruby, so that its light finds facets
    cx, cy, cz, r = x, y - 0.03, z + h / 2, 0.155
    middle = (cx, y1 - 0.05, cz)
    rim = [(x0 + t, y0 + 0.1, z + t), (x1 - t, y0 + 0.1, z + t), (x1 - t, y0 + 0.1, z + h - t), (x0 + t, y0 + 0.1, z + h - t)]
    half = [((a[0] + b[0]) / 2, y0 + 0.17, (a[2] + b[2]) / 2) for a, b in zip(rim, rim[1:] + rim[:1])]
    ring = [p for pair in zip(rim, half) for p in pair]
    poly("pc folds", [middle, *ring], [(0, 1 + k, 1 + (k + 1) % 8) for k in range(8)], paper("#3a3448"))
    was, Kit.role = Kit.role, "ruby"
    waist = [(cx + math.sin(k * math.tau / 8) * r, cy - math.cos(k * math.tau / 8) * r * 0.72, cz) for k in range(8)]
    poly("ruby", [(cx, cy, cz + r * 1.02), *waist, (cx, cy, cz - r * 1.02)],
         [(0, 1 + k, 1 + (k + 1) % 8) for k in range(8)] + [(9, 1 + (k + 1) % 8, 1 + k) for k in range(8)], paper("#ce1e49", "ruby", glow=2.0))
    Kit.role = was
    light("ruby light", (cx, y0 - 0.02, cz), 14, 0.1)


def blanket(bx, z):
    """A quilt of folded paper over the legs. Its fold lies just outside the mattress, whose top is at `z`, and its upper end
    is tucked in, so that nobody looks underneath."""
    half, y0, y1, legs = 0.8, 1.12, 2.82, (-0.13, 0.13)
    inner = [-0.7 + 1.4 * i / 13 for i in range(14)]
    across = [-half - 0.025, -half + 0.022, *inner, half - 0.022, half + 0.025]
    along = [y0 - 0.06] + [y0 + (y1 - 0.12 - y0) * j / 15 for j in range(16)] + [y1 - 0.045, y1 + 0.01]
    wide, long = len(across), len(along)
    verts, faces = [], []
    for j, y in enumerate(along):
        for i, x in enumerate(across):
            hangs = i in (0, wide - 1) or j == long - 1
            fold = i in (1, wide - 2) or j == long - 2
            if hangs:
                h = z - 0.27 + RNG.uniform(-0.02, 0.02)
            elif not j:
                h = z - 0.02
            elif fold:
                h = z + 0.022 + RNG.uniform(-0.007, 0.007)
            else:
                rise = max(math.exp(-(((x - c) / 0.12) ** 2)) for c in legs) * (0.17 - 0.06 * j / long)
                h = z + 0.034 + rise + RNG.uniform(-0.013, 0.016)
            free = not (hangs or fold)
            verts.append((bx + x + (RNG.uniform(-0.02, 0.02) if free else 0), y + (RNG.uniform(-0.02, 0.02) if free and j else 0), h))
    for j in range(long - 1):
        for i in range(wide - 1):
            a = j * wide + i
            faces += [(a, a + 1, a + wide + 1), (a, a + wide + 1, a + wide)] if (i + j) % 2 else [(a, a + 1, a + wide), (a + 1, a + wide + 1, a + wide)]
    poly("blanket", verts, faces, white())


def lean(objects, pivot, tilt):
    """Leans finished meshes away from the viewer about a point."""
    pivot = Vector(pivot)
    m = Matrix.Translation(pivot) @ Matrix.Rotation(-tilt, 4, "X") @ Matrix.Translation(-pivot)
    for obj in objects:
        obj.data.transform(m)


def rounded(w, h, r, steps=3):
    """The outline of a card with round corners, as (x, z) pairs around 0."""
    out = []
    for cx, cz, start in ((w - r, h - r, 0), (r - w, h - r, 90), (r - w, r - h, 180), (w - r, r - h, 270)):
        for k in range(steps + 1):
            a = math.radians(start + 90 * k / steps)
            out.append((cx + math.cos(a) * r, cz + math.sin(a) * r))
    return out


def handheld(x, y, z, tilt=0.42):
    """A handheld games PC, leaned back, its screen towards the viewer."""
    with group() as made:
        body, glass, key = dark(), paper("#17151d"), paper("#6d6876")
        sheet("handheld body", [(x + a, z + b) for a, b in rounded(0.146, 0.058, 0.026)], y, y + 0.02, body)
        sheet("handheld glass", [(x + a, z + b) for a, b in rounded(0.098, 0.056, 0.006)], y - 0.0016, y + 0.001, glass)
        for side in (-1, 1):
            tube("handheld grip", [(x + side * 0.124, y + 0.03, z + 0.05), (x + side * 0.128, y + 0.034, z), (x + side * 0.126, y + 0.03, z - 0.05)], [0.012, 0.018, 0.013], 6, body)
            limb("handheld stick", (x + side * 0.121, y + 0.002, z + 0.024), (x + side * 0.121, y - 0.011, z + 0.024), 0.009, 0.0115, key, 9)
            box("handheld trigger", (x + side * 0.118 - 0.022, y + 0.004, z + 0.057), (x + side * 0.118 + 0.022, y + 0.024, z + 0.066), glass, 0.003)
        for a in range(4):
            limb("button", (x + 0.121 + math.cos(a * math.pi / 2) * 0.0085, y + 0.001, z - 0.012 + math.sin(a * math.pi / 2) * 0.0085), (x + 0.121 + math.cos(a * math.pi / 2) * 0.0085, y - 0.004, z - 0.012 + math.sin(a * math.pi / 2) * 0.0085), 0.0042, 0.0038, key, 6)
        box("cross", (x - 0.121 - 0.012, y - 0.003, z - 0.0155), (x - 0.121 + 0.012, y + 0.001, z - 0.0085), key)
        box("cross", (x - 0.121 - 0.0035, y - 0.003, z - 0.024), (x - 0.121 + 0.0035, y + 0.001, z), key)
        screen("handheld", (x, y - 0.0022, z), 0.184, 0.1035)
    lean(made.objects, (x, y, z), tilt)


def phone(x, y, z, name, tilt=0.3):
    """A phone held in both hands, on its side."""
    with group() as made:
        sheet("phone body", [(x + a, z + b) for a, b in rounded(0.081, 0.0385, 0.012)], y, y + 0.009, dark())
        screen(name, (x, y - 0.0012, z), 0.152, 0.0702)
    lean(made.objects, (x, y, z), tilt)
