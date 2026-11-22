"""Build the Relay 09 source scene, export GLBs and write matching Luna collision geometry."""

import math
import pathlib
import sys

import bmesh
import bpy
import numpy as np
from mathutils import Vector

DEMO = pathlib.Path(__file__).resolve().parents[1]
OUT = pathlib.Path(sys.argv[sys.argv.index("--") + 1]) if "--" in sys.argv else DEMO / "assets" / "relay"
OUT.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)

scene = bpy.context.scene
scene.world = bpy.data.worlds.new("Relay 09")
scene.world.color = (0.25, 0.31, 0.4)
parts = {}
colliders = []


def paint(name, color, metal=0.0, roughness=0.52, glow=0.0):
    material = bpy.data.materials.new(name)
    material.diffuse_color = (*color, 1.0)
    material.use_nodes = True
    shader = material.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (*color, 1.0)
    shader.inputs["Metallic"].default_value = metal
    shader.inputs["Roughness"].default_value = roughness
    shader.inputs["Emission Color"].default_value = (*color, 1.0)
    shader.inputs["Emission Strength"].default_value = glow
    return material


graphite = paint("Ceramic graphite", (0.035, 0.055, 0.073), 0.35)
steel = paint("Blue steel", (0.12, 0.19, 0.24), 0.64)
ivory = paint("Enamel", (0.58, 0.66, 0.64), 0.22)
concrete = paint("Cast concrete", (0.132, 0.17, 0.205), roughness=0.86)
tile = paint("Ceramic panels", (0.205, 0.26, 0.278), metal=0.08, roughness=0.68)
rust = paint("Safety orange", (0.69, 0.16, 0.025), 0.27)
teal = paint("Coolant teal", (0.025, 0.25, 0.24), 0.43)
mint = paint("Active coolant", (0.06, 0.88, 0.76), 0.1, glow=2.1)
amber = paint("Warning lamp", (1.0, 0.39, 0.065), 0.1, glow=2.3)
violet = paint("Lancer violet", (0.49, 0.25, 1.0), 0.18, glow=2.5)
red = paint("Warden plasma", (1.0, 0.08, 0.035), 0.25, glow=3.5)
rubber = paint("Rubber", (0.018, 0.024, 0.029), roughness=0.9)
alloy = paint("Machined steel", (0.37, 0.43, 0.49), 0.70, 0.38)
copper = paint("Anodized copper", (0.42, 0.14, 0.048), 0.63, 0.36)
ink = paint("Optical glass", (0.014, 0.032, 0.047), 0.52, 0.22)
cool_white = paint("Work light", (0.68, 0.87, 0.98), glow=1.8)


def texture(material, size, seed, grain, abrasion, normal_strength):
    """Make a small tileable base-color and normal map for a physical surface."""
    rng = np.random.default_rng(seed)
    y, x = np.mgrid[0:size, 0:size] * math.tau / size
    mottling = np.sin(3 * x + 2 * np.sin(4 * y)) * np.cos(2 * y - np.cos(5 * x))
    stipple = rng.random((size, size)) - 0.5
    scuffs = np.maximum(0.0, np.cos(67 * y + 3 * np.sin(6 * x)) - 0.88)
    scuffs *= np.maximum(0.0, np.sin(7 * x + 5 * y)) * 6.0
    detail = grain * stipple + abrasion * scuffs
    color = np.asarray(material.diffuse_color[:3]) * (1.0 + 0.16 * mottling + detail)[..., None]
    color = np.power(np.clip(color, 0, 1), 1 / 2.2)
    height = 0.06 * mottling + detail
    nx = (np.roll(height, 1, 1) - np.roll(height, -1, 1)) * normal_strength
    ny = (np.roll(height, 1, 0) - np.roll(height, -1, 0)) * normal_strength
    normal = np.stack((nx, ny, np.ones_like(nx)), axis=-1)
    normal = 0.5 + 0.5 * normal / np.linalg.norm(normal, axis=-1, keepdims=True)

    nodes = material.node_tree.nodes
    links = material.node_tree.links
    shader = nodes.get("Principled BSDF")
    for name, rgb, space in [("Albedo", color, "sRGB"), ("Normal", normal, "Non-Color")]:
        image = bpy.data.images.new(f"{material.name} {name}", size, size, alpha=False)
        image.colorspace_settings.name = space
        pixels = np.ones((size, size, 4), dtype=np.float32)
        pixels[:, :, :3] = rgb
        image.pixels.foreach_set(pixels.ravel())
        image.pack()
        node = nodes.new("ShaderNodeTexImage")
        node.image = image
        if name == "Albedo":
            links.new(node.outputs["Color"], shader.inputs["Base Color"])
        else:
            mapping = nodes.new("ShaderNodeNormalMap")
            links.new(node.outputs["Color"], mapping.inputs["Color"])
            links.new(mapping.outputs["Normal"], shader.inputs["Normal"])


TEXTURED = (concrete, tile, steel, ivory, graphite, rust, teal)
for index, material in enumerate(TEXTURED):
    floor = material in (concrete, tile)
    texture(material, 256, 112 + index, 0.18 if floor else 0.08, 0.07 if floor else 0.13, 0.39)


def blender(p):
    x, y, z = p
    return (x, -z, y)


def register(group, o, material):
    o.name = group
    o.data.materials.append(material)
    parts.setdefault(group, []).append(o)
    return o


def mesh(group, at, verts, faces, material, bevel=0, rotation=0, smooth=()):
    data = bpy.data.meshes.new(group)
    data.from_pydata([blender(v) for v in verts], [], faces)
    for index in smooth:
        data.polygons[index].use_smooth = True
    bm = bmesh.new()
    bm.from_mesh(data)
    bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces))
    if bevel:
        bmesh.ops.bevel(bm, geom=list(bm.edges), offset=bevel, segments=3, affect="EDGES", clamp_overlap=True)
    bm.to_mesh(data)
    bm.free()
    obj = bpy.data.objects.new(group, data)
    scene.collection.objects.link(obj)
    obj.location = blender(at)
    obj.rotation_euler.z = rotation
    return register(group, obj, material)


