+++
id = "luna-renderer::MaterialSlots"
summary = "A list of materials for a mesh whose clusters use several material slots: cluster slot `s` draws `materials[s]`."
+++

An instance whose `luna-renderer::MeshInstance.material` names an entity holding `MaterialSlots` draws each cluster of its mesh with the material of the cluster's slot: slot `s` with `materials[s]`, none with the default material. Up to 16 slots; a slot past the last material draws whichever material the renderer placed after it. The glTF importer puts one on each mesh whose primitives use several materials.
