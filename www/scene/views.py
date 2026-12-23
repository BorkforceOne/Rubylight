"""Where the page's camera stands, and how it flies from one place to the next.

It always looks home, straight along y, so that upright lines stay upright. Every view has a fixed eye, a pitch in degrees
and a box in the world: left, right, bottom, top on the plane `depth`. The page changes the lens so that the box fits into
the free part of the window, whatever its shape; the eye stays, so the baker can drop what no eye can see. A flight leaves
through `front` (away from home) or `back` (towards home) and arrives through the other place's opening on its side;
engine/lens.ts flies the same curve as `flight` here.
"""

from itertools import permutations

from place import CABIN, FLOOR, TRAIN

STUDY, LIVING, BED, KITCHEN = (FLOOR[k] for k in ("study", "living", "bed", "kitchen"))
CX, CY, CZ = CABIN
TX, TY, TZ = TRAIN

VIEWS = {
    # the roof and the living room under it: the page's first picture
    "hero": {"eye": [0.0, -34.0, 8.0], "pitch": 0, "box": [-2.95, 2.95, LIVING - 0.2, 11.5], "depth": 0.0, "front": [0.0, -24.0, 7.6]},
    # the whole house
    "house": {"eye": [0.0, -34.0, 5.4], "pitch": 0, "box": [-3.1, 3.1, -0.7, 11.6], "depth": 0.0, "front": [0.0, -24.0, 5.6]},
    "living": {"eye": [0.12, -1.75, LIVING + 1.7], "pitch": -3, "box": [-1.06, 1.3, LIVING + 0.6, LIVING + 2.24], "depth": 3.19, "front": [0.0, -11.0, LIVING + 1.7]},
    "bed": {"eye": [-0.5, -0.42, BED + 1.62], "pitch": -11, "box": [0.24, 0.6, BED + 0.94, BED + 1.18], "depth": 1.47, "front": [-1.3, -10.0, BED + 1.8]},
    "kitchen": {"eye": [-0.56, -0.6, KITCHEN + 1.74], "pitch": -11, "box": [0.0, 0.44, 0.7, 1.06], "depth": 1.76, "front": [-1.4, -10.0, 2.6]},
    # the PC with the ruby, over the player's shoulder
    "study": {"eye": [0.45, -0.9, STUDY + 1.7], "pitch": -4, "box": [-0.8, 1.36, STUDY + 0.62, STUDY + 1.72], "depth": 2.9, "front": [0.4, -11.0, STUDY + 1.4]},
    # behind the friend, with the house in the window
    "cabin": {"eye": [CX - 0.95, CY - 0.9, CZ + 1.42], "pitch": -2, "box": [CX - 0.62, CX + 0.2, CZ + 0.72, CZ + 1.8], "depth": CY + 2.2, "front": [CX - 1.4, CY - 14.0, CZ + 2.4], "back": [CX + 0.1, CY + 15.0, CZ + 1.6]},
    # behind her at the train's window
    "train": {"eye": [TX - 0.6, TY - 0.62, TZ + 1.43], "pitch": -4, "box": [TX - 0.22, TX + 0.1, TZ + 1.06, TZ + 1.5], "depth": TY + 0.93, "front": [TX - 0.6, TY - 6.0, TZ + 1.4], "back": [TX - 0.3, TY + 15.0, TZ + 1.6]},
}


def doors(a, b):
    """The openings a flight from a to b leaves and arrives through."""
    a, b = VIEWS[a], VIEWS[b]
    away = b["eye"][1] < a["eye"][1] - 20
    home = b["eye"][1] > a["eye"][1] + 20
    return a.get("back", a["front"]) if home else a["front"], b.get("back", b["front"]) if away else b["front"]


def flight(a, b, k):
    """The eye on its way from one view to another, k from 0 to 1."""
    p = (VIEWS[a]["eye"], *doors(a, b), VIEWS[b]["eye"])
    s = 1 - k
    w = (s * s * s, 3 * s * s * k, 3 * s * k * k, k * k * k)
    return tuple(sum(w[i] * p[i][n] for i in range(4)) for n in range(3))


# the flights whose views the light is computed for; the page can fly between any two stops
WAYS = [w for w in permutations(("hero", "house", "living", "bed", "kitchen", "study"), 2) if w[0] < w[1]] + [("kitchen", "cabin"), ("study", "cabin"), ("cabin", "train")]


def eyes():
    """Every place to look at the world from: the views with room for the camera's sway, and the flights between them."""
    out = []
    for name, view in VIEWS.items():
        x, y, z = view["eye"]
        sway = 2.0 if name in ("hero", "house") else 0.3
        out += [(x + dx * sway, y, z + dz * sway) for dx, dz in ((0, 0), (-1, 0), (1, 0), (0, -0.7), (0, 0.7))]
    for a, b in WAYS:
        out += [flight(a, b, k) for k in (0.05, 0.13, 0.25, 0.4, 0.6, 0.75, 0.87, 0.95)]
    return out