def prism(group, at, outline, height, material, bevel=0.02, rotation=0):
    count = len(outline)
    verts = [(x, height * side, z) for side in (-0.5, 0.5) for x, z in outline]
    faces = [tuple(reversed(range(count))), tuple(range(count, count * 2))]
    for i in range(count):
        j = (i + 1) % count
        faces.append((i, j, j + count, i + count))
    return mesh(group, at, verts, faces, material, bevel, rotation)


def block(group, at, size, material, bevel=0.06, solid=False, rotation=0):
    sx, sy, sz = size
    obj = prism(group, at, [(-sx / 2, -sz / 2), (sx / 2, -sz / 2),
                            (sx / 2, sz / 2), (-sx / 2, sz / 2)], sy, material, bevel, rotation)
    if solid:
        assert rotation == 0
        colliders.append((at, size))
    return obj


def lathe(group, at, profile, material, axis="y", sides=40, closed=False):
    """Revolve an axial profile. Closed profiles can form hollow collars and gaskets."""
    verts = []
    for axial, radius in profile:
        for i in range(sides):
            angle = i * math.tau / sides
            u, v = radius * math.cos(angle), radius * math.sin(angle)
            verts.append({"x": (axial, u, v), "y": (u, axial, v), "z": (u, v, axial)}[axis])
    faces = []
    rounded = []
    for j in range(len(profile) if closed else len(profile) - 1):
        following = (j + 1) % len(profile)
        for i in range(sides):
            k = (i + 1) % sides
            if profile[j][0] != profile[following][0]:
                rounded.append(len(faces))
            faces.append((j * sides + i, j * sides + k, following * sides + k, following * sides + i))
    if not closed:
        faces.append(tuple(reversed(range(sides))))
        faces.append(tuple(range(len(verts) - sides, len(verts))))
    return mesh(group, at, verts, faces, material, smooth=rounded)


def tube(group, at, radius, length, material, axis="y", sides=32, inner=None):
    tip = radius if inner is None else inner
    return lathe(group, at, [(-length / 2, radius), (length / 2, tip)], material, axis, sides)


def collar(group, at, radius, depth, material, axis="y", wall=0.11, sides=40):
    half = depth / 2
    shoulder = min(depth * 0.23, wall * 0.35)
    profile = [(-half, radius - shoulder), (-half + shoulder, radius),
               (half - shoulder, radius), (half, radius - shoulder),
               (half, radius - wall), (-half, radius - wall)]
    return lathe(group, at, profile, material, axis, sides, closed=True)


def sphere(group, at, size, material, subdivisions=2):
    bpy.ops.mesh.primitive_ico_sphere_add(subdivisions=subdivisions, radius=1, location=blender(at))
    obj = bpy.context.object
    obj.scale = blender((size[0], size[1], -size[2]))
    register(group, obj, material)


def sign(group, at, body, size, material=ivory, floor=False):
    curve = bpy.data.curves.new(body, type="FONT")
    curve.body = body
    curve.align_x = "CENTER"
    curve.size = size
    obj = bpy.data.objects.new(body, curve)
    scene.collection.objects.link(obj)
    obj.location = blender(at)
    obj.rotation_euler.x = 0 if floor else math.pi / 2
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target="MESH")
    register(group, bpy.context.object, material)


def deck():
    block("Deck", (0, -0.31, 0), (72, 0.6, 56), concrete, solid=True)
    for x in range(-32, 36, 8):
        for z in range(-24, 28, 8):
            block("Deck", (x, -0.031, z), (7.94, 0.046, 7.94), tile if (x + z) % 24 else concrete, bevel=0.01)
    for x, light in [(-23.5, mint), (-5.9, mint), (5.9, amber), (23.5, amber)]:
        block("Deck", (x, 0.002, 0), (0.78, 0.025, 53), graphite, bevel=0)
        for rail in (-0.34, 0.34):
            block("Deck", (x + rail, 0.013, 0), (0.065, 0.035, 53), alloy, bevel=0)
        for z in range(-26, 27):
            block("Deck", (x, 0.019, z), (0.56, 0.026, 0.10), graphite if z % 6 else light, bevel=0.006)
        for z in range(-24, 25, 4):
            block("Deck", (x + 0.57, 0.009, z), (0.11, 0.023, 1.5), ivory, bevel=0)
    for x, z, label in [(0, 19.25, "INTAKE"), (0, -18, "CORE"), (-25.7, 9.5, "COOLANT"), (25.7, 9.5, "CARGO")]:
        sign("Deck", (x, 0.03, z), label, 0.78, ivory, floor=True)
    for x in (-3.6, 3.6):
        for z in (-21.6, 20., 22.4):
            block("Deck", (x, 0.016, z), (2.18, 0.021, 0.094), rust, bevel=0)
            for i in range(6):
                block("Deck", (x - 0.91 + i * 0.36, 0.011, z - 0.34), (0.11, 0.021, 0.63),
                      rust, bevel=0, rotation=-0.51)
    for x in (-3.4, 3.4):
        for z in (-11., 4.1, 11.4, 17.8):
            block("Deck", (x, 0.006, z), (1.36, 0.024, 0.72), graphite, bevel=0.016)
            for a in range(8):
                block("Deck", (x - 0.55 + a * 0.158, 0.021, z), (0.052, 0.012, 0.60), alloy, bevel=0.003)


def outer_shell():
    block("North wall", (0, 2.8, -28), (72, 5.6, 0.9), graphite, solid=True)
    block("South wall", (0, 2.4, 28), (72, 4.8, 0.9), graphite, solid=True)
    for side, name in [(-1, "West wall"), (1, "East wall")]:
        x = side * 36
        block(name, (x, 2.8, 0), (0.9, 5.6, 56), steel, solid=True)
        for z in range(-24, 25, 6):
            block(name, (x - side * 0.61, 2.28, z), (0.35, 4.48, 4.6), concrete)
            block(name, (x - side * 0.85, 4.66, z), (0.22, 0.18, 4.5), mint if side < 0 else amber)
            block(name, (x - side * 0.58, 3.36, z + 2.56), (0.76, 6.75, 0.58), ivory)
        tube(name, (x - 0.85 * side, 5.36, 0), 0.36, 55, teal if side < 0 else rust, axis="z")
        tube(name, (x - 0.85 * side, 6.03, 0), 0.21, 55, graphite, axis="z")
    for name, z, direction in [("North wall", -28, 1), ("South wall", 28, -1)]:
        for x in range(-33, 34, 6):
            block(name, (x, 3.0, z + direction * 0.46), (0.54, 6.0, 1.16), steel)
            block(name, (x + 1.55, 4.6, z + direction * 0.57), (2.65, 0.09, 0.16), amber if direction == 1 else mint)
        block(name, (0, 5.15, z + direction * 0.4), (70, 0.36, 0.72), ivory)
    block("North wall", (0, 3.14, -27.44), (13, 5.8, 0.36), steel)
    block("North wall", (0, 4.92, -27.19), (12, 0.11, 0.1), amber)
    sign("North wall", (0, 3.65, -27.18), "WARDEN VAULT", 0.72)


