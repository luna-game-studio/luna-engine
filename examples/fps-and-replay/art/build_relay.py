"""Build the Relay 09 source scene, export GLBs and write matching Luna collision geometry.

blender --background --factory-startup --python-exit-code 1 --python build_relay.py [-- <out dir>]
"""

import pathlib
import sys

import bpy

ART = pathlib.Path(__file__).resolve().parent
DEMO = ART.parent
OUT = pathlib.Path(sys.argv[sys.argv.index("--") + 1]) if "--" in sys.argv else DEMO / "assets" / "relay"
OUT.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
sys.path.insert(0, str(ART))

import relay_kit as kit  # noqa: E402  (needs the empty file above)
import relay_pilots  # noqa: E402
import relay_station  # noqa: E402

scene = bpy.context.scene
scene.world = bpy.data.worlds.new("Relay 09")
scene.world.color = (0.32, 0.24, 0.22)


def vector(values):
    return "[" + ", ".join(str(round(value, 4)) for value in values) + "]"


def write_scene():
    body = ['[scene]\nid = "5h63q3zcq5"',
            '[[entity]]\nname = "station"\nfrom = "@relay/station.glb#m41fkw8d5h:scene"']
    for n, (at, size) in enumerate(kit.colliders):
        body.append(f'[[entity]]\nname = "shape_{n}"\nshape = {{ kind = "box", half_extents = {vector(v / 2 for v in size)} }}')
        body.append(f'[[entity]]\nname = "collider_{n}"\n'
                    f'RigidBody = {{ shape = "&shape_{n}", motion_type = "static", layer = 0 }}\n'
                    f'Transform.translation = {vector(at)}\nMeshInstance = {{}}')
    (OUT.parent / "relay.scene").write_text("\n\n".join(body) + "\n", encoding="utf8")


relay_station.build()
station = [kit.flatten(group, objs) for group, objs in kit.parts.items()]
kit.export(OUT / "station.glb", station, "m41fkw8d5h")
kit.parts.clear()
relay_pilots.build()
props = [kit.flatten(group, objs, 1.0) for group, objs in kit.parts.items()]
for obj in props:
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
kit.export(OUT / "equipment.glb", props, "q17m65n0ry")
write_scene()

if "--" not in sys.argv:
    for i, obj in enumerate(props):
        obj.location.x += 43 + (i % 4) * 2.5
        obj.location.y -= (i // 4) * 2.5
        obj.location.z += 1.0
    bpy.context.preferences.filepaths.save_version = 0
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                region = area.spaces.active.region_3d
                region.view_distance = 95
                region.view_location = (0, 0, 0)
                region.view_rotation = (0.79, 0.49, 0.19, 0.29)
                area.spaces.active.shading.color_type = "MATERIAL"
    bpy.ops.wm.save_as_mainfile(filepath=str(ART / "relay.blend"), compress=True)
