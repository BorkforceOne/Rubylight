"""The coupe of the little racing game that runs on the paper house's screens: a drawn car, no real one.

    python car.py <out.bin>     writes corners, normals and materials for engine/game.ts

It is folded like the rest of this world: cross-sections joined by flat faces, seen mostly from behind.
"""

import math
import sys

import numpy as np

PAINT, GLASS, TRIM, LIGHT, METAL, PLATE, LAMP, RUBBER = range(8)

faces = []  # (corners, material)


def quad(a, b, c, d, material):
    faces.append(((a, b, c), material))
    faces.append(((a, c, d), material))


def mirrored(corners, material):
    """A face and its twin on the left; corners run anticlockwise seen from outside, on the right."""
    corners = [tuple(map(float, p)) for p in corners]
    twin = [(-x, y, z) for x, y, z in reversed(corners)]
    for loop in (corners, twin):
        for i in range(1, len(loop) - 1):
            faces.append(((loop[0], loop[i], loop[i + 1]), material))


# y from the tail (0) to the nose (4.5); half a cross-section from the sill up to the middle of the roof
# each: (half width, height) for sill, lower flank, shoulder, belt line, roof edge, middle
RINGS = [
    (0.02, [(0.74, 0.34), (0.86, 0.46), (0.90, 0.66), (0.86, 0.80), (0.80, 0.86), (0.0, 0.88)]),
    (0.10, [(0.78, 0.26), (0.92, 0.42), (0.955, 0.68), (0.89, 0.86), (0.80, 0.92), (0.0, 0.945)]),
    (0.42, [(0.80, 0.20), (0.95, 0.40), (0.985, 0.70), (0.90, 0.885), (0.79, 0.915), (0.0, 0.935)]),
    (0.95, [(0.80, 0.18), (0.95, 0.40), (0.995, 0.71), (0.90, 0.895), (0.70, 1.02), (0.0, 1.05)]),
    (1.70, [(0.80, 0.17), (0.93, 0.38), (0.965, 0.70), (0.87, 0.90), (0.60, 1.225), (0.0, 1.265)]),
    (2.30, [(0.80, 0.17), (0.92, 0.38), (0.945, 0.69), (0.86, 0.89), (0.58, 1.235), (0.0, 1.275)]),
    (3.05, [(0.80, 0.17), (0.93, 0.38), (0.955, 0.68), (0.86, 0.855), (0.74, 0.905), (0.0, 0.93)]),
    (3.75, [(0.80, 0.18), (0.94, 0.38), (0.955, 0.66), (0.84, 0.79), (0.66, 0.81), (0.0, 0.83)]),
    (4.28, [(0.76, 0.20), (0.88, 0.36), (0.88, 0.56), (0.76, 0.66), (0.60, 0.68), (0.0, 0.70)]),
    (4.48, [(0.64, 0.26), (0.72, 0.36), (0.72, 0.48), (0.64, 0.56), (0.52, 0.58), (0.0, 0.60)]),
]


def body():
    for (ya, a), (yb, b) in zip(RINGS, RINGS[1:]):
        for k in range(5):
            (xa, za), (xa2, za2) = a[k], a[k + 1]
            (xb, zb), (xb2, zb2) = b[k], b[k + 1]
            material = PAINT
            if k == 0:
                material = TRIM
            if k == 3 and 0.9 < ya < 2.9:
                material = GLASS  # side windows
            if k == 4 and (0.42 < ya < 1.0 or 2.2 < ya < 2.9):
                material = GLASS  # rear window and windscreen
            mirrored([(xa, ya, za), (xb, yb, zb), (xb2, yb, zb2), (xa2, ya, za2)], material)
    # tail: a dark panel with one line of light across it
    y = RINGS[0][0]
    mirrored([(0, y, 0.34), (0.74, y, 0.34), (0.86, y, 0.46), (0.885, y, 0.585), (0, y, 0.585)], TRIM)
    mirrored([(0, y, 0.585), (0.885, y, 0.585), (0.90, y, 0.66), (0.86, y, 0.80), (0.80, y, 0.86), (0, y, 0.88)], PAINT)
    # the line of light, bent forward at its ends
    mirrored([(0, y - 0.035, 0.675), (0.70, y - 0.035, 0.675), (0.70, y - 0.035, 0.735), (0, y - 0.035, 0.735)], LIGHT)
    mirrored([(0.70, y - 0.035, 0.675), (0.905, y + 0.02, 0.665), (0.893, y + 0.02, 0.775), (0.70, y - 0.035, 0.735)], LIGHT)
    mirrored([(0.905, y + 0.02, 0.665), (0.962, y + 0.16, 0.672), (0.938, y + 0.16, 0.775), (0.893, y + 0.02, 0.775)], LIGHT)
    mirrored([(0, y - 0.035, 0.735), (0.70, y - 0.035, 0.735), (0.70, y, 0.745), (0, y, 0.745)], TRIM)
    mirrored([(0, y, 0.665), (0.70, y, 0.665), (0.70, y - 0.035, 0.675), (0, y - 0.035, 0.675)], TRIM)
    # number plate, diffuser fins, two pipes
    mirrored([(0, y - 0.012, 0.44), (0.24, y - 0.012, 0.44), (0.24, y - 0.012, 0.545), (0, y - 0.012, 0.545)], PLATE)
    for x in (0.16, 0.38):
        for s in (-1, 1):
            quad((s * x - 0.012, y - 0.06, 0.22), (s * x + 0.012, y - 0.06, 0.22), (s * x + 0.012, y - 0.02, 0.36), (s * x - 0.012, y - 0.02, 0.36), TRIM)
    ring = [(0.60 + 0.062 * math.cos(t), y - 0.03, 0.375 + 0.045 * math.sin(t)) for t in np.linspace(0, 2 * math.pi, 9)[:-1]]
    mirrored(ring, METAL)
    hole = [(0.60 + 0.045 * math.cos(t), y - 0.034, 0.375 + 0.031 * math.sin(t)) for t in np.linspace(0, 2 * math.pi, 9)[:-1]]
    mirrored(hole, RUBBER)
    # a small lip on the deck
    mirrored([(0, 0.0, 0.985), (0.78, 0.03, 0.965), (0.80, 0.14, 0.925), (0, 0.12, 0.95)], PAINT)
    mirrored([(0, 0.10, 0.945), (0.80, 0.10, 0.92), (0.78, 0.03, 0.965), (0, 0.0, 0.985)][::-1], TRIM)
    mirrored([(0, 0.0, 0.985), (0, 0.02, 0.945), (0.79, 0.05, 0.925), (0.78, 0.03, 0.965)], TRIM)
    # nose
    y = RINGS[-1][0]
    mirrored([(0, y, 0.26), (0, y, 0.60), (0.52, y, 0.58), (0.64, y, 0.56), (0.72, y, 0.48), (0.72, y, 0.36), (0.64, y, 0.26)], TRIM)
    mirrored([(0.60, 4.30, 0.685), (0.76, 4.285, 0.665), (0.86, 4.20, 0.60), (0.70, 4.36, 0.60)][::-1], LAMP)
    # floor
    for (ya, a), (yb, b) in zip(RINGS, RINGS[1:]):
        mirrored([(0, ya, a[0][1]), (0, yb, b[0][1]), (b[0][0], yb, b[0][1]), (a[0][0], ya, a[0][1])], RUBBER)
    # mirrors
    mirrored([(0.90, 2.72, 0.93), (1.07, 2.74, 0.95), (1.07, 2.74, 1.045), (0.91, 2.72, 1.03)], TRIM)
    mirrored([(1.07, 2.74, 0.95), (1.05, 2.86, 0.96), (1.05, 2.86, 1.03), (1.07, 2.74, 1.045)], PAINT)
    mirrored([(0.91, 2.72, 1.03), (1.07, 2.74, 1.045), (1.05, 2.86, 1.03), (0.93, 2.86, 1.02)], PAINT)