def platform(side):
    group = "West gantry" if side < 0 else "East gantry"
    x = side * 22
    block(group, (x, 1.28, -10), (13, 2.56, 14), graphite, solid=True)
    block(group, (x, 2.56, -10), (13.2, 0.22, 14.2), steel, solid=True)
    for i in range(8):
        h = (i + 1) * (2.66 / 8)
        block(group, (x, h / 2, 4 - i), (5.6, h, 1.05), concrete, bevel=0.04, solid=True)
        block(group, (x, h + 0.016, 4.44 - i), (5.46, 0.038, 0.09), rust, bevel=0.01)
    for edge in (-1, 1):
        rail_x = x + edge * 6.45
        for z in (-16.8, -12.5, -8.3, -3.2):
            block(group, (rail_x, 3.09, z), (0.12, 0.96, 0.12), ivory)
        block(group, (rail_x, 3.48, -10), (0.14, 0.13, 13.9), ivory)
        block(group, (rail_x, 2.59, -10), (0.08, 0.046, 14.0), mint if side < 0 else amber)
    for z in (-14, -9):
        x2 = x + 3.8 * side
        block(group, (x2, 3.39, z), (2.3, 1.43, 2.6), steel, solid=True)
        block(group, (x2, 4.15, z), (2.12, 0.12, 2.24), ivory)
    sign(group, (x, 2.71, -6.4), "MAINTENANCE", 0.63, floor=True)


def reactor():
    g = "Reactor"
    block(g, (0, 0.37, -6), (7.5, 0.74, 7.16), graphite, solid=True)
    block(g, (0, 3.41, -6), (4.54, 6.78, 4.54), graphite, bevel=0.46, solid=True)
    lathe(g, (0, 0, -6), [(0.57, 3.82), (0.82, 3.82), (1.07, 3.36),
                         (1.83, 3.18), (2.05, 2.70), (6.80, 2.54), (7.17, 3.04),
                         (7.72, 3.04), (8.25, 2.61), (8.73, 1.49)], steel, sides=48)
    for y, radius, mat in [(0.83, 3.86, alloy), (1.1, 3.4, graphite), (1.70, 3.30, teal),
                           (2.02, 2.96, alloy), (3.14, 2.81, graphite), (5.16, 2.83, graphite),
                           (6.95, 3.03, alloy), (7.33, 3.16, teal), (7.48, 3.16, mint),
                           (7.85, 2.98, graphite)]:
        collar(g, (0, y, -6), radius, 0.20, mat, wall=0.25, sides=48)
    for i in range(12):
        angle = i * math.tau / 12
        c, s = math.cos(angle), math.sin(angle)
        x, z = 2.74 * c, -6 + 2.74 * s
        block(g, (x, 4.37, z), (0.34, 4.71, 0.63), graphite, bevel=0.09, rotation=-angle)
        for y in (2.05, 3.26, 5.06, 6.59):
            block(g, (x, y, z), (0.49, 0.22, 0.73), alloy, bevel=0.04, rotation=-angle)
        block(g, (2.61 * c, 4.18, -6 + 2.61 * s), (0.20, 3.68, 1.02), ink, rotation=-angle)
        for y in (2.75, 5.54):
            tube(g, (2.65 * c, y, -6 + 2.65 * s), 0.12, 1.25, mint, sides=16)
        block(g, (3.12 * c, 0.43, -6 + 3.12 * s), (1.02, 0.57, 0.59), alloy, rotation=-angle)
    block(g, (0, 3.24, -3.10), (3.32, 0.99, 0.36), ivory, bevel=0.10)
    block(g, (0, 3.24, -2.901), (2.93, 0.62, 0.13), graphite, bevel=0.06)
    sign(g, (0, 3.09, -2.824), "RELAY 09", 0.50, cool_white)
    for y in (8.64, 8.91, 9.48):
        collar(g, (0, y, -6), 1.46, 0.18, mint if y == 8.91 else alloy)
    tube(g, (0, 9.08, -6), 1.24, 1.23, ink, sides=48)
    for x in (-1.03, 1.03):
        tube(g, (x, 9.02, -6), 0.31, 1.28, copper)
        tube(g, (x, 9.82, -6), 0.16, 0.5, cool_white)
    for x in (-10.0, 10.0):
        for z in (-16.0, 4.0):
            g = "Conduits"
            block(g, (x, 2.89, z), (1.42, 5.78, 1.42), graphite, bevel=0.17, solid=True)
            block(g, (x, 0.22, z), (2.28, 0.44, 2.28), graphite)
            for side in (-1, 1):
                block(g, (x + side * 0.53, 2.89, z + 0.74), (0.20, 5.13, 0.14), alloy)
                block(g, (x + side * 0.51, 4.31, z + 0.84), (0.11, 1.44, 0.063), mint)
            block(g, (x, 2.9, z + 0.81), (0.54, 3.68, 0.19), steel)
            for y in (0.61, 1.91, 4.97, 5.60):
                block(g, (x, y, z), (1.75, 0.21, 1.72), alloy)
        tube(g, (x, 5.7, -6), 0.26, 20, teal, axis="z")
        for z in range(-16, 5, 2):
            collar(g, (x, 5.7, z), 0.31, 0.22, alloy, axis="z", wall=0.09)
        for offset, material in [(0.0, teal), (0.65, copper)]:
            tube(g, (x / 2, 5.76 + offset * 0.35, -6 + offset), 0.27, 10, material, axis="x")
            for shift in (0.32, 0.54, 0.76):
                collar(g, (x * shift, 5.76 + offset * 0.35, -6 + offset), 0.32, 0.22,
                       graphite, axis="x", wall=0.085)
    for x, z in [(-14, 12), (14, 12), (-12, -15), (12, -15), (-30, 19), (30, 19),
                 (-9, 19), (9, 19), (-29, -20), (29, -20), (-15, 2), (15, 2)]:
        g = "Equipment"
        block(g, (x, 0.9, z), (3.5, 1.8, 2.0), graphite, bevel=0.19, solid=True)
        block(g, (x, 1.74, z), (3.56, 0.17, 2.13), alloy)
        block(g, (x - 0.6, 0.91, z + 1.008), (1.62, 1.34, 0.12), rust if x > 0 else teal)
        block(g, (x + 0.7, 0.96, z + 1.01), (0.76, 1.26, 0.13), steel)
        for y in (0.74, 0.88, 1.02, 1.16):
            block(g, (x + 0.71, y, z + 1.09), (0.53, 0.062, 0.04), ink, bevel=0.013)
        for offset in (-0.28, 0.0, 0.28):
            block(g, (x - 0.56 + offset, 1.23, z + 1.10), (0.16, 0.034, 0.04), amber, bevel=0.01)
        for shift in (-1.44, 1.44):
            block(g, (x + shift, 0.76, z), (0.24, 1.50, 2.11), alloy)
    for x in (-7.5, 7.5):
        block("Arrival", (x, 2.65, 23), (1.2, 5.3, 1.15), ivory, solid=True)
        block("Arrival", (x, 2.48, 22.37), (0.40, 4.1, 0.13), mint)
    block("Arrival", (0, 5.27, 23), (16.6, 0.72, 1.28), steel)
    for i in range(18):
        block("Arrival", (-4.25 + i * 0.5, 4.89, 23), (0.26, 0.07, 0.9), mint)
    sign("Arrival", (0, 4.56, 23.65), "RELAY NINE", 0.82, ivory)


