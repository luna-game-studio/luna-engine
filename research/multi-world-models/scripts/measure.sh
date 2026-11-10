#!/bin/bash
# Counts, on the engine as it stands, what each multi-World model has to touch. Read-only; runs
# locally (no build).
cd "$(dirname "$0")/../../.." || exit 1

count() { grep -rhoE "$1" "${@:2}" 2>/dev/null | wc -l; }
crates_with() { grep -rlE "$1" crates/*/src | cut -d/ -f2 | sort -u | wc -l; }
src() { find crates -path '*/src/*' -name '*.rs'; }
tests() { find crates -path '*/tests/*' -name '*.rs'; }

echo "== Uses of the one World through an App"
echo "app.world in src (inline unit tests included): $(count '\bapp\.world\b' $(src))"
echo "app.world in tests/:                           $(count '\bapp\.world\b' $(tests))"
echo "crates using app.world:                        $(grep -rlE '\bapp\.world\b' crates | cut -d/ -f2 | sort -u | wc -l)"

echo "== Module host"
echo "impl Module for (src):                         $(count 'impl Module for' $(src))"
echo "capability registration sites (.capability():  $(count '\.capability\(' $(src)) in $(crates_with '\.capability\(') crates"
echo "ModuleCache/Slot statics (per-World caches):   $(count 'static [A-Z_]+: (luna_app::)?(ModuleCache|Slot)<' $(src))"

echo "== World-wide state that one World holds once"
echo "singleton lookups (find_singleton/.singleton(): $(count '(find_singleton|\.singleton)\(' $(src)) in $(crates_with '(find_singleton|\.singleton)\(') crates"
echo "FixedTime / Time mentions:                     $(count '\b(FixedTime|Time)\b' $(src))"
echo "queries built (.query::< / QueryState<):        $(count '\.query::<|QueryState<' $(src))"
echo "systems registered (SystemDesc::new / add_system): $(count 'SystemDesc::new\(|\.add_system\(' $(src))"

echo "== Surfaces"
python3 - <<'EOF'
import json
a = json.load(open('crates/luna-abi/abi.json'))
fs = a['functions']
capi = [f for f in fs if 'capi' in f['surfaces']]
host = [f for f in fs if 'host' in f['surfaces']]
on_app = [f for f in capi if f['params'] and f['params'][0]['type'] == 'LunaApp*']
print(f"ABI {a['abi']['major']}.{a['abi']['minor']}: C functions {len(capi)}, taking LunaApp* {len(on_app)}; hot host functions {len(host)}")
EOF
echo "hot example statics holding ids/cursors:       $(count 'static [A-Z_]+: Atomic' $(find crates/luna-example-hot-* -name '*.rs'))"
echo "MCP tools:                                     $(grep -rhoE '"luna_(invoke|search|describe|read_doc)"' crates/luna-mcp/src | sort -u | wc -l)"

echo "== Renderer"
awk '/^pub\(crate\) struct Gpu \{/{f=1;next} f&&/^\}/{exit} f&&/^    (pub )?[a-z_]+:/{n++} END{print "fields of the renderer cache Gpu: " n}' crates/luna-renderer/src/gpu.rs
