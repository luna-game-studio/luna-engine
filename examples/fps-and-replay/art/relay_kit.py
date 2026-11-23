"""Modelling kit for Relay 09: physical materials, hard-surface primitives and GLB export.

Shapes are given in Luna's frame (x right, y up, -z forward) and converted to Blender's z-up frame
when they are built. Every shape belongs to a group; a group becomes one mesh in the GLB.
"""

import math
import zlib

import bmesh
import bpy
import numpy as np
from mathutils import Quaternion, Vector

scene = bpy.context.scene
parts = {}
colliders = []
UV_SCALE = {}


def blender(p):
    x, y, z = p
    return (x, -z, y)


def luna_turn(yaw=0.0, pitch=0.0, roll=0.0):
    """A turn in Luna's frame: yaw about +y, then pitch about +x, then roll about -z."""
    return (Quaternion((0, 0, 1), yaw) @ Quaternion((1, 0, 0), pitch) @ Quaternion((0, 1, 0), roll))


# ---------------------------------------------------------------------------------------------
# Materials

def _image(name, rgb, colorspace, size):
    image = bpy.data.images.new(name, size, size, alpha=False)
    image.colorspace_settings.name = colorspace
    pixels = np.ones((size, size, 4), dtype=np.float32)
    pixels[:, :, :3] = rgb
    image.pixels.foreach_set(pixels.ravel())
    image.pack()
    return image


def _normal_from(height, strength):
    dx = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) * strength
    dy = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) * strength
    n = np.stack((-dx, -dy, np.ones_like(dx)), axis=-1)
    return 0.5 + 0.5 * n / np.linalg.norm(n, axis=-1, keepdims=True)


def _blur(a, passes=2):
    for _ in range(passes):
        a = (a + np.roll(a, 1, 0) + np.roll(a, -1, 0) + np.roll(a, 1, 1) + np.roll(a, -1, 1)) / 5
    return a