def service_bays():
    for side, title, accent in [(-1, "WEST SERVICE", mint), (1, "EAST SERVICE", amber)]:
        x = side * 30.4
        group = title.title()
        # Both ends stay open as a second ground-level route around the raised gantry.
        for z in (-5.5, 4.0, 13.5):
            block(group, (x - side * 1.75, 2.34, z), (0.5, 4.68, 0.65), graphite, solid=True)
            block(group, (x + side * 4.18, 2.34, z), (0.58, 4.68, 0.62), steel, solid=True)
            block(group, (x + side * 1.18, 4.65, z), (6.52, 0.35, 0.67), ivory)
        block(group, (x + side * 1.15, 4.86, 4), (6.45, 0.21, 20.4), graphite, solid=True)
        for z in (-5, -1, 3, 7, 11, 14):
            block(group, (x + side * 1.15, 4.63, z), (4.9, 0.10, 0.27), accent)
        block(group, (x + side * 1.3, 4.54, 14.35), (6.27, 0.96, 0.26), steel)
        sign(group, (x + side * 1.3, 4.34, 14.50), title, 0.47)
        for z in (-1, 8.5):
            for i in range(3):
                at = (side * 34.14, 0.78, z + i * 1.16)
                block(group, at, (1.03, 1.55, 1.01), steel, solid=True)
                block(group, (side * 33.58, 0.96, z + i * 1.16), (0.25, 0.41, 0.66), graphite)
                block(group, (side * 33.4, 1.03, z + i * 1.16), (0.15, 0.07, 0.28), accent)
        for z in (-15.0, 17.0):
            tube(group, (side * 34.3, 1.7, z), 0.42, 3.35, rust if side > 0 else teal)
            for h in (0.34, 1.60, 3.21):
                tube(group, (side * 34.3, h, z), 0.51, 0.18, graphite)
    group = "Crosswalk"
    block(group, (0, 2.56, -15.9), (31.0, 0.24, 2.65), steel, solid=True)
    for side in (-1, 1):
        z = -15.9 + side * 1.28
        block(group, (0, 2.78, z), (31.0, 0.13, 0.1), mint if side < 0 else ivory)
        block(group, (0, 3.53, z), (30.9, 0.13, 0.12), ivory)
        for x in range(-14, 15, 2):
            block(group, (x, 3.13, z), (0.13, 0.82, 0.14), steel)
    for x in (-12, -5, 5, 12):
        block(group, (x, 1.19, -16.0), (0.45, 2.39, 0.46), graphite)
    for x in range(-14, 15):
        block(group, (x, 2.7, -14.82), (0.5, 0.043, 0.18), rust, bevel=0.02)


def beam(group, start, end, width, material):
    a, b = map(lambda p: Vector(blender(p)), (start, end))
    span = b - a
    center = [(x + y) / 2 for x, y in zip(start, end)]
    obj = block(group, center, (width, span.length, width), material, bevel=width * 0.16)
    obj.rotation_mode = "QUATERNION"
    obj.rotation_quaternion = span.to_track_quat("Z", "Y")


