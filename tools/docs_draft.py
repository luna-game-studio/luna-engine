#!/usr/bin/env python3
"""Drafts structured doc entries for what has none yet; a person then edits the drafts.

    # 1. let every module's docs check list what it misses
    rm -f target/docs-draft.jsonl
    LUNA_DOCS_DRAFT=$PWD/target/docs-draft.jsonl cargo test --workspace -- docs
    # 2. append drafts to the modules' doc files (and to crates/luna-abi/docs for abi.json)
    python3 tools/docs_draft.py target/docs-draft.jsonl

Sources: capability descriptors (summary, since), component and channel layouts (fields and
kinds) with the Rust doc comments of their structs, API table descriptions (`crates/*/api/
*.luna`: `doc`, input and output fields), and `abi.json` with the comments of `luna.h` for host
and C functions. Each draft is an `[entry <id> kind=…]` section appended to the module's first
doc file (a new file starts with `[docs]`), or for a component named `<crate>::X` to that
crate's first doc file.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAX_SUMMARY = 160


WORD = re.compile(r"^[A-Za-z_]([A-Za-z0-9_.\-]|::(?=.))*$")


def text_str(s):
    """A string value of the text format; JSON's escapes are a subset of its own."""
    return json.dumps(s, ensure_ascii=False)


def name_str(s):
    """A name: a word when it is one, else a string."""
    return s if WORD.match(s) and s not in ("true", "false", "none", "inf", "nan") else text_str(s)


def clean(text):
    """One line, with rustdoc links `[`X`]` turned into `X`."""
    text = re.sub(r"\[(`[^`]+`)\](\([^)]*\))?", r"\1", " ".join(text.split()))
    return text


def summary_of(text):
    """The first sentence of `text`, at most MAX_SUMMARY characters."""
    text = clean(text)
    m = re.match(r"(.+?[.!?])(\s|$)", text)
    s = m.group(1) if m else text
    if len(s) > MAX_SUMMARY:
        s = clause_cut(s[: MAX_SUMMARY - 1])
    return s or "TODO"


def clause_cut(text):
    """`text` up to its last clause break outside brackets and code, as a sentence; "TODO" if none."""
    depth, code, best = 0, False, -1
    for i, ch in enumerate(text):
        if ch == "`":
            code = not code
        elif not code and ch in "([{":
            depth += 1
        elif not code and ch in ")]}":
            depth -= 1
        elif not code and depth == 0 and ch in ";:," and i >= 40:
            best = i
    return text[:best].rstrip() + "." if best > 0 else "TODO"


assert clause_cut("A " * 30 + "(x, y), then `a; b` more; and more, cut (inside, here") == (
    "A " * 30 + "(x, y), then `a; b` more; and more."
)


def rust_docs(crate):
    """`{struct name: (doc, {field: doc})}` from `///` comments in a crate's sources."""
    out = {}
    src = ROOT / "crates" / crate / "src"
    for path in src.rglob("*.rs") if src.exists() else []:
        doc, struct, fields, depth = [], None, {}, 0
        for line in path.read_text().splitlines():
            t = line.strip()
            if t.startswith("///"):
                doc.append(t[3:].strip())
                continue
            m = re.match(r"(pub(\([a-z]+\))? )?struct (\w+)", t)
            if m and struct is None:
                struct, fields = m.group(3), {}
                out[struct] = (" ".join(doc), fields)
                depth = t.count("{") - t.count("}")
                if depth <= 0:
                    struct = None
            elif struct is not None:
                fm = re.match(r"(pub(\([a-z]+\))? )?(\w+)\s*:", t)
                if fm and doc:
                    fields[fm.group(3)] = " ".join(doc)
                depth += t.count("{") - t.count("}")
                if depth <= 0:
                    struct = None
            if not t.startswith("#["):
                doc = []
    return out


_docs_cache = {}