def _noise(rng, size, cells):
    """Smooth tileable value noise with `cells` lattice cells across."""
    lattice = rng.random((cells, cells))
    t = np.arange(size) * cells / size
    i = np.floor(t).astype(int)
    f = t - i
    f = f * f * (3 - 2 * f)
    a = lattice[np.ix_(i % cells, i % cells)]
    b = lattice[np.ix_(i % cells, (i + 1) % cells)]
    c = lattice[np.ix_((i + 1) % cells, i % cells)]
    d = lattice[np.ix_((i + 1) % cells, (i + 1) % cells)]
    fy, fx = f[:, None], f[None, :]
    return (a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy


def _fbm(rng, size, cells, octaves=4):
    total, amp, norm = np.zeros((size, size)), 1.0, 0.0
    for o in range(octaves):
        total += amp * _noise(rng, size, cells * 2 ** o)
        norm += amp
        amp *= 0.5
    return total / norm


def surface(kind, size, seed):
    """Tileable height, albedo multiplier, roughness offset and metal mask for a surface pattern.

    Rows run up the image (Blender's pixel order), so v is up on walls.
    """
    rng = np.random.default_rng(seed)
    v, u = (np.mgrid[0:size, 0:size] + 0.5) / size
    broad = _fbm(rng, size, 3)
    fine = _fbm(rng, size, 24, 3)
    height = 0.04 * fine
    tone = 1.0 + 0.10 * (broad - 0.5) + 0.05 * (fine - 0.5)
    rough = 0.10 * (broad - 0.5) + 0.06 * (fine - 0.5)
    metal = np.zeros((size, size))

    def groove(coord, at, width):
        d = np.abs(((coord - at + 0.5) % 1.0) - 0.5)
        return np.clip(1 - d / width, 0, 1)

    if kind == "panels":
        # Two panels across, one high, with recessed seams, rivets and grime running down.
        seam = np.maximum(groove(u * 2, 0, 0.012), groove(v, 0, 0.008))
        rivet_u = np.minimum(np.abs(((u * 2) % 1) - 0.035), np.abs(((u * 2) % 1) - 0.965))
        rivets = ((rivet_u < 0.012) & (groove(v * 8, 0.5, 0.05) > 0)).astype(float)
        streak = _noise(rng, size, 16)[:, :] * _blur(np.repeat(rng.random((1, size)), size, 0), 3)
        streak = np.clip((streak - 0.35) * 2, 0, 1) * (1 - v) ** 0.5
        height += -0.6 * seam + 0.25 * rivets
        tone *= 1 - 0.55 * seam - 0.16 * streak
        rough += 0.25 * streak + 0.15 * seam
    elif kind == "plate":
        # Diamond tread plate in 1 m sheets.
        a = (u * 18 + v * 18) % 1
        b = (u * 18 - v * 18) % 1
        lugs = ((np.abs(a - 0.5) < 0.08) & (np.abs(b - 0.5) < 0.32)).astype(float)
        seam = np.maximum(groove(u, 0, 0.006), groove(v, 0, 0.006))
        height += 0.35 * _blur(lugs, 1) - 0.5 * seam
        wear = np.clip(_fbm(rng, size, 6) * 1.6 - 0.6, 0, 1)
        tone *= (1 + 0.35 * lugs * wear) * (1 - 0.5 * seam)
        rough += -0.12 * lugs * wear + 0.1 * seam
        metal += 1.0
    elif kind == "concrete":
        # Poured slab with saw cuts every two metres (the texture spans four), stains and pores.
        cut = np.maximum(groove(u * 2, 0, 0.004), groove(v * 2, 0, 0.004))
        pores = (rng.random((size, size)) > 0.985).astype(float)
        stains = np.clip(_fbm(rng, size, 5) * 2 - 0.9, 0, 1)
        height += -0.7 * cut - 0.2 * pores + 0.06 * fine
        tone *= (1 - 0.45 * cut - 0.25 * pores) * (1 - 0.18 * stains)
        rough += 0.1 * stains - 0.08
    elif kind == "brushed":
        streaks = _blur(rng.random((size, size)), 1)
        streaks = np.repeat(streaks.mean(axis=0, keepdims=True), size, 0)
        height += 0.03 * streaks
        tone *= 1 + 0.06 * (streaks - 0.5)
        rough += 0.08 * (streaks - 0.5)
        metal += 1.0
    elif kind == "hazard":
        stripe = (((u + v) * 4) % 1 < 0.5).astype(float)
        stripe = _blur(stripe, 1)
        chips = np.clip(_fbm(rng, size, 10) * 2.4 - 1.5, 0, 1)
        tone = np.stack([np.where(stripe > 0.5, 1.0, 0.035), np.where(stripe > 0.5, 0.62, 0.035),
                         np.where(stripe > 0.5, 0.02, 0.035)], -1) * (1 - 0.6 * chips)[..., None]
        height += -0.1 * chips
        rough += 0.1 * chips
        return height, tone, rough, metal
    elif kind == "grille":
        slats = groove(v * 12, 0, 0.18)
        height += -0.8 * slats
        tone *= 1 - 0.7 * slats
    elif kind == "paint":
        chips = np.clip(_fbm(rng, size, 12) * 2.6 - 1.75, 0, 1)
        height += -0.08 * chips
        tone *= 1 - 0.25 * chips
        rough += 0.18 * chips
    return height, tone, rough, metal


def paint(name, color, metal=0.0, roughness=0.5, glow=0.0, pattern=None, uv=1.0, normal=1.0, size=256):
    material = bpy.data.materials.new(name)
    material.diffuse_color = (*color, 1.0)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (*color, 1.0)
    shader.inputs["Metallic"].default_value = metal
    shader.inputs["Roughness"].default_value = roughness
    if glow:
        shader.inputs["Emission Color"].default_value = (*color, 1.0)
        shader.inputs["Emission Strength"].default_value = glow
    UV_SCALE[name] = uv
    if pattern is None:
        return material
    height, tone, rough, mask = surface(pattern, size, zlib.crc32(name.encode()) % 9973)
    rgb = tone if tone.ndim == 3 else np.asarray(color) * tone[..., None]
    rgb = np.power(np.clip(rgb, 0, 1), 1 / 2.2)
    albedo = nodes.new("ShaderNodeTexImage")
    albedo.image = _image(f"{name} albedo", rgb, "sRGB", size)
    links.new(albedo.outputs["Color"], shader.inputs["Base Color"])
    bump = nodes.new("ShaderNodeTexImage")
    bump.image = _image(f"{name} normal", _normal_from(height, 6.0 * normal), "Non-Color", size)
    mapping = nodes.new("ShaderNodeNormalMap")
    links.new(bump.outputs["Color"], mapping.inputs["Color"])
    links.new(mapping.outputs["Normal"], shader.inputs["Normal"])
    # glTF reads roughness from green and metalness from blue of one image.
    orm = np.stack([np.ones_like(rough), np.clip(roughness + rough, 0.04, 1),
                    np.clip(metal * mask if mask.any() else np.full_like(rough, metal), 0, 1)], -1)
    packed = nodes.new("ShaderNodeTexImage")
    packed.image = _image(f"{name} orm", orm, "Non-Color", size)
    split = nodes.new("ShaderNodeSeparateColor")
    links.new(packed.outputs["Color"], split.inputs["Color"])
    links.new(split.outputs["Green"], shader.inputs["Roughness"])
    links.new(split.outputs["Blue"], shader.inputs["Metallic"])
    return material


def screen(name, color, glow, seed):
    """A display: dark glass with emissive readouts (graphs, bars and text lines)."""
    size = 256
    rng = np.random.default_rng(seed)
    v, u = (np.mgrid[0:size, 0:size] + 0.5) / size
    light = np.zeros((size, size))
    graph = 0.62 + 0.12 * np.sin(u * 23 + rng.random() * 6) + 0.05 * np.sin(u * 71)
    light += np.clip(1 - np.abs(v - graph) * 90, 0, 1) * (u > 0.08) * (u < 0.92)
    for row in range(6):
        y = 0.12 + row * 0.07
        length = 0.2 + 0.6 * rng.random()
        light += ((np.abs(v - y) < 0.014) & (u > 0.08) & (u < 0.08 + length)) * 0.55
    light += (np.abs(v - 0.5) < 0.004) * 0.25 + ((u < 0.03) | (u > 0.97) | (v < 0.03) | (v > 0.97)) * 0.3
    light += 0.06 * ((np.arange(size)[:, None] % 4) == 0)
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (0.01, 0.012, 0.015, 1)
    shader.inputs["Roughness"].default_value = 0.08
    shader.inputs["Emission Strength"].default_value = glow
    image = nodes.new("ShaderNodeTexImage")
    image.image = _image(f"{name} readout", np.clip(light[..., None] * np.asarray(color), 0, 1) ** (1 / 2.2),
                         "sRGB", size)
    links.new(image.outputs["Color"], shader.inputs["Emission Color"])
    UV_SCALE[name] = None
    return material


# ---------------------------------------------------------------------------------------------
# Shapes

def register(group, obj, material):
    obj.name = group
    for m in material if isinstance(material, (list, tuple)) else [material]:
        obj.data.materials.append(m)
    parts.setdefault(group, []).append(obj)
    return obj


def place(obj, at, turn=None):
    obj.location = blender(at)
    if turn is not None:
        obj.rotation_mode = "QUATERNION"
        obj.rotation_quaternion = turn
    return obj


def from_bmesh(group, bm, material, at=(0, 0, 0), turn=None):
    data = bpy.data.meshes.new(group)
    bm.to_mesh(data)
    bm.free()
    obj = bpy.data.objects.new(group, data)
    scene.collection.objects.link(obj)
    place(obj, at, turn)
    return register(group, obj, material)


def polygons(group, at, verts, faces, material, bevel=0.0, segments=3, turn=None, yaw=0.0):
    bm = bmesh.new()
    vs = [bm.verts.new(blender(v)) for v in verts]
    for f in faces:
        bm.faces.new([vs[i] for i in f])
    bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces))
    if bevel:
        bmesh.ops.bevel(bm, geom=list(bm.edges), offset=bevel, segments=segments, profile=0.5,
                        affect="EDGES", clamp_overlap=True)
    if turn is None and yaw:
        turn = luna_turn(yaw)
    return from_bmesh(group, bm, material, at, turn)