def gallery(side):
    west = side < 0
    group = "Coolant gallery" if west else "Logistics mezzanine"
    accent = mint if west else amber
    x, z = 26.6 * side, 15.5
    for n in range(10):
        height = (n + 1) * 0.32
        step_x = side * (15.9 + n * 0.60)
        block(group, (step_x, height / 2, z), (0.60, height, 4.1), steel, bevel=0.04, solid=True)
        block(group, (step_x - side * 0.246, height + 0.018, z), (0.076, 0.039, 3.76),
              accent if n % 3 == 0 else alloy, bevel=0.008)
    block(group, (x, 3.03, z), (10.0, 0.34, 9.2), graphite, bevel=0.11, solid=True)
    block(group, (x, 3.14, z), (9.81, 0.13, 9.04), tile, bevel=0.048)
    for dx in (-4.30, 4.3):
        for dz in (-3.83, 3.83):
            at = (x + dx, 1.90, z + dz)
            block(group, at, (0.47, 3.80, 0.48), steel, bevel=0.10, solid=True)
            block(group, (at[0], 0.18, at[2]), (0.84, 0.36, 0.82), alloy)
            beam(group, (at[0], 2.17, at[2]), (at[0] - math.copysign(1.51, dx), 3.00, at[2]), 0.17, alloy)
    for dz in (-4.42, 4.42):
        block(group, (x, 3.16, z + dz), (9.80, 0.29, 0.23), alloy)
        block(group, (x, 3.85, z + dz), (9.70, 0.13, 0.11), steel)
        block(group, (x, 3.06, z + dz * 1.025), (9.55, 0.05, 0.050), accent, bevel=0.012)
        for dx in (-4.70, -2.35, 0., 2.35, 4.70):
            block(group, (x + dx, 3.56, z + dz), (0.11, 0.82, 0.16), alloy)
    block(group, (x, 0.019, z), (8.7, 0.042, 0.29), alloy, bevel=0.02)
    for i in range(6):
        block(group, (x - 3.7 + 1.48 * i, 2.84, z), (0.66, 0.13, 0.48), cool_white)
    block(group, (x, 3.28, 20.25), (6.40, 0.48, 0.27), graphite)
    sign(group, (x, 3.17, 20.40), "COOLANT GALLERY" if west else "CARGO MEZZANINE", 0.27, cool_white)

    for n in range(3):
        tank_x = x + side * (3.29 if west else 2.86)
        tank_z = 11.89 + n * 1.72
        if west:
            lathe(group, (tank_x, 3.18, tank_z), [(0., 0.52), (0.24, 0.63), (2.0, 0.63),
                                                (2.29, 0.48), (2.44, 0.24)], teal)
            colliders.append(((tank_x, 4.30, tank_z), (1.08, 2.24, 1.08)))
            for y in (3.55, 4.74, 5.01):
                collar(group, (tank_x, y, tank_z), 0.70, 0.23, alloy, wall=0.16)
            block(group, (tank_x - side * 0.63, 4.43, tank_z), (0.12, 0.92, 0.15), mint)
            tube(group, (tank_x, 5.62, tank_z), 0.19, 0.39, copper)
        else:
            block(group, (tank_x, 3.89, tank_z), (1.52, 1.35, 1.45), rust, bevel=0.11, solid=True)
            for dx in (-0.56, 0.56):
                block(group, (tank_x + dx, 3.89, tank_z), (0.13, 1.43, 1.54), alloy)
            for y in (3.62, 3.87, 4.12):
                block(group, (tank_x, y, tank_z + 0.74), (0.82, 0.12, 0.055), graphite)

    for dz in (-3.81, 3.81):
        top = 7.6 if west else 6.52
        block(group, (x, top, z + dz), (10.2, 0.3, 0.31), alloy, bevel=0.1)
        for dx in (-4.3, 4.3):
            beam(group, (x + dx, 3.16, z + dz), (x + dx * 0.88, top, z + dz), 0.36, steel)
        for dx in (-3.35, 0, 3.35):
            beam(group, (x + dx - 1.25, top, z + dz), (x + dx, top - 0.68, z + dz), 0.21, alloy)
            beam(group, (x + dx, top - 0.68, z + dz), (x + dx + 1.25, top, z + dz), 0.21, alloy)
            block(group, (x + dx, top - 0.72, z + dz), (2.52, 0.09, 0.18), accent)
        if not west:
            block(group, (x, top + 0.17, z + dz * 0.54), (10.3, 0.17, 4.25), graphite, bevel=0.08)
    if west:
        for dx in (-3.70, -2.77):
            tube(group, (x + dx, 6.92, z), 0.32, 9.10, teal, "z")
            for offset in (-3.66, -1.94, 0.0, 2.58, 4.03):
                collar(group, (x + dx, 6.92, z + offset), 0.40, 0.22, alloy, "z")


def overhead():
    group = "Intake truss"
    for z in (9.0, 24.55):
        for x in (-12.4, 12.4):
            block(group, (x, 4.64, z), (0.91, 9.28, 0.94), graphite, bevel=0.17, solid=True)
            block(group, (x, 0.51, z), (1.85, 1.02, 1.85), alloy)
            block(group, (x, 6.11, z + 0.50), (0.41, 4.93, 0.12), alloy)
            block(group, (x, 5.92, z + 0.57), (0.15, 2.52, 0.075), mint if x < 0 else amber)
            beam(group, (x, 6.74, z), (x * 0.78, 8.86, z), 0.53, steel)
        for y in (8.74, 10.06):
            block(group, (0, y, z), (24.9, 0.28, 0.86), alloy if y < 9.0 else steel)
        for i in range(8):
            x = (i - 3.5) * 2.98
            s = -1 if i % 2 == 0 else 1
            beam(group, (x - 1.41, 9.40 - s * 0.63, z), (x + 1.41, 9.40 + s * 0.63, z), 0.28, steel)
            block(group, (x, 8.54, z), (1.76, 0.09, 0.46), cool_white)
    for x in (-11.6, 11.6):
        tube(group, (x, 8.26, 16.8), 0.27, 15.7, copper, "z")
        for z in (10.1, 13.4, 16.7, 20.0, 23.3):
            collar(group, (x, 8.26, z), 0.34, 0.26, graphite, "z")