def struct_doc(name):
    if "::" not in name:
        return "", {}
    crate, short = name.split("::", 1)
    if crate not in _docs_cache:
        _docs_cache[crate] = rust_docs(crate)
    return _docs_cache[crate].get(short, ("", {}))


def field_lines(fields, docs):
    out = []
    for f in fields:
        ty = f.get("kind", "")
        if f.get("count", 1) != 1:
            ty += f"[{f['count']}]"
        s = docs.get(f["name"])
        s = f", summary = {text_str(clean(s))}" if s else ""
        out.append(f"    {{name = {name_str(f['name'])}, type = {name_str(ty)}{s}}},")
    return out


def entry(id, kind, summary, extra=()):
    head = f"[entry {id} kind={kind}]" if WORD.match(id) else f"[entry kind={kind}]\nid = {text_str(id)}"
    lines = ["", head, f"summary = {text_str(summary)}"]
    return "\n".join(lines + list(extra)) + "\n"


def api_docs():
    """`{"<table>.<entry>": {doc, input, output}}` from every API table description, with each
    layout's name and fields (`{name, kind, count}`)."""
    out = {}
    for path in ROOT.glob("crates/*/api/*.luna"):
        if path.name.endswith(".lock.luna"):
            continue
        text = path.read_text()
        table = re.search(r"^\[api (\S+)", text, re.M).group(1)
        for sec in re.split(r"^(?=\[function )", text, flags=re.M)[1:]:
            doc = re.search(r'^doc = (".*")$', sec, re.M)
            f = {"doc": json.loads(doc.group(1)) if doc else ""}
            for io in ("input", "output"):
                name = re.search(rf"^{io}\.name = (\S+)$", sec, re.M)
                found = re.search(rf"^{io}\.fields = \[(.*?)\]$", sec, re.M | re.S)
                fields = re.findall(
                    r"\{name = (\S+?), offset = \d+, kind = (\S+?), count = (\d+)\}",
                    found.group(1) if found else "",
                )
                f[io] = {
                    "name": name.group(1) if name else "",
                    "fields": [{"name": n, "kind": k, "count": int(c)} for n, k, c in fields],
                }
            entry_name = re.match(r"\[function (\S+)", sec).group(1)
            out[f"{table}.{entry_name}"] = f
    return out


def draft(item, apis):
    kind, id, desc = item["kind"], item["id"], item.get("descriptor") or {}
    if kind == "capability":
        extra = [f"since = {text_str(desc['since'])}"] if desc.get("since") else []
        return entry(id, kind, desc.get("summary") or "TODO", extra)
    if kind in ("component", "channel"):
        doc, fdocs = struct_doc(id)
        extra = []
        if doc and summary_of(doc) != clean(doc):
            extra.append(f"details = {text_str(clean(doc))}")
        if desc.get("fields"):
            extra += ["fields = ["] + field_lines(desc["fields"], fdocs) + ["]"]
        return entry(id, kind, summary_of(doc) if doc else "TODO", extra)
    if kind == "singleton":
        comps = ", ".join(f"`{c}`" for c in desc.get("components", []))
        s = f"The `{id}` singleton" + (f": holds {comps}." if comps else ".")
        return entry(id, kind, summary_of(s))
    if kind == "api":
        f = apis.get(id, {})
        extra = []
        if f.get("doc") and summary_of(f["doc"]) != clean(f["doc"]):
            extra.append(f"details = {text_str(f['doc'])}")
        if f.get("input", {}).get("fields"):
            extra += ["params = ["] + field_lines(f["input"]["fields"], {}) + ["]"]
        if f.get("output", {}).get("name"):
            extra.append(f"returns = {text_str(f['output']['name'])}")
        return entry(id, kind, summary_of(f.get("doc", "TODO")), extra)
    return entry(id, kind, "TODO")


