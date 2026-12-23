"""Where things stand: rooms, parts and measures, in metres.

The world is one line that leads away from home. The house stands at y = 0 and is tall and narrow, with one room on
each floor. Behind it (greater y) are only hills. The page's camera always looks home: from the living room, from a
friend's cabin across the valley, from a train far away.
"""

from paper import Kit

# the page lights each room's screen by its number here
ROOMS = ["outside", "study", "living", "bed", "kitchen", "cabin", "train"]
# the house; hills and trees, drawn again and again side by side; the cabin; the train; and whoever is in a room
PARTS = ["home", "land", "cabin", "train", "in study", "in living", "in bed", "in kitchen", "in the morning"]

HALF = 2.36  # half a room's width
SKIN = 0.09  # wall thickness
SLAB = 0.14  # floor thickness
DEEP = 3.4  # how far the rooms reach back
FLOOR = {"kitchen": 0.0, "bed": 2.66, "living": 5.3, "study": 8.1}
TOP = {"kitchen": 2.52, "bed": 5.16, "living": 7.96}
EAVE, RIDGE = 8.86, 11.2

PERIOD = 64.0  # the land repeats after this many metres, so that the train can ride on for ever
CABIN = (-5.4, -64.0, 2.0)  # the middle of its open side, on the floor
TRAIN = (-32.6, -122.0, 5.0)  # the middle of the car's open side, on its floor


def at(room, part=None):
    Kit.room = ROOMS.index(room)
    if part:
        Kit.part = part