def vault_and_skyline():
    for x in (-11.5, 11.5):
        group = "Vault"
        block(group, (x, 2.37, -25.35), (5.5, 4.73, 4.45), graphite, solid=True)
        block(group, (x, 4.8, -25.35), (6.1, 0.46, 4.68), steel)
        block(group, (x, 3.25, -23.02), (3.9, 1.24, 0.3), steel)
        sign(group, (x, 3.04, -22.83), "COOLANT STACK", 0.32)
        for n in range(4):
            vx = x - 1.42 + n * 0.93
            tube(group, (vx, 1.65, -22.85), 0.22, 2.48, rust)
            tube(group, (vx, 2.91, -22.85), 0.25, 0.13, amber)
    for z in (-25.0, -19.0):
        for x in (-4.0, 4.0):
            block("Vault", (x, 0.021, z), (0.6, 0.042, 3.5), rust, bevel=0.022)
    for i, (x, z, h) in enumerate([(-43, -24, 16), (-51, -45, 22), (-24, -46, 17),
                                   (0, -48, 20), (21, -44, 14), (43, -37, 19), (49, -12, 14)]):
        group = "Skyline"
        block(group, (x, h * 0.31, z), (8, h * 0.62, 8), graphite)
        for side in (-1, 1):
            tube(group, (x + side * 2.45, h / 2, z), 1.6, h, steel, sides=12)
            for y in (h * 0.39, h * 0.84, h * 0.94):
                tube(group, (x + side * 2.45, y, z), 1.74, 0.29, ivory, sides=12)
            tube(group, (x + side * 2.45, h + 0.27, z), 0.38, 0.5, amber if i % 2 else mint, sides=8)
        block(group, (x, h * 0.8, z + 1.95), (7.2, 0.65, 0.78), teal)
    for x in (-33., 33.):
        tube("Skyline", (x, 8.0, -35.0), 0.53, 27, graphite, axis="x")
        block("Skyline", (x, 8.7, -33.1), (9, 0.31, 3), rust)
    group = "Vault bulkhead"
    for side in (-1, 1):
        x = side * 6.65
        block(group, (x, 4.37, -26.7), (2.50, 8.73, 2.48), graphite, bevel=0.24, solid=True)
        for y in (2.39, 3.52, 4.65, 5.78, 6.91):
            block(group, (x, y, -25.34), (1.56, 0.43, 0.28), steel, bevel=0.14)
            block(group, (x, y + 0.19, -25.165), (0.84, 0.078, 0.07), amber, bevel=0.02)
        beam(group, (side * 5.85, 6.7, -26.5), (side * 3.71, 9.06, -26.5), 0.86, alloy)
    block(group, (0, 8.91, -26.5), (9.08, 1.42, 1.81), graphite, bevel=0.20)
    block(group, (0, 8.56, -25.54), (7.88, 0.089, 0.19), amber)
    sign(group, (0., 8.96, -25.55), "WARDEN VAULT", 0.59, cool_white)
    for x in (-3.5, -2.44, -1.38, 1.38, 2.44, 3.5):
        block(group, (x, 2.48, -27.31), (0.85, 4.6, 0.29), steel)
        block(group, (x, 3.38, -27.12), (0.51, 1.79, 0.11), ink)
    for x in (-35., 30.):
        block("Skyline", (x, 14.1, -52.0), (11., 28.1, 11.), graphite, bevel=0.48)
        block("Skyline", (x, 21.0, -46.0), (9.4, 11.4, 1.2), steel, bevel=0.21)
        for height in (15.6, 18.2, 21.5, 24.6):
            block("Skyline", (x, height, -45.33), (8.1, 0.21, 0.25), alloy)
            for offset in (-2.6, 0., 2.6):
                block("Skyline", (x + offset, height - 0.34, -45.33), (1.45, 0.085, 0.23), amber)


def test_deck():
    group = "Systems deck"
    block(group, (47, -0.31, 7), (21.5, 0.62, 24), concrete, solid=True)
    for x in (38, 56):
        block(group, (x, 0.51, 7), (0.6, 1.02, 22), steel, solid=True)
        block(group, (x, 0.92, 7), (0.63, 0.14, 21.9), mint)
    block(group, (47, 2.8, -3.7), (19, 5.6, 0.53), steel, solid=True)
    block(group, (47, 4.91, -3.37), (16, 0.09, 0.11), mint)
    sign(group, (47, 3.52, -3.38), "SYSTEMS DECK", 0.80)
    for i in range(8):
        block(group, (40 + i * 2, 2.31, -3.38), (0.46, 2.64, 0.15), ivory)
    for x in range(40, 55, 2):
        block(group, (x, 0.023, 14.6), (0.69, 0.047, 0.18), rust, bevel=0.019)


def lens(group, at, radius, accent):
    collar(group, at, radius, radius * 0.47, alloy, "z", wall=radius * 0.20)
    front = (at[0], at[1], at[2] - radius * 0.12)
    collar(group, front, radius * 0.81, radius * 0.30, accent, "z", wall=radius * 0.095)
    lathe(group, at, [(-radius * 0.13, radius * 0.50), (-radius * 0.08, radius * 0.70),
                     (radius * 0.10, radius * 0.72)], ink, "z")


def thruster(group, at, radius, depth, accent):
    profile = [(-depth * 0.53, radius * 0.76), (-depth * 0.37, radius), (depth * 0.20, radius),
               (depth * 0.50, radius * 0.85), (depth * 0.50, radius * 0.68), (-depth * 0.53, radius * 0.59)]
    lathe(group, at, profile, graphite, sides=32, closed=True)
    collar(group, (at[0], at[1] - depth * 0.34, at[2]), radius * 1.025, depth * 0.21, alloy, wall=radius * 0.17)
    tube(group, (at[0], at[1] - depth * 0.32, at[2]), radius * 0.59, depth * 0.10, accent)


def operator():
    g = "Operator"
    block(g, (0, -0.08, 0.015), (0.75, 0.66, 0.54), graphite, bevel=0.16)
    prism(g, (0, 0.01, -0.19), [(-.41, .15), (-.30, -.16), (.30, -.16), (.41, .15)], .37, ivory, .07)
    block(g, (0, 0.36, -0.03), (0.51, 0.39, 0.51), steel, bevel=0.14)
    block(g, (0, 0.367, -0.28), (0.432, 0.15, 0.069), ink, bevel=0.035)
    block(g, (0, 0.385, -0.313), (0.328, 0.034, 0.032), mint, bevel=0.01)
    for side in (-1, 1):
        x = side * 0.46
        tube(g, (x, 0.053, 0.0), 0.16, 0.23, rubber, "x")
        prism(g, (x, 0.10, 0.025), [(-.15, .16), (-.13, -.22), (.09, -.18), (.15, .08)], .29,
              ivory, .038, rotation=side * 0.34)
        block(g, (x, -0.247, -0.028), (0.21, 0.49, 0.22), graphite, bevel=0.064)
        block(g, (x, -0.25, -0.158), (0.15, 0.30, 0.081), steel, bevel=0.038)
        thruster(g, (side * 0.23, -0.35, 0.22), 0.16, 0.28, mint)
        block(g, (side * .24, -.38, -.13), (.32, .34, .39), steel, bevel=.085)
        block(g, (side * .24, -.48, -.295), (.23, .08, .065), alloy, bevel=.024)


