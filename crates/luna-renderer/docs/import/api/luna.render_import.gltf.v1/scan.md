+++
id = "luna.render_import.gltf.v1.scan"
summary = "Names the buffers (`file`) and images (`asset`) a glTF or GLB file keeps outside itself."
+++

Writes into blob `luna-scene::deps` of `source` what the glTF or GLB file in its blob `luna-scene::source` names outside itself, each once and percent-decoded: `file <path>` for each buffer and `asset <path>` for each image (data URIs are inside). `INVALID` for a file that is not glTF; `FAILED` in the browser.
