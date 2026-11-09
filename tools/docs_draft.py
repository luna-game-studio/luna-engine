#!/usr/bin/env python3
"""Drafts structured doc entries for what has none yet; a person then edits the drafts.

    # 1. let every module's docs check list what it misses
    rm -f target/docs-draft.jsonl
    LUNA_DOCS_DRAFT=$PWD/target/docs-draft.jsonl cargo test --workspace -- docs
    # 2. append drafts to the modules' doc files (and to crates/luna-abi/docs for abi.json)
    python3 tools/docs_draft.py target/docs-draft.jsonl

Sources: capability descriptors (summary, since), component and channel layouts (fields and
kinds) with the Rust doc comments of their structs, API table descriptions (`crates/*/api/
*.json`: `doc`, input and output fields), and `abi.json` with the comments of `luna.h` for host
and C functions. Each draft is appended to the module's first doc file, or for a component named
`<crate>::X` to that crate's first doc file.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAX_SUMMARY = 160


def toml_str(s):
    return json.dumps(s, ensure_ascii=False)


def summary_of(text):
    """The first sentence of `text`, at most MAX_SUMMARY characters."""
    text = " ".join(text.split())
    m = re.match(r"(.+?[.!?])(\s|$)", text)
    s = m.group(1) if m else text
    if len(s) > MAX_SUMMARY:
        s = s[: MAX_SUMMARY - 1].rsplit(" ", 1)[0] + "…"
    return s or "TODO"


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
        s = docs.get(f["name"], "TODO")
        out.append(f"  {{ name = {toml_str(f['name'])}, type = {toml_str(ty)}, summary = {toml_str(s)} }},")
    return out


def entry(id, kind, summary, extra=()):
    lines = ["", "[[entry]]", f"id = {toml_str(id)}", f"kind = {toml_str(kind)}", f"summary = {toml_str(summary)}"]
    return "\n".join(lines + list(extra)) + "\n"


def api_docs():
    """`{"<table>.<entry>": function description}` from every API table description."""
    out = {}
    for path in ROOT.glob("crates/*/api/*.json"):
        if path.name.endswith(".lock.json"):
            continue
        d = json.loads(path.read_text())
        for f in d["functions"]:
            out[f"{d['api']['name']}.{f['name']}"] = f
    return out


def draft(item, apis):
    kind, id, desc = item["kind"], item["id"], item.get("descriptor") or {}
    if kind == "capability":
        extra = [f"since = {toml_str(desc['since'])}"] if desc.get("since") else []
        return entry(id, kind, desc.get("summary") or "TODO", extra)
    if kind in ("component", "channel"):
        doc, fdocs = struct_doc(id)
        extra = []
        if desc.get("fields"):
            extra = ["fields = ["] + field_lines(desc["fields"], fdocs) + ["]"]
        return entry(id, kind, summary_of(doc) if doc else "TODO", extra)
    if kind == "singleton":
        comps = ", ".join(f"`{c}`" for c in desc.get("components", []))
        s = f"The `{id}` singleton" + (f": holds {comps}." if comps else ".")
        return entry(id, kind, summary_of(s))
    if kind == "api":
        f = apis.get(id, {})
        extra = []
        if f.get("doc"):
            extra.append(f"details = {toml_str(f['doc'])}")
        if f.get("input", {}).get("fields"):
            extra += ["params = ["] + field_lines(f["input"]["fields"], {}) + ["]"]
        if f.get("output", {}).get("name"):
            extra.append(f"returns = {toml_str(f['output']['name'])}")
        return entry(id, kind, summary_of(f.get("doc", "TODO")), extra)
    return entry(id, kind, "TODO")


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
        ids |= set(re.findall(r'^id = "([^"]+)"', f.read_text(), re.M))
    return ids


def draft_abi():
    """Appends host and C function drafts missing from crates/luna-abi/docs."""
    abi = json.loads((ROOT / "crates/luna-abi/abi.json").read_text())
    docs = ROOT / "crates/luna-abi/docs"
    have = existing_ids(docs.glob("*.toml"))
    header = header_comments()
    out = {"host": [], "capi": []}
    for f in abi["functions"]:
        if f["name"] in have:
            continue
        surface = f["surfaces"][0]
        text = f.get("doc") or header.get(f["name"], "")
        params = [
            f"  {{ name = {toml_str(p['name'])}, type = {toml_str(p['type'])}, summary = \"TODO\" }},"
            for p in f["params"]
        ]
        extra = [f"details = {toml_str(text)}"] if text and summary_of(text) != text else []
        extra += ["params = ["] + params + ["]"] if params else []
        extra += [f"returns = {toml_str(f['result'])}", f"since = \"2.{f['since']}\""]
        if f.get("deprecated"):
            extra.append(f"deprecated = {toml_str(f['deprecated'])}")
        kind = "host_function" if surface == "host" else "c_function"
        out[surface].append(entry(f["name"], kind, summary_of(text) if text else "TODO", extra))
    for surface, entries in out.items():
        if entries:
            with open(docs / f"{surface}.toml", "a") as fh:
                fh.write("".join(entries))
            print(f"{len(entries)} drafts -> crates/luna-abi/docs/{surface}.toml")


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
        target = files[0] if files else None
        if "::" in item["id"]:
            crate = item["id"].split("::")[0]
            own = [f for f in files if f.startswith(f"crates/{crate}/")]
            target = own[0] if own else target
        if target is None:
            print(f"no doc file for {item['module']}: {key}", file=sys.stderr)
            continue
        if not target.endswith(".toml"):
            target += "/" + item["module"].rsplit(".", 1)[-1] + ".toml"
        by_file.setdefault(target, []).append(draft(item, apis))
    for target, entries in sorted(by_file.items()):
        path = ROOT / target
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "a") as fh:
            fh.write("".join(entries))
        print(f"{len(entries)} drafts -> {target}")


if __name__ == "__main__":
    main()