def sentinel():
    g = "Sentinel"
    block(g, (0, -0.04, 0.108), (1.04, .55, .76), graphite, bevel=.16)
    prism(g, (0, .16, -.034), [(-.51, .18), (-.42, -.33), (-.30, -.39), (.31, -.39),
                               (.44, -.26), (.51, .22), (.33, .44), (-.35, .44)], .247, ivory, .055)
    prism(g, (0, .02, -.269), [(-.40, .12), (-.31, -.20), (.30, -.20), (.41, .12)], .30, ink, .04)
    lens(g, (0, .035, -.462), .156, amber)
    for side in (-1, 1):
        x = side * .52
        block(g, (x, -.11, .035), (.286, .35, .67), steel, bevel=.084)
        collar(g, (x, -.078, -.314), .155, .14, copper, "z", wall=.041)
        lens(g, (x, -.078, -.406), .112, amber)
        for z in (.005, .092, .179, .266):
            block(g, (x, .068, z), (.18, .045, .042), graphite, bevel=.008)
        block(g, (side * .319, .295, .06), (.086, .024, .32), rust, bevel=.006, rotation=side * .11)
    thruster(g, (0, -.281, .088), .283, .283, amber)


def skimmer():
    g = "Skimmer"
    prism(g, (0, 0, .032), [(-.39, .32), (-.27, -.37), (0, -.62), (.27, -.37), (.39, .32),
                            (.21, .55), (-.21, .55)], .30, graphite, .062)
    prism(g, (0, .132, .052), [(-.32, .24), (0, -.49), (.32, .24), (.14, .43), (-.14, .43)],
          .128, teal, .039)
    lens(g, (0, .02, -.509), .118, mint)
    for side in (-1, 1):
        outline = [(side * x, z) for x, z in [(.23, -.32), (.48, -.14), (.96, .36), (.90, .59), (.45, .49), (.25, .26)]]
        prism(g, (0, -.005, 0), outline, .122, teal, .033)
        x = side * .69
        thruster(g, (x, -.044, .315), .26, .225, mint)
        collar(g, (x, .06, .315), .259, .055, alloy, wall=.042)
        beam(g, (side * .30, .073, -.27), (side * .77, .073, .22), .032, cool_white)
        beam(g, (side * .24, .165, .23), (side * .35, .37, .43), .06, steel)
        block(g, (side * .35, .372, .445), (.058, .049, .12), mint, bevel=.012)


def lancer():
    g = "Lancer"
    prism(g, (0, -.025, .04), [(-.34, .26), (-.28, -.27), (-.16, -.52), (.16, -.52),
                               (.28, -.27), (.34, .26), (.22, .54), (-.22, .54)], .48, steel, .075)
    block(g, (0, .245, .11), (.41, .24, .55), ink, bevel=.075)
    block(g, (0, .247, -.17), (.31, .145, .09), violet, bevel=.037)
    for side in (-1, 1):
        x = side * .28
        block(g, (x, -.062, -.48), (.158, .23, 1.06), graphite, bevel=.06)
        block(g, (x + side * .057, -.03, -.55), (.085, .088, .93), alloy, bevel=.024)
        block(g, (x, .058, -.54), (.046, .031, .84), violet, bevel=.009)
        collar(g, (x, -.024, -.984), .098, .132, ink, "z", wall=.029)
        beam(g, (side * .17, .229, .398), (side * .29, .55, .47), .057, alloy)
        block(g, (side * .282, .524, .468), (.058, .11, .058), violet, bevel=.012)
    lens(g, (0, .11, -.358), .114, violet)
    thruster(g, (0, -.285, .26), .26, .28, violet)


def warden():
    g = "Warden"
    prism(g, (0, .02, .094), [(-.69, .31), (-.63, -.39), (-.35, -.63), (.35, -.63),
                              (.63, -.39), (.69, .31), (.39, .59), (-.39, .59)], .72, graphite, .14)
    prism(g, (0, .32, -.016), [(-.59, .14), (-.34, -.38), (.34, -.38), (.59, .14),
                               (.35, .51), (-.35, .51)], .30, steel, .083)
    collar(g, (0, .10, -.521), .324, .215, copper, "z", wall=.075, sides=56)
    lens(g, (0, .102, -.637), .243, red)
    lens(g, (0, -.233, -.525), .112, amber)
    for side in (-1, 1):
        x = side * .70
        prism(g, (x, .01, .056), [(side * a, z) for a, z in [(-.21, -.23), (-.10, -.61), (.25, -.48),
                                                             (.37, -.19), (.34, .44), (-.17, .55)]], .54, steel, .093)
        block(g, (x + side * .186, .264, .10), (.21, .20, .69), copper, bevel=.047, rotation=side * .08)
        for z in (-.27, -.09, .09, .27):
            block(g, (x + side * .20, .379, z), (.13, .043, .069), red, bevel=.009)
        collar(g, (x + side * .07, -.079, -.449), .226, .23, graphite, "z", wall=.053)
        lens(g, (x + side * .07, -.079, -.569), .152, red)
        thruster(g, (x + side * .055, -.274, .234), .239, .34, amber)
        beam(g, (side * .38, .427, .32), (side * .43, .706, .45), .105, alloy)
        block(g, (side * .43, .70, .454), (.105, .085, .156), red, bevel=.018)
    for i in range(6):
        block(g, (-.30 + .12 * i, .476, .033), (.036, .079, .36), alloy, bevel=.014)
    thruster(g, (0, -.39, .058), .36, .36, red)


