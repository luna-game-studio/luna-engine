"""Writes the glTF test assets: a stand-in for the design examples' ship.

ship.gltf with its buffer ship.bin, and ship.glb holding the same document with the buffer
embedded. Both name the external image flag.png. Two meshes (`hull` with two primitives in two
materials, `mast`), two materials, two images embedded in the buffer and one external, a camera,
a sun, a lamp, a spot light and a node tree with a duplicate and an unnamed node. Run from this
directory.
"""

import io
import json
import struct

from PIL import Image


def png(width, height, rgb):
    out = io.BytesIO()
    Image.new("RGB", (width, height), rgb).save(out, "PNG")
    return out.getvalue()


def pad(b, to=4, fill=b"\0"):
    return b + fill * (-len(b) % to)


views, accessors, data = [], [], b""


def add(blob, target=None):
    global data
    data = pad(data)
    view = {"buffer": 0, "byteOffset": len(data), "byteLength": len(blob)}
    if target:
        view["target"] = target
    views.append(view)
    data += blob
    return len(views) - 1


def accessor(values, kind, component, fmt, minmax=False):
    flat = [x for v in values for x in (v if isinstance(v, tuple) else (v,))]
    view = add(struct.pack("<%d%s" % (len(flat), fmt), *flat), 34963 if kind == "SCALAR" else 34962)
    a = {"bufferView": view, "componentType": component, "count": len(values), "type": kind}
    if minmax:
        a["min"] = [min(v[i] for v in values) for i in range(3)]
        a["max"] = [max(v[i] for v in values) for i in range(3)]
    accessors.append(a)
    return len(accessors) - 1


# Two unit quads facing +z: A at x 0..1, B at x 1..2.
quad_a = accessor([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], "VEC3", 5126, "f", True)
quad_b = accessor([(1, 0, 0), (2, 0, 0), (2, 1, 0), (1, 1, 0)], "VEC3", 5126, "f", True)
normals = accessor([(0, 0, 1)] * 4, "VEC3", 5126, "f")
uvs = accessor([(0, 1), (1, 1), (1, 0), (0, 0)], "VEC2", 5126, "f")
indices = accessor([0, 1, 2, 0, 2, 3], "SCALAR", 5123, "H")
albedo = add(png(4, 4, (200, 100, 50)))
normal = add(png(2, 2, (128, 128, 255)))


def primitive(positions, material):
    attributes = {"POSITION": positions, "NORMAL": normals, "TEXCOORD_0": uvs}
    return {"attributes": attributes, "indices": indices, "material": material}


doc = {
    "asset": {"version": "2.0", "generator": "luna test assets"},
    "extensionsUsed": ["KHR_lights_punctual"],
    "extensions": {
        "KHR_lights_punctual": {
            "lights": [
                {"name": "sun", "type": "directional", "color": [1, 0.9, 0.8], "intensity": 3},
                {"name": "lamp", "type": "point", "color": [1, 0.5, 0.25], "intensity": 20,
                 "range": 5},
                {"name": "torch", "type": "spot", "color": [0.25, 1, 0.5], "intensity": 30,
                 "range": 7, "spot": {"innerConeAngle": 0.2, "outerConeAngle": 0.6}},
            ]
        }
    },
    "scene": 0,
    "scenes": [{"nodes": [0, 3, 5, 6, 7, 8]}],
    "nodes": [
        {"name": "hull", "mesh": 0, "translation": [0, 1, 0], "children": [1, 2]},
        {"name": "mast", "mesh": 1, "translation": [0, 2, 0]},
        {"name": "mast", "mesh": 1, "translation": [1, 2, 0]},
        {"name": "rigging_helpers", "translation": [0, 5, 0], "children": [4]},
        {"translation": [0, 1, 0]},
        {"name": "camera", "camera": 0, "translation": [0, 2, 10]},
        {"name": "sun", "rotation": [-0.70710677, 0, 0, 0.70710677],
         "extensions": {"KHR_lights_punctual": {"light": 0}}},
        {"name": "lamp", "translation": [2, 3, 0],
         "extensions": {"KHR_lights_punctual": {"light": 1}}},
        {"name": "torch", "translation": [0, 3, 4],
         "extensions": {"KHR_lights_punctual": {"light": 2}}},
    ],
    "cameras": [{"type": "perspective",
                 "perspective": {"yfov": 0.8, "znear": 0.05, "zfar": 100, "aspectRatio": 1.5}}],
    "meshes": [
        {"name": "hull", "primitives": [primitive(quad_a, 0), primitive(quad_b, 1)]},
        {"name": "mast", "primitives": [primitive(quad_a, 0)]},
    ],
    "materials": [
        {"name": "hull_paint", "emissiveFactor": [0, 0, 0],
         "normalTexture": {"index": 1},
         "pbrMetallicRoughness": {"baseColorFactor": [0.25, 0.5, 0.75, 1],
                                  "baseColorTexture": {"index": 0},
                                  "metallicFactor": 0.1, "roughnessFactor": 0.35}},
        {"name": "flag", "emissiveFactor": [0.5, 0, 0],
         "emissiveTexture": {"index": 2},
         "pbrMetallicRoughness": {"baseColorTexture": {"index": 2},
                                  "metallicFactor": 0, "roughnessFactor": 0.8}},
    ],
    "textures": [{"source": 0}, {"source": 1}, {"source": 2}],
    "images": [
        {"name": "hull_albedo", "bufferView": albedo, "mimeType": "image/png"},
        {"name": "hull_normal", "bufferView": normal, "mimeType": "image/png"},
        {"name": "flag", "uri": "flag.png"},
    ],
    "bufferViews": views,
    "accessors": accessors,
    "buffers": [{"uri": "ship.bin", "byteLength": len(data)}],
}

open("ship.bin", "wb").write(data)
open("ship.gltf", "w").write(json.dumps(doc, indent=1) + "\n")
open("flag.png", "wb").write(png(2, 2, (255, 0, 0)))

del doc["buffers"][0]["uri"]
text = pad(json.dumps(doc).encode(), fill=b" ")
binary = pad(data)
chunks = struct.pack("<II", len(text), 0x4E4F534A) + text + struct.pack("<II", len(binary), 0x004E4942) + binary
open("ship.glb", "wb").write(struct.pack("<III", 0x46546C67, 2, 12 + len(chunks)) + chunks)