def prism(group, at, outline, depth, material, bevel=0.02, axis="y", turn=None, yaw=0.0, segments=3):
    """Extrude an outline of (a, b) points by `depth` along `axis` (centred)."""
    count = len(outline)

    def point(a, b, d):
        return {"y": (a, d, b), "x": (d, a, b), "z": (a, b, d)}[axis]

    verts = [point(a, b, depth * side) for side in (-0.5, 0.5) for a, b in outline]
    faces = [tuple(reversed(range(count))), tuple(range(count, count * 2))]
    for i in range(count):
        j = (i + 1) % count
        faces.append((i, j, j + count, i + count))
    return polygons(group, at, verts, faces, material, bevel, segments, turn, yaw)


def block(group, at, size, material, bevel=0.03, solid=False, yaw=0.0, turn=None, segments=2):
    sx, sy, sz = size
    obj = prism(group, at, [(-sx / 2, -sz / 2), (sx / 2, -sz / 2), (sx / 2, sz / 2), (-sx / 2, sz / 2)],
                sy, material, bevel, yaw=yaw, turn=turn, segments=segments)
    if solid:
        collide(at, size)
    return obj


def collide(at, size):
    colliders.append((tuple(at), tuple(size)))


def chamfer_box(group, at, size, cut, material, bevel=0.015, yaw=0.0, turn=None):
    """A box whose vertical edges are cut at 45 degrees by `cut`."""
    sx, sy, sz = size
    hx, hz = sx / 2, sz / 2
    outline = [(-hx + cut, -hz), (hx - cut, -hz), (hx, -hz + cut), (hx, hz - cut),
               (hx - cut, hz), (-hx + cut, hz), (-hx, hz - cut), (-hx, -hz + cut)]
    return prism(group, at, outline, sy, material, bevel, yaw=yaw, turn=turn)


