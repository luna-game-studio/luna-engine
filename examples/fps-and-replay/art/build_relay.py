"""Build the Relay 09 source scene, export GLBs and write matching Luna collision geometry."""

import math
import pathlib
import sys

import bpy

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
concrete = paint("Cast concrete", (0.22, 0.26, 0.30), roughness=0.86)
tile = paint("Ceramic panels", (0.31, 0.36, 0.38), roughness=0.75)
rust = paint("Safety orange", (0.86, 0.23, 0.049), 0.27)
teal = paint("Coolant teal", (0.04, 0.41, 0.40), 0.43)
mint = paint("Active coolant", (0.11, 0.95, 0.78), 0.1, glow=2.4)
amber = paint("Warning lamp", (1.0, 0.42, 0.07), 0.1, glow=3.0)
violet = paint("Lancer violet", (0.49, 0.25, 1.0), 0.18, glow=2.5)
red = paint("Warden plasma", (1.0, 0.08, 0.035), 0.25, glow=3.5)
rubber = paint("Rubber", (0.018, 0.024, 0.029), roughness=0.9)


def blender(p):
    x, y, z = p
    return (x, -z, y)


def register(group, o, material):
    o.name = group
    o.data.materials.append(material)
    parts.setdefault(group, []).append(o)
    return o


def block(group, at, size, material, bevel=0.08, solid=False, rotation=0):
    bpy.ops.mesh.primitive_cube_add(size=1, location=blender(at), rotation=(0, 0, rotation))
    obj = bpy.context.object
    sx, sy, sz = size
    obj.scale = (sx, sz, sy)
    register(group, obj, material)
    if bevel:
        bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
        mod = obj.modifiers.new("Machined edges", "BEVEL")
        mod.width = bevel
        mod.segments = 2
        bpy.ops.object.modifier_apply(modifier=mod.name)
    if solid:
        assert rotation == 0
        colliders.append((at, size))
    return obj


def tube(group, at, radius, length, material, axis="y", sides=16, inner=None):
    turn = {"x": (0, math.pi / 2, 0), "y": (0, 0, 0), "z": (math.pi / 2, 0, 0)}[axis]
    bpy.ops.mesh.primitive_cone_add(vertices=sides, radius1=radius, radius2=radius if inner is None else inner,
                                    depth=length, location=blender(at), rotation=turn)
    register(group, bpy.context.object, material)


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
            block("Deck", (x, -0.022, z), (7.92, 0.046, 7.92), tile if (x + z) % 24 else concrete, bevel=0.014)
    for x in (-23.5, -6.0, 6.0, 23.5):
        block("Deck", (x, 0.015, 0), (0.08, 0.03, 52), teal, bevel=0)
        for z in range(-24, 25, 4):
            block("Deck", (x + 0.23, 0.018, z), (0.20, 0.032, 1.5), ivory, bevel=0)
    for x, z, label in [(0, 18, "ARRIVAL"), (0, -18, "CORE"), (-24, 10, "WEST"), (24, 10, "EAST")]:
        sign("Deck", (x, 0.042, z), label, 1.06, graphite, floor=True)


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
    block(g, (0, 0.49, -6), (7.4, 0.97, 7.1), graphite, solid=True)
    block(g, (0, 2.05, -6), (4.85, 3.85, 4.85), steel, solid=True)
    for y, radius, mat in [(0.91, 3.85, teal), (1.43, 3.20, ivory), (2.20, 2.83, mint),
                            (3.12, 3.1, graphite), (4.15, 3.08, ivory), (4.43, 2.65, mint),
                            (5.11, 2.19, steel), (5.43, 1.86, mint)]:
        tube(g, (0, y, -6), radius, 0.38, mat, sides=12)
    for i in range(12):
        angle = i * math.tau / 12
        x, z = 2.76 * math.cos(angle), -6 + 2.76 * math.sin(angle)
        tube(g, (x, 2.8, z), 0.19, 2.45, graphite, sides=8)
        tube(g, (x, 2.60, z), 0.13, 0.95, mint, sides=8)
    sign(g, (0, 1.51, -3.49), "RELAY / 09", 0.54, mint)
    for x in (-10.0, 10.0):
        for z in (-16.0, 4.0):
            g = "Conduits"
            block(g, (x, 2.6, z), (1.6, 5.2, 1.6), concrete, solid=True)
            block(g, (x, 0.22, z), (2.4, 0.44, 2.4), graphite)
            block(g, (x, 4.9, z), (1.95, 0.76, 1.95), ivory)
            tube(g, (x, 5.1, -6), 0.29, 20, teal, axis="z")
        tube("Conduits", (x / 2, 5.1, -6), 0.29, 10, teal, axis="x")
    for x, z in [(-14, 12), (14, 12), (-12, -15), (12, -15), (-30, 19), (30, 19),
                 (-9, 19), (9, 19), (-29, -20), (29, -20), (-15, 2), (15, 2)]:
        g = "Equipment"
        block(g, (x, 0.9, z), (3.5, 1.8, 2.0), steel, solid=True)
        block(g, (x, 1.81, z), (3.56, 0.17, 2.13), ivory)
        block(g, (x, 0.98, z + 1.025), (3.1, 0.1, 0.05), amber, bevel=0.016)
        for shift in (-1.44, 1.44):
            block(g, (x + shift, 0.75, z + 1.04), (0.24, 1.38, 0.12), graphite)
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