# Parameter summaries by name: the ABI names its parameters the same way everywhere.
PARAMS = {
    "app": "The App.",
    "run": "The handle of the call in progress (`run_chunk`, `invoke` or an API call).",
    "ctx": "The load context handle passed to `luna_module_load`.",
    "len": "Length in bytes of the preceding pointer's data.",
    "out": "Receives the result.",
    "out_id": "Receives the id.",
    "out_entity": "Receives the entity id.",
    "out_next": "Receives the next unread sequence number.",
    "out_len": "Receives the length in bytes.",
    "out_count": "Receives the count.",
    "out_ptr": "Receives a pointer valid until the data changes.",
    "out_name": "Receives the name.",
    "out_api": "Receives the API handle.",
    "out_seq": "Receives the event's sequence number.",
    "out_handle": "Receives the handle.",
    "out_pinned": "Receives how many vertices were pinned.",
    "out_xyz": "Receives x, y, z per vertex.",
    "entity": "The entity id.",
    "component": "The component id.",
    "channel": "The channel id.",
    "blob": "The blob id.",
    "symbol": "The symbol id.",
    "system": "The module's own system number, passed back to `luna_module_run_chunk`.",
    "capability": "The module's own capability number, passed back to `luna_module_invoke`.",
    "json": "JSON text.",
    "name": "UTF-8 name.",
    "name_len": "Length of `name` in bytes.",
    "id": "The id.",
    "id_len": "Length of `id` in bytes.",
    "ptr": "The bytes.",
    "data": "The bytes.",
    "data_len": "Length of `data` in bytes.",
    "dst": "Where the bytes are copied.",
    "cap": "Capacity of `dst` in bytes.",
    "since": "The first sequence number to read.",
    "ids": "Component ids.",
    "count": "How many items the arrays hold.",
    "record": "The event record's bytes.",
    "record_len": "Length of `record` in bytes.",
    "payload": "The event payload's bytes.",
    "payload_len": "Length of `payload` in bytes.",
    "parent": "The parent entity.",
    "child": "The child entity.",
    "before": "The sibling to insert before, or 0 for last.",
    "node": "The UI node entity.",
    "settings": "Settings JSON, the object of the matching capability.",
    "settings_len": "Length of `settings` in bytes.",
    "desc": "The descriptor.",
    "desc_len": "Length of `desc` in bytes.",
    "args": "Arguments JSON; empty means `{}`.",
    "args_len": "Length of `args` in bytes.",
    "path": "UTF-8 path.",
    "path_len": "Length of `path` in bytes.",
    "callback": "Called for each chunk or invocation.",
    "user_data": "Passed to the callback unchanged.",
    "query": "The query.",
    "commands": "The deferred commands of the chunk.",
    "result": "The invocation's result slot.",
    "buf": "The buffer to release.",
    "api": "The API table (name or handle).",
    "api_len": "Length of `api` in bytes.",
    "entry": "The entry's index in the table.",
    "input": "The entry's input bytes.",
    "input_len": "Length of `input`: exactly the entry's input size.",
    "output": "Where the entry's output is written.",
    "output_cap": "Capacity of `output`: at least the entry's output size.",
    "minor": "The minor version needed at least.",
    "level": "0 error, 1 warn, 2 info, 3 debug.",
    "row": "The row of the chunk.",
    "stage": "One of `LUNA_STAGE_*`.",
    "parallel": "Run chunks on worker threads.",
    "port": "The bridge's port; 0 for 7710.",
    "text": "UTF-8 text.",
    "width": "Width in pixels.",
    "height": "Height in pixels.",
    "rgba": "RGBA8 pixels, row by row.",
    "hotspot_x": "Hotspot x in pixels.",
    "hotspot_y": "Hotspot y in pixels.",
    "primary": "1 for the Linux primary selection, 0 for the clipboard.",
    "purpose": "One of `LUNA_TEXT_PURPOSE_*`.",
    "area": "The caret rectangle in physical pixels.",
    "dt": "Seconds the frame advances.",
    "channels": "Also save the events channels keep.",
    "remap": "Add the snapshot's entities as new ones instead of replacing the Registry.",
    "uri": "The URI to open.",
    "kind": "The kind name.",
    "kind_len": "Length of `kind` in bytes.",
    "props_json": "Props JSON: component fields by short component name.",
    "type": "The type name.",
    "type_len": "Length of `type` in bytes.",
    "capacity": "Events the channel keeps.",
    "cursor": "The read position; moved past the events read.",
}