def lathe(group, at, profile, material, axis="y", sides=48, closed=False, turn=None, caps=True):
    """Revolve (axial, radius) points about `axis`."""
    verts = []
    for axial, radius in profile:
        for i in range(sides):
            a = i * math.tau / sides
            c, s = radius * math.cos(a), radius * math.sin(a)
            verts.append({"x": (axial, c, s), "y": (c, axial, s), "z": (c, s, axial)}[axis])
    faces = []
    rows = len(profile) if closed else len(profile) - 1
    for j in range(rows):
        k = (j + 1) % len(profile)
        for i in range(sides):
            n = (i + 1) % sides
            faces.append((j * sides + i, j * sides + n, k * sides + n, k * sides + i))
    if not closed and caps:
        if profile[0][1] > 1e-5:
            faces.append(tuple(reversed(range(sides))))
        if profile[-1][1] > 1e-5:
            faces.append(tuple(range(len(verts) - sides, len(verts))))
    bm = bmesh.new()
    vs = [bm.verts.new(blender(v)) for v in verts]
    for f in faces:
        try:
            bm.faces.new([vs[i] for i in f])
        except ValueError:
            pass
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
    bmesh.ops.recalc_face_normals(bm, faces=list(bm.faces))
    return from_bmesh(group, bm, material, at, turn)


def tube(group, at, radius, length, material, axis="y", sides=32, tip=None, turn=None):
    r2 = radius if tip is None else tip
    e = min(radius, r2) * 0.08
    profile = [(-length / 2, radius - e), (-length / 2 + e, radius), (length / 2 - e, r2), (length / 2, r2 - e)]
    return lathe(group, at, profile, material, axis, sides, turn=turn)


def ring(group, at, radius, depth, wall, material, axis="y", sides=48, turn=None):
    """A hollow collar with rounded shoulders."""
    h = depth / 2
    s = min(depth * 0.22, wall * 0.35)
    profile = [(-h, radius - s), (-h + s, radius), (h - s, radius), (h, radius - s),
               (h, radius - wall + s), (h - s, radius - wall), (-h + s, radius - wall), (-h, radius - wall + s)]
    return lathe(group, at, profile, material, axis, sides, closed=True, turn=turn)


