# Text is parley and the fontations crates behind luna's own glyph model

`luna-text` shapes and lays out text with parley 0.12 (HarfRust shaping, ICU4X segmentation and BiDi, fontique fallback), reads outlines, hinting and colour glyphs with skrifa, rasterizes with zeno, packs atlases with etagere and generates MSDF with fdsm. It exposes luna's own visual-order glyph-run model (Godot's glyph flags and carets) instead of parley's types, and implements what parley lacks: ellipsis and trimming, kashida justification, tab stops, visible-character limits, structured BiDi overrides and multi-caret editing with undo. We chose parley because the Rust ecosystem converged on it (Bevy, Masonry, Slint; egui on the same fontations crates), it builds for wasm32 and it handles complex scripts with dictionary line breaking. The wrapper exists because parley's 0.x API changes between releases, and because accessibility, carets, rich-text effects and Godot's text oracles all need one stable glyph model.

## Considered options

- **cosmic-text**: rejected. No IME preedit model, no COLRv1, Unicode 15 line breaking without dictionaries, older fontations majors.
- **FreeType + HarfBuzz + ICU (Godot's stack)**: rejected. C dependencies complicate the wasm32 build.

## Consequences

- skrifa is pinned to the version parley_engine uses, so there is one fontations copy; upgrading parley is a ticket of its own.
- ICU4X dictionary data (~3 MB) is a feature, opt-in on the web. Browsers expose no system fonts, so fallback fonts are fetched packs there.
- Graphite shaping is not supported. SVG-in-OpenType glyphs are rendered with resvg, which `luna-ui` already uses for icons.