def param_summary(name):
    return PARAMS.get(name, f"The `{name}` argument.")


def header_comments():
    """`{C function: comment text}` from luna.h, without the `# Safety` part."""
    out, doc = {}, []
    for line in (ROOT / "crates/luna-capi/include/luna.h").read_text().splitlines():
        if line.startswith("//"):
            doc.append(line[2:].strip())
            continue
        m = re.search(r"\b(luna_\w+)\(", line)
        if m and doc:
            text = "\n".join(doc).split("# Safety")[0].strip()
            out[m.group(1)] = " ".join(text.split())
        doc = []
    return out


def existing_ids(files):
    ids = set()
    for f in files:
        text = f.read_text()
        ids |= set(re.findall(r"^\[entry ([^ \]=]+)[ \]]", text, re.M))
        ids |= set(re.findall(r'^id = "([^"]+)"', text, re.M))
    return ids


def append(path, entries):
    """Appends draft sections to a doc file, starting a new file with `[docs]`."""
    path.parent.mkdir(parents=True, exist_ok=True)
    head = "" if path.exists() else "[docs]\n"
    with open(path, "a") as fh:
        fh.write(head + "".join(entries))


def draft_abi():
    """Appends host and C function drafts missing from crates/luna-abi/docs."""
    abi = json.loads((ROOT / "crates/luna-abi/abi.json").read_text())
    docs = ROOT / "crates/luna-abi/docs"
    have = existing_ids(docs.glob("*.luna"))
    header = header_comments()
    out = {"host": [], "capi": []}
    for f in abi["functions"]:
        if f["name"] in have:
            continue
        surface = f["surfaces"][0]
        text = f.get("doc") or header.get(f["name"], "")
        params = [
            f"    {{name = {name_str(p['name'])}, type = {name_str(p['type'])}, summary = {text_str(param_summary(p['name']))}}},"
            for p in f["params"]
        ]
        extra = [f"details = {text_str(text)}"] if text and summary_of(text) != text else []
        extra += ["params = ["] + params + ["]"] if params else []
        extra += [f"returns = {text_str(f['result'])}", f"since = \"2.{f['since']}\""]
        if f.get("deprecated"):
            extra.append(f"deprecated = {text_str(f['deprecated'])}")
        kind = "host_function" if surface == "host" else "c_function"
        out[surface].append(entry(f["name"], kind, summary_of(text) if text else "TODO", extra))
    for surface, entries in out.items():
        if entries:
            append(docs / f"{surface}.luna", entries)
            print(f"{len(entries)} drafts -> crates/luna-abi/docs/{surface}.luna")


def main():
    draft_abi()
    if len(sys.argv) < 2:
        return
    apis = api_docs()
    seen, by_file = set(), {}
    for line in Path(sys.argv[1]).read_text().splitlines():
        item = json.loads(line)
        key = (item["kind"], item["id"])
        if key in seen:
            continue
        seen.add(key)
        files = item["files"]
        # the core lists the host and C function files first; those take only functions
        target = next((f for f in files if not f.startswith("crates/luna-abi/")), None)
        if "::" in item["id"]:
            crate = item["id"].split("::")[0]
            own = [f for f in files if f.startswith(f"crates/{crate}/")]
            target = own[0] if own else target
        if target is None:
            print(f"no doc file for {item['module']}: {key}", file=sys.stderr)
            continue
        if not target.endswith(".luna"):
            target += "/" + item["module"].rsplit(".", 1)[-1] + ".luna"
        by_file.setdefault(target, []).append(draft(item, apis))
    for target, entries in sorted(by_file.items()):
        append(ROOT / target, entries)
        print(f"{len(entries)} drafts -> {target}")


if __name__ == "__main__":
    main()