def torus(group, at, major, minor, material, axis="y", major_segments=48, minor_segments=12, arc=math.tau,
          turn=None):
    """A torus (or part of one, `arc` radians) about `axis`."""
    verts, faces = [], []
    full = arc >= math.tau - 1e-6
    rows = major_segments if full else major_segments + 1
    for i in range(rows):
        a = arc * i / major_segments
        for j in range(minor_segments):
            b = math.tau * j / minor_segments
            r = major + minor * math.cos(b)
            p = (r * math.cos(a), minor * math.sin(b), r * math.sin(a))
            verts.append({"y": p, "x": (p[1], p[0], p[2]), "z": (p[0], p[2], p[1])}[axis])
    for i in range(major_segments):
        k = (i + 1) % rows
        for j in range(minor_segments):
            n = (j + 1) % minor_segments
            faces.append((i * minor_segments + j, k * minor_segments + j, k * minor_segments + n,
                          i * minor_segments + n))
    return polygons(group, at, verts, faces, material, turn=turn)


def sphere(group, at, radius, material, scale=(1, 1, 1), segments=32, rings=16, turn=None, cut=None):
    """A UV sphere scaled per axis; `cut` keeps only y >= cut (in unit-sphere terms)."""
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=segments, v_segments=rings, radius=radius)
    for v in bm.verts:
        x, y, z = v.co
        v.co = Vector(blender((x * scale[0], z * scale[1], -y * scale[2])))
    if cut is not None:
        bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], dist=1e-5,
                               plane_co=(0, 0, cut * radius * scale[1]), plane_no=(0, 0, 1),
                               clear_inner=True)
        edges = [e for e in bm.edges if e.is_boundary]
        bmesh.ops.holes_fill(bm, edges=edges, sides=0)
    for f in bm.faces:
        f.smooth = True
    return from_bmesh(group, bm, material, at, turn)


def smooth_hull(group, at, outline, depth, material, levels=2, crease=0.4, axis="y", turn=None, yaw=0.0):
    """A prism smoothed by subdivision, creased so it keeps a firm silhouette."""
    obj = prism(group, at, outline, depth, material, bevel=0, axis=axis, turn=turn, yaw=yaw)
    attr = obj.data.attributes.new("crease_edge", "FLOAT", "EDGE")
    for e in obj.data.edges:
        attr.data[e.index].value = crease
    mod = obj.modifiers.new("Subdivision", "SUBSURF")
    mod.levels = mod.render_levels = levels
    for p in obj.data.polygons:
        p.use_smooth = True
    return obj


def sign(group, at, body, size, material, floor=False, yaw=0.0, depth=0.012):
    curve = bpy.data.curves.new(body, type="FONT")
    curve.body = body
    curve.align_x = "CENTER"
    curve.align_y = "CENTER"
    curve.size = size
    curve.extrude = depth
    obj = bpy.data.objects.new(body, curve)
    scene.collection.objects.link(obj)
    obj.location = blender(at)
    obj.rotation_euler = (0 if floor else math.pi / 2, 0, yaw)
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target="MESH")
    return register(group, bpy.context.object, material)


def beam(group, start, end, width, material, bevel=None, height=None):
    a, b = Vector(start), Vector(end)
    span = b - a
    center = tuple((a + b) / 2)
    direction = Vector(blender(span)).normalized()
    turn = direction.to_track_quat("Z", "Y")
    return block(group, center, (width, span.length, height or width), material,
                 bevel=width * 0.12 if bevel is None else bevel, turn=turn)


