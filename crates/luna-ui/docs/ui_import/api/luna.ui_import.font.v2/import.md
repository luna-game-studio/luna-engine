+++
id = "luna.ui_import.font.v2.import"
summary = "Imports the font file in blob `luna-scene::source` of `source` and makes `asset` a font entity."
+++

Checks that blob `luna-scene::source` of `source` is a font file (TTF, OTF, TTC, OTC, WOFF or WOFF2, by the extensions `.ttf`, `.otf`, `.ttc`, `.otc`, `.woff` and `.woff2`) and makes `asset` a font entity: the file as blob `luna-ui::font_data`, and the component `luna-ui::UiFont` with its defaults unless it has one. Importing it again reloads the face, and the labels using it shape again. Rich text names such fonts by path (`[font=fonts/a.ttf]`, `[font name=fonts/a.ttf]`). `INVALID` for bytes that are not a font.