def wheels(sides=14, radius=0.335, width=0.25):
    """Wheels stand a little out of the flanks; the arch is the dark ring around them."""
    for y, inner in ((0.80, 0.76), (3.62, 0.745)):
        outer = inner + width
        rim = [(math.cos(t), math.sin(t)) for t in np.linspace(0, 2 * math.pi, sides + 1)[:-1]]
        for i in range(sides):
            (c0, s0), (c1, s1) = rim[i], rim[(i + 1) % sides]
            at = lambda x, r, c, s: (x, y + r * c, 0.335 + r * s)
            mirrored([at(inner - 0.1, radius, c0, s0), at(outer - 0.02, radius, c0, s0), at(outer - 0.02, radius, c1, s1), at(inner - 0.1, radius, c1, s1)][::-1], RUBBER)
            mirrored([at(outer - 0.02, radius, c0, s0), at(outer, radius * 0.80, c0, s0), at(outer, radius * 0.80, c1, s1), at(outer - 0.02, radius, c1, s1)][::-1], RUBBER)
            mirrored([at(outer, radius * 0.80, c0, s0), at(outer - 0.05, radius * 0.24, c0, s0), at(outer - 0.05, radius * 0.24, c1, s1), at(outer, radius * 0.80, c1, s1)][::-1], METAL if i % 2 else RUBBER)
            mirrored([at(outer - 0.05, radius * 0.24, c0, s0), at(outer - 0.05, 0, c0, s0), at(outer - 0.05, radius * 0.24, c1, s1)][::-1], METAL)
            mirrored([at(inner - 0.1, radius, c0, s0), at(inner - 0.1, radius, c1, s1), at(inner - 0.1, 0, c0, s0)][::-1], RUBBER)
            if s0 + s1 > -0.75:  # the arch
                r0, r1 = radius * 1.03, radius * 1.17
                side = lambda c, s, r: 0.952 + 0.034 * min(1, max(0, 1 - abs(0.335 + r * s - 0.6) * 1.6))
                mirrored([(side(c0, s0, r0) + 0.012, y + r0 * c0, 0.335 + r0 * s0), (side(c0, s0, r1) + 0.012, y + r1 * c0, 0.335 + r1 * s0), (side(c1, s1, r1) + 0.012, y + r1 * c1, 0.335 + r1 * s1), (side(c1, s1, r0) + 0.012, y + r0 * c1, 0.335 + r0 * s1)][::-1], TRIM)


def main():
    body()
    wheels()
    position, normal, material = [], [], []
    for corners, m in faces:
        a, b, c = (np.array(p) for p in corners)
        n = np.cross(b - a, c - a)
        size = np.linalg.norm(n)
        if size < 1e-7:
            continue
        for p in (a, b, c):
            position.append((p[0], p[1] - 0.8, p[2]))
            normal.append(n / size)
            material.append(m)
    p = np.round(np.array(position) * 8000).astype("<i2")
    n = np.round(np.array(normal) * 127).astype("i1")
    out = np.zeros(len(p), dtype=[("p", "<i2", 3), ("m", "u1"), ("n", "i1", 3), ("pad", "u1", 2)])
    out["p"], out["m"], out["n"] = p, np.array(material, dtype="u1"), n
    open(sys.argv[1], "wb").write(out.tobytes())
    print(len(p) // 3, "triangles,", out.nbytes, "bytes")


if __name__ == "__main__":
    main()