def pipe(group, points, radius, material, bend=None, sides=24):
    """A pipe through Luna-frame `points` with rounded bends of radius `bend`."""
    bend = radius * 2.5 if bend is None else bend
    pts = [Vector(p) for p in points]
    path = [pts[0]]
    for prev, here, nxt in zip(pts, pts[1:], pts[2:]):
        d0, d1 = (here - prev).normalized(), (nxt - here).normalized()
        angle = d0.angle(d1, 0.0)
        if angle < 1e-3:
            path.append(here)
            continue
        cut = min(bend * math.tan(angle / 2), (here - prev).length * 0.45, (nxt - here).length * 0.45)
        a, b = here - d0 * cut, here + d1 * cut
        steps = max(3, int(angle / 0.2))
        for i in range(steps + 1):
            t = i / steps
            q = a.lerp(here, t).lerp(here.lerp(b, t), t)
            path.append(q)
    path.append(pts[-1])
    curve = bpy.data.curves.new(group, "CURVE")
    curve.dimensions = "3D"
    curve.bevel_depth = radius
    curve.bevel_resolution = max(2, sides // 4 - 2)
    curve.use_fill_caps = True
    spline = curve.splines.new("POLY")
    spline.points.add(len(path) - 1)
    for p, q in zip(spline.points, path):
        p.co = (*blender(q), 1)
    obj = bpy.data.objects.new(group, curve)
    scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target="MESH")
    obj = bpy.context.object
    for p in obj.data.polygons:
        p.use_smooth = True
    return register(group, obj, material)


def flange(group, at, direction, radius, material, depth=0.09):
    """A bolted collar around a pipe at `at`, facing Luna-frame `direction`."""
    d = Vector(blender(direction)).normalized()
    turn = d.to_track_quat("Z", "Y")
    ring(group, at, radius * 1.45, depth, radius * 0.5, material, turn=turn, sides=32)


# ---------------------------------------------------------------------------------------------
# Baking, UVs and export

def bake_modifiers(objects):
    graph = bpy.context.evaluated_depsgraph_get()
    for obj in objects:
        if obj.modifiers:
            mesh = bpy.data.meshes.new_from_object(obj.evaluated_get(graph))
            obj.modifiers.clear()
            obj.data = mesh


def flatten(group, objects, scale=1.0):
    """Join a group into one mesh with world-space box UVs (v up on walls) and hard-surface normals."""
    bake_modifiers(objects)
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    bpy.ops.object.join()
    obj = bpy.context.object
    obj.name = obj.data.name = group
    mesh = obj.data
    assert len(mesh.materials) <= 16, f"{group} uses {len(mesh.materials)} materials"
    world = obj.matrix_world
    normal_matrix = world.to_3x3()
    # Text brings its own UV map; only the box projection below may reach the GLB.
    while mesh.uv_layers:
        mesh.uv_layers.remove(mesh.uv_layers[0])
    uv = mesh.uv_layers.new(name="Surface UV").uv
    coords = [world @ v.co for v in mesh.vertices]
    for face in mesh.polygons:
        material = mesh.materials[face.material_index] if mesh.materials else None
        tile = UV_SCALE.get(material.name, 1.0) if material else 1.0
        n = normal_matrix @ face.normal
        axis = max(range(3), key=lambda i: abs(n[i]))
        for index in face.loop_indices:
            p = coords[mesh.loops[index].vertex_index]
            if tile is None:
                # Displays map their whole image onto their largest face.
                uv[index].vector = (0.0, 0.0)
                continue
            s = scale * tile
            if axis == 0:
                uv[index].vector = (p.y * math.copysign(s, -n.x), p.z * s)
            elif axis == 1:
                uv[index].vector = (p.x * math.copysign(s, n.y), p.z * s)
            else:
                uv[index].vector = (p.x * s, p.y * math.copysign(s, n.z))
    _fit_screens(mesh, coords, normal_matrix)
    # Blender's own triangulation picks diagonals differently from run to run; a fixed split keeps
    # the export reproducible.
    bm = bmesh.new()
    bm.from_mesh(mesh)
    # Normals weigh each face whole: its triangles carry the area of the face they came from.
    source = bm.faces.layers.float.new(SOURCE_AREA)
    for f in bm.faces:
        f[source] = f.calc_area()
    bmesh.ops.triangulate(bm, faces=bm.faces[:], quad_method="FIXED", ngon_method="EAR_CLIP")
    # Faces come out of the join in a varying order, which moves the last bits of every normal.
    bm.verts.index_update()
    faces = list(bm.faces)
    order = sorted(range(len(faces)),
                   key=lambda i: (faces[i].material_index, sorted(v.index for v in faces[i].verts)))
    for rank, i in enumerate(order):
        faces[i].index = rank
    bm.faces.sort()
    bm.to_mesh(mesh)
    bm.free()
    for p in mesh.polygons:
        p.use_smooth = True
    mesh.set_sharp_from_angle(angle=math.radians(42))
    weigh_normals(mesh)
    mesh.attributes.remove(mesh.attributes[SOURCE_AREA])
    return obj


