"""Quick path-traced pictures of the stage, to judge a change before the light is baked.

    python preview.py <out.png> [view,view] [samples] [width] [height] [threads]
"""

import math
import sys
import time

import bpy
from mathutils import Vector

import paper
import world

from views import VIEWS


# which screens are on when the page stands at a view, and who is there
ON = {"hero": ["tv"], "house": ["tv"], "living": ["tv"], "bed": ["handheld"], "kitchen": ["laptop", "monitor"], "study": ["monitor"], "cabin": ["cabin", "monitor"], "train": ["train"]}
IN = {"tv": "in living", "handheld": "in bed", "laptop": "in kitchen", "monitor": "in study"}


def sky(strength=0.5):
    scene = bpy.context.scene
    scene.world = bpy.data.worlds.new("night")
    scene.world.use_nodes = True
    background = scene.world.node_tree.nodes["Background"]
    background.inputs[0].default_value = (*paper.srgb("#3a335c"), 1)
    background.inputs[1].default_value = strength


def moonlight():
    """The moon behind the house gives rims; a wide soft light from the front shows the cut card."""
    for name, power, angle, colour, way in (
        ("moon rim", 0.9, 0.03, "#b9c8f7", (0.34, -0.42, -0.60)),
        ("front sky", 0.42, 0.5, "#8f9be0", (0.45, 0.72, -0.55)),
    ):
        data = bpy.data.lights.new(name, "SUN")
        data.energy = power
        data.angle = angle
        data.color = paper.srgb(colour)
        obj = bpy.data.objects.new(name, data)
        obj.rotation_euler = Vector(way).to_track_quat("-Z", "Y").to_euler()
        bpy.context.scene.collection.objects.link(obj)


POWER = {"tv": 7.0, "monitor": 16.0, "handheld": 150.0, "laptop": 60.0, "cabin": 90.0, "train": 220.0}


def switch(view):
    """Turns on the screens that belong to a view and hides everybody who is somewhere else."""
    on = ON[view]
    for name, strength in POWER.items():
        shader = bpy.data.materials[f"screen {name}"].node_tree.nodes["Principled BSDF"]
        shader.inputs["Base Color"].default_value = (0, 0, 0, 1)
        shader.inputs["Emission Color"].default_value = (*paper.srgb("#dfe8ff" if name == "laptop" else "#ff9a5c"), 1)
        shader.inputs["Emission Strength"].default_value = strength if name in on else 0.0
    here = [IN[name] for name in on if name in IN]
    for obj in bpy.data.objects:
        if obj.get("part", "").startswith("in "):
            obj.hide_render = obj["part"] not in here


def camera(name, width, height, area=(0.0, 1.0, 0.0, 1.0)):
    """The page's camera: the view's box fits into `area` (left, right, bottom, top as shares of the picture)."""
    view = VIEWS[name]
    data = bpy.data.cameras.new("camera")
    data.sensor_fit, data.sensor_width = "HORIZONTAL", 1.0
    data.clip_start, data.clip_end = 0.05, 400
    obj = bpy.data.objects.new("camera", data)
    obj.location = view["eye"]
    obj.rotation_euler = (math.radians(90 + view["pitch"]), 0, 0)
    bpy.context.scene.collection.objects.link(obj)
    bpy.context.scene.camera = obj
    x0, x1, z0, z1 = view["box"]
    back = obj.rotation_euler.to_matrix().transposed()
    corners = [back @ (Vector((x, view["depth"], z)) - Vector(view["eye"])) for x in (x0, x1) for z in (z0, z1)]
    flat = [(c.x / -c.z, c.y / -c.z) for c in corners]
    left, right = min(p[0] for p in flat), max(p[0] for p in flat)
    low, high = min(p[1] for p in flat), max(p[1] for p in flat)
    aspect = height / width
    span = max((right - left) / (area[1] - area[0]), (high - low) / (area[3] - area[2]) / aspect)  # width of the picture at distance 1
    data.lens = 1.0 / span
    data.shift_x = (left + right) / 2 / span - ((area[0] + area[1]) / 2 - 0.5)
    data.shift_y = (low + high) / 2 / span - ((area[2] + area[3]) / 2 - 0.5) * aspect


# where the box goes on a wide window: text stands on the left
AREAS = {
    "hero": (0.46, 0.96, 0.02, 0.9), "house": (0.46, 0.96, 0.04, 0.92), "living": (0.44, 0.97, 0.1, 0.86), "bed": (0.5, 0.9, 0.2, 0.8), "kitchen": (0.5, 0.84, 0.16, 0.8),
    "study": (0.42, 0.97, 0.12, 0.9), "cabin": (0.46, 0.86, 0.1, 0.94), "train": (0.46, 0.86, 0.12, 0.94),
}


def main():
    out = sys.argv[1]
    view = sys.argv[2] if len(sys.argv) > 2 else "hero"
    samples = int(sys.argv[3]) if len(sys.argv) > 3 else 48
    width = int(sys.argv[4]) if len(sys.argv) > 4 else 1200
    height = int(sys.argv[5]) if len(sys.argv) > 5 else 750
    paper.clear()
    started = time.time()
    world.build()
    triangles = sum(sum(len(p.vertices) - 2 for p in o.data.polygons) for o in bpy.data.objects if o.type == "MESH")
    print(f"built {len(bpy.data.objects)} objects, {triangles} triangles in {time.time() - started:.1f} s")
    sky()
    moonlight()
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = samples
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 6
    scene.cycles.sample_clamp_indirect = 4
    scene.render.threads_mode = "FIXED"
    scene.render.threads = int(sys.argv[6]) if len(sys.argv) > 6 else 5
    scene.view_settings.view_transform = "AgX"
    scene.view_settings.look = "AgX - Medium High Contrast"
    scene.view_settings.exposure = 0.35
    scene.render.resolution_x, scene.render.resolution_y = width, height
    scene.render.filepath = out
    for name in view.split(","):
        if scene.camera:
            bpy.data.objects.remove(scene.camera)
        camera(name, width, height, AREAS.get(name, (0.0, 1.0, 0.0, 1.0)))
        if "," in view:
            scene.render.filepath = out.replace(".png", f"-{name}.png")
        switch(name)
        began = time.time()
        bpy.ops.render.render(write_still=True)
        print(f"{name}: {time.time() - began:.1f} s")


if __name__ == "__main__":
    main()