def emitters():
    styles = [("Emitter", mint, ivory, .37, .80, 1), ("SentinelEmitter", amber, ivory, .44, .65, 2),
              ("SkimmerEmitter", mint, teal, .33, .67, 1), ("LancerEmitter", violet, steel, .28, .97, 2),
              ("BossEmitter", red, copper, .53, .86, 3)]
    for g, accent, armor, width, length, ports in styles:
        block(g, (0, -.009, -.005), (width, .278, length), graphite, bevel=.057)
        prism(g, (0, .105, 0), [(-width * .49, length * .42), (-width * .44, -length * .30),
                                (-width * .30, -length * .48), (width * .30, -length * .48),
                                (width * .44, -length * .30), (width * .49, length * .42)], .126, armor, .039)
        block(g, (0, -.133, .072), (width * .65, .18, .38), rubber, bevel=.050)
        block(g, (0, -.196, .21), (width * .81, .123, .27), steel, bevel=.047)
        block(g, (0, .186, .089), (width * .68, .072, .218), steel, bevel=.029)
        block(g, (0, .203, .204), (width * .55, .046, .024), ink, bevel=.010)
        for tick in range(5):
            x = width * (tick - 2) * .089
            block(g, (x, .205, .218), (width * .047, .022, .011), accent, bevel=.003)
        for side in (-1, 1):
            x = side * width * .46
            block(g, (x, .039, -.087), (.041, .092, length * .72), alloy, bevel=.018)
            block(g, (x, .094, -.137), (.027, .034, length * .51), accent, bevel=.008)
            for z in (-.118, -.059, 0., .059, .118):
                block(g, (x * 1.095, -.037, z + .078), (.022, .086, .030), rubber, bevel=.005)
            collar(g, (x * 1.05, .028, .275), .05, .033, steel, axis="x", wall=.014, sides=24)
        for i in range(ports):
            x = width * (i - (ports - 1) / 2) / ports
            radius = width * .29 if ports == 1 else width * .34 / ports
            lens(g, (x, .043, -length * .50), radius, accent)
        block(g, (0, .162, -length * .315), (width * .26, .112, .115), graphite, bevel=.022)
        block(g, (0, .224, -length * .316), (width * .093, .033, .055), accent, bevel=.009)


def equipment():
    for model in (operator, sentinel, skimmer, lancer, warden, emitters):
        model()
    block("Cargo", (0, 0, 0), (0.94, 0.94, 0.94), teal, bevel=0.12)
    for x in (-0.35, 0.35):
        block("Cargo", (x, 0, 0), (0.16, 0.98, 0.99), graphite, bevel=0.073)
        block("Cargo", (x, 0.49, 0), (0.078, 0.027, 0.67), alloy, bevel=0.01)
    block("Cargo", (0, 0, 0.453), (0.52, 0.48, 0.095), ink, bevel=0.06)
    for x in (-0.13, 0.0, 0.13):
        block("Cargo", (x, 0.10, 0.501), (0.075, 0.059, 0.032), amber, bevel=0.012)
    tube("Beam", (0, 0, 0), 0.5, 1, ivory, sides=12)
    bpy.ops.mesh.primitive_torus_add(major_radius=0.47, minor_radius=0.025, major_segments=48, minor_segments=6)
    register("Ring", bpy.context.object, ivory)
    sphere("Impact", (0, 0, 0), (1, 1, 1), ivory, subdivisions=1)


def flatten(group, objects, uv_scale):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    bpy.ops.object.join()
    obj = bpy.context.object
    obj.name = group
    obj.data.name = group
    obj.data.update()
    uv = obj.data.uv_layers.new(name="Surface UV").uv
    coords = [obj.matrix_world @ vertex.co for vertex in obj.data.vertices]
    for face in obj.data.polygons:
        normal = obj.matrix_world.to_3x3() @ face.normal
        axis = max(range(3), key=lambda i: abs(normal[i]))
        u, v = ((1, 2), (2, 0), (0, 1))[axis]
        direction = math.copysign(uv_scale, normal[axis])
        for index in face.loop_indices:
            point = coords[obj.data.loops[index].vertex_index]
            uv[index].vector = (point[u] * direction, point[v] * uv_scale)
    obj.modifiers.new("glTF tangent triangulation", "TRIANGULATE")
    return obj


def export(name, objects, asset_id):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.ops.export_scene.gltf(filepath=str(OUT / f"{name}.glb"), export_format="GLB", use_selection=True,
                              export_yup=True, export_apply=True, export_animations=False, export_tangents=True)
    (OUT / f"{name}.glb.import").write_text(
        f'[import]\nid = "{asset_id}"\nimporter = "luna.render_import.gltf"\n', encoding="utf8")


def vector(values):
    return "[" + ", ".join(str(round(value, 4)) for value in values) + "]"


def write_scene():
    body = ['[scene]\nid = "5h63q3zcq5"',
            '[[entity]]\nname = "station"\nfrom = "@relay/station.glb#m41fkw8d5h:scene"']
    for n, (at, size) in enumerate(colliders):
        body.append(f'[[entity]]\nname = "shape_{n}"\nshape = {{ kind = "box", half_extents = {vector(v / 2 for v in size)} }}')
        body.append(f'[[entity]]\nname = "collider_{n}"\n'
                    f'RigidBody = {{ shape = "&shape_{n}", motion_type = "static", layer = 0 }}\n'
                    f'Transform.translation = {vector(at)}\nMeshInstance = {{}}')
    (OUT.parent / "relay.scene").write_text("\n\n".join(body) + "\n", encoding="utf8")


deck()
outer_shell()
platform(-1)
platform(1)
reactor()
service_bays()
gallery(-1)
gallery(1)
overhead()
vault_and_skyline()
test_deck()
station = [flatten(group, objs, 0.96) for group, objs in parts.items()]
export("station", station, "m41fkw8d5h")
parts.clear()
equipment()
props = [flatten(group, objs, 5.0) for group, objs in parts.items()]
for obj in props:
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
export("equipment", props, "q17m65n0ry")
write_scene()

if "--" not in sys.argv:
    for i, obj in enumerate(props):
        obj.location.x += 43 + (i % 3) * 5
        obj.location.y -= (i // 3) * 5
        obj.location.z += 1.0
    art = DEMO / "art" / "relay.blend"
    bpy.context.preferences.filepaths.save_version = 0
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                region = area.spaces.active.region_3d
                region.view_distance = 95
                region.view_location = (0, 0, 0)
                region.view_rotation = (0.79, 0.49, 0.19, 0.29)
                area.spaces.active.shading.color_type = "MATERIAL"
    bpy.ops.wm.save_as_mainfile(filepath=str(art), compress=True)