SOURCE_AREA = "source area"


def weigh_normals(mesh):
    """Hard-surface shading: each smooth fan takes its faces' normals weighted by the squared area
    of the face each triangle came from, so a large face stays flat beside its narrow bevels while a
    curve of similar faces stays smooth. (Blender's Weighted Normal modifier, which this replaces,
    varies in the last bits from run to run.)
    """
    loops = len(mesh.loops)
    corner = np.empty(loops * 3, np.float32)
    mesh.corner_normals.foreach_get("vector", corner)
    vertex = np.empty(loops, np.int64)
    mesh.loops.foreach_get("vertex_index", vertex)
    count = np.empty(len(mesh.polygons), np.int64)
    mesh.polygons.foreach_get("loop_total", count)
    area = np.empty(len(mesh.polygons), np.float32)
    mesh.attributes[SOURCE_AREA].data.foreach_get("value", area)
    area = area.astype(np.float64)
    normal = np.empty(len(mesh.polygons) * 3, np.float32)
    mesh.polygons.foreach_get("normal", normal)
    face = np.repeat(np.arange(len(mesh.polygons)), count)
    # The corners of one fan share a vertex and Blender's smooth normal.
    key = np.column_stack([vertex, np.round(corner.reshape(-1, 3) * 4096).astype(np.int64)])
    _, fan = np.unique(key, axis=0, return_inverse=True)
    weighted = normal.reshape(-1, 3)[face] * (area[face] ** 2)[:, None]
    total = np.zeros((fan.max() + 1, 3))
    np.add.at(total, fan.ravel(), weighted)
    result = total[fan.ravel()]
    result /= np.maximum(np.linalg.norm(result, axis=1, keepdims=True), 1e-12)
    mesh.normals_split_custom_set(result.tolist())


def _fit_screens(mesh, coords, normal_matrix):
    """Stretch each display material's image over each face that uses it."""
    uv = mesh.uv_layers.active.uv
    for face in mesh.polygons:
        material = mesh.materials[face.material_index] if mesh.materials else None
        if material is None or UV_SCALE.get(material.name, 1.0) is not None:
            continue
        n = normal_matrix @ face.normal
        axis = max(range(3), key=lambda i: abs(n[i]))
        a, b = {0: (1, 2), 1: (0, 2), 2: (0, 1)}[axis]
        pts = [coords[mesh.loops[i].vertex_index] for i in face.loop_indices]
        lo = [min(p[a] for p in pts), min(p[b] for p in pts)]
        hi = [max(p[a] for p in pts), max(p[b] for p in pts)]
        flip = -1 if (axis == 0 and n.x > 0) or (axis == 1 and n.y < 0) else 1
        for index, p in zip(face.loop_indices, pts):
            x = (p[a] - lo[0]) / max(hi[0] - lo[0], 1e-6)
            y = (p[b] - lo[1]) / max(hi[1] - lo[1], 1e-6)
            uv[index].vector = (x if flip > 0 else 1 - x, y)


def export(path, objects, asset_id):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.ops.export_scene.gltf(filepath=str(path), export_format="GLB", use_selection=True,
                              export_yup=True, export_apply=True, export_animations=False,
                              export_tangents=False, export_image_format="JPEG", export_jpeg_quality=88)
    path.with_name(path.name + ".import").write_text(
        f'[import]\nid = "{asset_id}"\nimporter = "luna.render_import.gltf"\n', encoding="utf8")