def operators():
    for group, accent, armor, width in [
        ("Operator", mint, steel, 0.97), ("Sentinel", amber, ivory, 0.98),
        ("Skimmer", mint, teal, 1.21), ("Lancer", violet, steel, 0.84),
        ("Warden", red, graphite, 1.32),
    ]:
        block(group, (0, 0.04, 0.03), (1.03 * width, 0.57, 0.66), armor, bevel=0.15)
        block(group, (0, -0.26, 0.04), (0.85 * width, 0.32, 0.59), graphite, bevel=0.12)
        block(group, (0, 0.34, -0.04), (0.85 * width, 0.25, 0.64), ivory if group == "Sentinel" else armor, bevel=0.09)
        block(group, (0, 0.32, -0.365), (0.74 * width, 0.12, 0.085), accent, bevel=0.035)
        tube(group, (0, 0.025, -0.36), 0.21, 0.07, rubber, "z")
        tube(group, (0, 0.025, -0.412), 0.135, 0.06, accent, "z")
        for side in (-1, 1):
            x = side * 0.58 * width
            if group == "Skimmer":
                block(group, (x * 1.22, 0.07, 0.06), (0.61, 0.15, 0.86), armor, rotation=side * 0.4)
                tube(group, (x * 1.55, 0.032, 0.2), 0.14, 0.36, accent, "z")
            elif group in ("Warden", "Lancer"):
                block(group, (x, -0.14, -0.18), (0.26, 0.36, 0.92), steel)
                tube(group, (x, -0.14, -0.58), 0.16, 0.44, graphite, "z")
                tube(group, (x, -0.14, -0.81), 0.11, 0.06, accent, "z")
            else:
                tube(group, (x, -0.06, 0.09), 0.19, 0.60, graphite, "z", sides=12)
                tube(group, (x, -0.06, -0.25), 0.13, 0.08, accent, "z")
        tube(group, (0, -0.39, 0.05), 0.30, 0.10, armor, sides=12)
        tube(group, (0, -0.451, 0.05), 0.22, 0.045, accent, sides=12)
    for group, accent, armor in [("Emitter", mint, ivory), ("BossEmitter", red, steel)]:
        block(group, (0, 0, 0), (0.37, 0.31, 0.65), graphite, bevel=0.065)
        block(group, (0, 0.096, -0.05), (0.38, 0.16, 0.57), armor, bevel=0.038)
        block(group, (0, -0.127, 0.1), (0.23, 0.17, 0.31), rubber, bevel=0.035)
        block(group, (0, 0.048, -0.36), (0.26, 0.20, 0.33), steel, bevel=0.028)
        for x in (-0.136, 0.136):
            block(group, (x, 0.025, -0.29), (0.035, 0.038, 0.42), accent, bevel=0.01)
        tube(group, (0, 0.051, -0.52), 0.116, 0.12, graphite, "z")
        tube(group, (0, 0.051, -0.594), 0.075, 0.04, accent, "z")
        block(group, (0, 0.201, -0.19), (0.065, 0.045, 0.08), accent, bevel=0.01)
    block("Cargo", (0, 0, 0), (0.95, 0.95, 0.95), teal, bevel=0.07)
    for x in (-0.36, 0.36):
        block("Cargo", (x, 0, 0), (0.22, 1.0, 1.0), graphite, bevel=0.047)
    block("Cargo", (0, 0.08, 0.48), (0.37, 0.13, 0.035), amber, bevel=0.015)
    tube("Beam", (0, 0, 0), 0.5, 1, ivory, sides=8)
    bpy.ops.mesh.primitive_torus_add(major_radius=0.47, minor_radius=0.025, major_segments=48, minor_segments=6)
    register("Ring", bpy.context.object, ivory)
    sphere("Impact", (0, 0, 0), (1, 1, 1), ivory, subdivisions=1)


def flatten(group, objects):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    bpy.ops.object.join()
    obj = bpy.context.object
    obj.name = group
    obj.data.name = group
    return obj


def export(name, objects, asset_id):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.ops.export_scene.gltf(filepath=str(OUT / f"{name}.glb"), export_format="GLB", use_selection=True,
                              export_yup=True, export_apply=True, export_animations=False)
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
vault_and_skyline()
test_deck()
station = [flatten(group, objs) for group, objs in parts.items()]
export("station", station, "m41fkw8d5h")
parts.clear()
operators()
props = [flatten(group, objs) for group, objs in parts.items()]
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
