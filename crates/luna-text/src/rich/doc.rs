//! The rich-text document (Godot's RichTextLabel item tree): items in insertion order, which is
//! the tree's pre-order, each naming its enclosing tag; paragraphs per frame; the push / pop
//! API; invalidation marks for layout.

/// A colour, RGBA in the UI colour space.
pub type Rgba = [f32; 4];

/// Horizontal alignment of a paragraph (Godot's `HorizontalAlignment`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Fill,
}

/// Base direction of a paragraph (Godot's `Control.TextDirection`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TextDir {
    #[default]
    Auto,
    Ltr,
    Rtl,
    /// The next enclosing paragraph's, else the owner's.
    Inherited,
}

/// Structured-text BiDi override of a paragraph (Godot's `StructuredTextParser`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum StParser {
    #[default]
    Default,
    Uri,
    File,
    Email,
    List,
    GdScript,
    Custom,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum ListType {
    Numbers,
    Letters,
    Roman,
    #[default]
    Dots,
}

/// Which theme font a font item stands for; `Custom` is the item's own font.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum DefaultFont {
    Normal,
    Bold,
    Italics,
    BoldItalics,
    Mono,
    #[default]
    Custom,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum MetaUnderline {
    Never,
    #[default]
    Always,
    OnHover,
}

/// Inline alignment of images and tables (Godot's `InlineAlignment` bits).
pub const INLINE_TOP: u8 = 0;
pub const INLINE_CENTER: u8 = 5;
pub const INLINE_BOTTOM: u8 = 14;
/// Image point bits.
pub const INLINE_CENTER_TO: u8 = 1;
pub const INLINE_BASELINE_TO: u8 = 3;
pub const INLINE_BOTTOM_TO: u8 = 2;
/// Text point bits.
pub const INLINE_TO_CENTER: u8 = 4;
pub const INLINE_TO_BASELINE: u8 = 8;
pub const INLINE_TO_BOTTOM: u8 = 12;

/// Image size units.
pub const UNIT_PIXEL: u8 = 0;
pub const UNIT_PERCENT: u8 = 1;
pub const UNIT_EM: u8 = 2;

/// Justification default of paragraphs: kashidas, word gaps, the last line skipped unless it is
/// the only one (`luna_text::JustifyFlags` bits).
pub const DEFAULT_JUSTIFY: u16 = 163;

/// Font variation options of `[font]` and `[otf]` (stored; the owner applies them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontOptions {
    /// Glyph, space, top and bottom spacing.
    pub spacing: [Option<i32>; 4],
    pub embolden: Option<f32>,
    pub face_index: Option<i32>,
    pub slant: Option<f32>,
    pub variations: Vec<([u8; 4], f32)>,
    pub features: Vec<([u8; 4], f32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontItem {
    pub kind: DefaultFont,
    /// The owner's font reference (`Custom`), else none.
    pub font: Option<u64>,
    /// Pixels; 0 or less inherits.
    pub size: i32,
    /// The size follows the theme font's size.
    pub def_size: bool,
    pub options: Option<Box<FontOptions>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphItem {
    pub alignment: Align,
    pub direction: TextDir,
    /// Empty: the owner's language.
    pub language: String,
    pub st_parser: StParser,
    /// `luna_text::JustifyFlags` bits used by `Align::Fill`.
    pub justify: u16,
    /// Distances between tab stops; empty uses the owner's.
    pub tab_stops: Vec<f32>,
}

impl Default for ParagraphItem {
    fn default() -> Self {
        Self {
            alignment: Align::Left,
            direction: TextDir::Inherited,
            language: String::new(),
            st_parser: StParser::Default,
            justify: DEFAULT_JUSTIFY,
            tab_stops: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub level: i32,
    pub list_type: ListType,
    pub capitalize: bool,
    pub bullet: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageItem {
    /// The owner's texture reference.
    pub image: u64,
    /// The texture's size.
    pub texture_size: [f32; 2],
    /// Requested width and height; 0 keeps the aspect or the texture's size.
    pub width: f32,
    pub height: f32,
    pub width_unit: u8,
    pub height_unit: u8,
    pub color: Rgba,
    pub inline_align: u8,
    /// Position and size in the texture; no area uses all of it.
    pub region: [f32; 4],
    pub pad: bool,
    pub tooltip: String,
    pub alt: String,
    /// Images sharing a key are updated together.
    pub key: Option<String>,
    /// The size laid out at (written by [`RichDoc::add_image`]).
    pub size: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub expand: bool,
    pub shrink: bool,
    pub ratio: i32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableItem {
    pub columns: Vec<Column>,
    pub inline_align: u8,
    pub align_to_row: i32,
    pub name: String,
}

/// The document root (item 0) or a table cell: its paragraphs.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameItem {
    pub cell: bool,
    /// The first item of each paragraph; the last may not have one yet.
    pub lines: Vec<Option<u32>>,
    pub odd_row_bg: Rgba,
    pub even_row_bg: Rgba,
    pub border: Rgba,
    pub min_size: [f32; 2],
    pub max_size: [f32; 2],
    /// Left, top, right, bottom.
    pub padding: [f32; 4],
}

impl FrameItem {
    fn new(cell: bool) -> Self {
        Self {
            cell,
            lines: vec![None],
            odd_row_bg: [0.0; 4],
            even_row_bg: [0.0; 4],
            border: [0.0; 4],
            min_size: [-1.0; 2],
            max_size: [-1.0; 2],
            padding: [0.0; 4],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropcapItem {
    pub text: String,
    /// None: the theme's normal font.
    pub font: Option<u64>,
    pub size: i32,
    /// Left, top, right, bottom.
    pub margins: [f32; 4],
    pub color: Rgba,
    pub outline_size: i32,
    pub outline_color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    Frame(Box<FrameItem>),
    Text(String),
    Image(Box<ImageItem>),
    Newline,
    Font(FontItem),
    FontSize(i32),
    Color(Rgba),
    OutlineSize(i32),
    OutlineColor(Rgba),
    /// Alpha 0: the text colour at the theme's underline alpha.
    Underline(Rgba),
    Strikethrough(Rgba),
    Paragraph(ParagraphItem),
    Indent(i32),
    List(ListItem),
    Table(Box<TableItem>),
    Fade {
        start: i32,
        length: i32,
    },
    Shake {
        strength: i32,
        rate: f32,
        connected: bool,
    },
    Wave {
        frequency: f32,
        amplitude: f32,
        connected: bool,
    },
    Tornado {
        radius: f32,
        frequency: f32,
        connected: bool,
    },
    Rainbow {
        saturation: f32,
        value: f32,
        frequency: f32,
        speed: f32,
    },
    Pulse {
        color: Rgba,
        frequency: f32,
        ease: f32,
    },
    BgColor(Rgba),
    FgColor(Rgba),
    Meta {
        meta: String,
        underline: MetaUnderline,
        tooltip: String,
    },
    Hint(String),
    Dropcap(Box<DropcapItem>),
    /// A custom effect by its BBCode name, with its `key=value` options.
    CustomFx {
        name: String,
        env: Vec<(String, String)>,
    },
    Context,
    Language(String),
}

impl ItemKind {
    /// Becomes the current item when pushed (a `pop` closes it).
    fn enters(&self) -> bool {
        !matches!(
            self,
            ItemKind::Text(_) | ItemKind::Image(_) | ItemKind::Newline | ItemKind::Dropcap(_)
        )
    }

    /// Styles text without laying out anything of its own.
    fn formatting(&self) -> bool {
        matches!(
            self,
            ItemKind::Font(_)
                | ItemKind::Color(_)
                | ItemKind::Underline(_)
                | ItemKind::Strikethrough(_)
                | ItemKind::Indent(_)
        )
    }

    /// Characters the item adds to the document.
    fn chars(&self) -> u32 {
        match self {
            ItemKind::Text(t) => t.chars().count() as u32,
            ItemKind::Image(_) | ItemKind::Newline => 1,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: ItemKind,
    /// The enclosing tag (none for the root).
    pub parent: Option<u32>,
    /// The frame whose paragraphs the item is in.
    pub frame: u32,
    /// Its paragraph in that frame.
    pub line: u32,
    /// Document characters before it.
    pub char_ofs: u32,
    /// One past its last descendant.
    pub end: u32,
}

/// A rich-text document built by the push / pop API or BBCode ([`RichDoc::append_text`]).
#[derive(Clone, Debug)]
pub struct RichDoc {
    items: Vec<Item>,
    current: u32,
    current_frame: u32,
    char_ofs: u32,
    /// BBCode tags still open, innermost last.
    pub(crate) tag_stack: Vec<String>,
    pub(crate) parsing: bool,
    internal: bool,
    modified: bool,
    first_invalid_line: u32,
}

impl Default for RichDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl RichDoc {
    pub fn new() -> Self {
        let mut d = Self {
            items: vec![],
            current: 0,
            current_frame: 0,
            char_ofs: 0,
            tag_stack: vec![],
            parsing: false,
            internal: false,
            modified: false,
            first_invalid_line: 0,
        };
        d.clear();
        d
    }

    /// Every item; item 0 is the root frame.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The innermost open item.
    pub fn current(&self) -> u32 {
        self.current
    }

    /// Whether the document was edited through this API since the last [`Self::clear`] (Godot's
    /// `stack_externally_modified`; edits during [`Self::set_text`] do not count).
    pub fn modified(&self) -> bool {
        self.modified
    }

    fn frame(&self, f: u32) -> &FrameItem {
        match &self.items[f as usize].kind {
            ItemKind::Frame(fr) => fr,
            _ => unreachable!("frames are frame items"),
        }
    }

    fn frame_mut(&mut self, f: u32) -> &mut FrameItem {
        match &mut self.items[f as usize].kind {
            ItemKind::Frame(fr) => fr,
            _ => unreachable!("frames are frame items"),
        }
    }

    /// The first item of each paragraph of the root frame.
    pub fn lines(&self) -> &[Option<u32>] {
        &self.frame(0).lines
    }

    pub fn paragraph_count(&self) -> usize {
        self.lines().len()
    }

    /// The first root paragraph that needs shaping again.
    pub fn first_invalid_line(&self) -> u32 {
        self.first_invalid_line
    }

    /// Every paragraph is laid out.
    pub fn mark_valid(&mut self) {
        self.first_invalid_line = self.lines().len() as u32;
    }

    /// Root paragraphs before `paragraph` are laid out, the rest are not.
    pub fn mark_valid_to(&mut self, paragraph: usize) {
        self.first_invalid_line = paragraph.min(self.lines().len()) as u32;
    }

    /// Every paragraph needs shaping again.
    pub fn invalidate_all(&mut self) {
        self.first_invalid_line = 0;
    }

    /// Paragraphs from `paragraph` on need shaping again (Godot's `invalidate_paragraph`);
    /// false when there is no such paragraph.
    pub fn invalidate_paragraph(&mut self, paragraph: usize) -> bool {
        if paragraph >= self.paragraph_count() {
            return false;
        }
        self.first_invalid_line = self.first_invalid_line.min(paragraph as u32);
        true
    }

    fn invalidate_current_line(&mut self) {
        let last = self.lines().len() as u32 - 1;
        self.first_invalid_line = self.first_invalid_line.min(last);
    }

    /// Removes everything (Godot's `clear`): one empty paragraph, no open tags.
    pub fn clear(&mut self) {
        self.items = vec![Item {
            kind: ItemKind::Frame(Box::new(FrameItem::new(false))),
            parent: None,
            frame: 0,
            line: 0,
            char_ofs: 0,
            end: 1,
        }];
        self.current = 0;
        self.current_frame = 0;
        self.char_ofs = 0;
        self.tag_stack.clear();
        self.modified = false;
        self.first_invalid_line = 0;
    }

    /// Replaces the document with `text`, as BBCode or plain text (Godot's `set_text`): not an
    /// edit through the API.
    pub fn set_text(&mut self, text: &str, bbcode: bool, env: &crate::rich::BbcodeEnv) {
        self.clear();
        self.internal = true;
        if bbcode {
            self.append_text(text, env);
        } else {
            self.add_text(text);
        }
        self.internal = false;
    }

    fn is(&self, i: u32, f: impl Fn(&ItemKind) -> bool) -> bool {
        f(&self.items[i as usize].kind)
    }

    fn in_table(&self) -> bool {
        self.is(self.current, |k| matches!(k, ItemKind::Table(_)))
    }

    /// The ancestors of `i`, itself first.
    pub fn chain(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(i), |&i| self.items[i as usize].parent)
    }

    fn add_item(&mut self, kind: ItemKind, ensure_newline: bool) -> u32 {
        if !self.internal {
            self.modified = true;
        }
        let enter = kind.enters();
        if enter && !self.parsing && !self.tag_stack.is_empty() {
            self.tag_stack.push("?".into());
        }
        let idx = self.items.len() as u32;
        let chars = kind.chars();
        self.items.push(Item {
            kind,
            parent: Some(self.current),
            frame: self.current_frame,
            line: 0,
            char_ofs: self.char_ofs,
            end: idx + 1,
        });
        self.char_ofs += chars;
        for a in self.chain(self.current).collect::<Vec<_>>() {
            self.items[a as usize].end = idx + 1;
        }
        if enter {
            self.current = idx;
        }
        let f = self.current_frame;
        if ensure_newline {
            let from = *self.frame(f).lines.last().unwrap();
            if self.has_layout(from, idx) {
                self.invalidate_current_line();
                self.frame_mut(f).lines.push(None);
            }
        }
        let lines = &mut self.frame_mut(f).lines;
        let last = lines.len() - 1;
        lines[last].get_or_insert(idx);
        self.items[idx as usize].line = last as u32;
        self.invalidate_current_line();
        idx
    }

    /// Whether `from` or an item under it other than `to` lays something out (Godot's
    /// `_find_layout_subitem`).
    fn has_layout(&self, from: Option<u32>, to: u32) -> bool {
        let Some(from) = from else {
            return false;
        };
        let end = self.items[from as usize].end;
        (from..end).any(|x| x != to && !self.items[x as usize].kind.formatting())
    }

    /// The last direct child of `i`.
    fn last_child(&self, i: u32) -> Option<u32> {
        let last = self.items[i as usize].end - 1;
        (last != i)
            .then(|| {
                self.chain(last)
                    .find(|&c| self.items[c as usize].parent == Some(i))
            })
            .flatten()
    }

    /// Adds text: each `\n` ends a paragraph, `\r` breaks a line inside one; nothing goes
    /// straight into a table.
    pub fn add_text(&mut self, text: &str) {
        if self.in_table() {
            return;
        }
        let t = text.replace("\r\n", "\n");
        let mut pieces = t.split('\n').peekable();
        while let Some(piece) = pieces.next() {
            if !piece.is_empty() {
                let last = self.last_child(self.current);
                match last.map(|l| &mut self.items[l as usize].kind) {
                    Some(ItemKind::Text(s)) => {
                        s.push_str(piece);
                        self.char_ofs += piece.chars().count() as u32;
                        if !self.internal {
                            self.modified = true;
                        }
                        self.invalidate_current_line();
                    }
                    _ => {
                        self.add_item(ItemKind::Text(piece.into()), false);
                    }
                }
            }
            if pieces.peek().is_some() {
                self.newline_item();
            }
        }
    }

    fn newline_item(&mut self) {
        self.add_item(ItemKind::Newline, false);
        let f = self.current_frame;
        self.frame_mut(f).lines.push(None);
        self.invalidate_current_line();
    }

    /// Ends the paragraph (Godot's `add_newline`); nothing inside a table.
    pub fn add_newline(&mut self) {
        if !self.in_table() {
            self.newline_item();
        }
    }

    /// Adds an inline image; false inside a table, for an empty texture or a negative size.
    pub fn add_image(&mut self, mut img: ImageItem) -> bool {
        let [tw, th] = img.texture_size;
        if self.in_table() || tw <= 0.0 || th <= 0.0 || img.width < 0.0 || img.height < 0.0 {
            return false;
        }
        img.size = image_size(img.texture_size, img.width, img.height, img.region);
        self.add_item(ItemKind::Image(Box::new(img)), false);
        true
    }

    /// Texture `image` changed to `texture_size` (Godot's `_texture_changed`): its images take
    /// the new size and, when a laid-out size changed, every paragraph is laid out again.
    /// Returns whether one changed.
    pub fn texture_changed(&mut self, image: u64, texture_size: [f32; 2]) -> bool {
        let mut changed = false;
        for it in &mut self.items {
            if let ItemKind::Image(img) = &mut it.kind
                && img.image == image
            {
                img.texture_size = texture_size;
                let size = image_size(texture_size, img.width, img.height, img.region);
                changed |= std::mem::replace(&mut img.size, size) != size;
            }
        }
        if changed {
            self.invalidate_all();
        }
        changed
    }

    /// Adds a horizontal rule: a paragraph of `alignment` holding the `rule` texture `width` ×
    /// `height` (each in percent of the line width or in pixels).
    #[allow(clippy::too_many_arguments)]
    pub fn add_hr(
        &mut self,
        rule: (u64, [f32; 2]),
        width: i32,
        height: i32,
        color: Rgba,
        alignment: Align,
        width_in_percent: bool,
        height_in_percent: bool,
    ) -> bool {
        if self.in_table() || width < 0 || height < 0 {
            return false;
        }
        let p = ParagraphItem {
            alignment,
            ..ParagraphItem::default()
        };
        self.add_item(ItemKind::Paragraph(p), true);
        let (w, h) = (width as f32, height as f32);
        let img = ImageItem {
            image: rule.0,
            texture_size: rule.1,
            width: w,
            height: h,
            width_unit: if width_in_percent {
                UNIT_PERCENT
            } else {
                UNIT_PIXEL
            },
            height_unit: if height_in_percent {
                UNIT_PERCENT
            } else {
                UNIT_PIXEL
            },
            color,
            inline_align: INLINE_CENTER,
            size: image_size(rule.1, w, h, [0.0; 4]),
            ..ImageItem::default()
        };
        self.add_item(ItemKind::Image(Box::new(img)), false);
        self.close_current();
        true
    }

    pub(crate) fn push(&mut self, kind: ItemKind, ensure_newline: bool) -> bool {
        if self.in_table() {
            return false;
        }
        self.add_item(kind, ensure_newline);
        true
    }

    /// Text in the owner's font `font`, `size` pixels (0 inherits).
    pub fn push_font(&mut self, font: u64, size: i32) -> bool {
        let f = FontItem {
            kind: DefaultFont::Custom,
            font: Some(font),
            size,
            def_size: false,
            options: None,
        };
        self.push(ItemKind::Font(f), false)
    }

    /// Text in a theme font, optionally varied by `options`, at `size` (0 or less: the theme
    /// font's size).
    pub fn push_theme_font(
        &mut self,
        kind: DefaultFont,
        size: i32,
        options: Option<FontOptions>,
    ) -> bool {
        let f = FontItem {
            kind,
            font: None,
            size,
            def_size: size <= 0,
            options: options.map(Box::new),
        };
        self.push(ItemKind::Font(f), false)
    }

    /// The nearest font item enclosing `i`, itself included.
    pub fn find_font(&self, i: u32) -> Option<&FontItem> {
        self.chain(i)
            .find_map(|c| match &self.items[c as usize].kind {
                ItemKind::Font(f) => Some(f),
                _ => None,
            })
    }

    pub fn push_normal(&mut self) -> bool {
        self.push_theme_font(DefaultFont::Normal, 0, None)
    }

    /// Bold, or bold italics inside an italics font.
    pub fn push_bold(&mut self) -> bool {
        let italics = self
            .find_font(self.current)
            .is_some_and(|f| f.kind == DefaultFont::Italics);
        let kind = match italics {
            true => DefaultFont::BoldItalics,
            false => DefaultFont::Bold,
        };
        self.push_theme_font(kind, 0, None)
    }

    /// Italics, or bold italics inside a bold font.
    pub fn push_italics(&mut self) -> bool {
        let bold = self
            .find_font(self.current)
            .is_some_and(|f| f.kind == DefaultFont::Bold);
        let kind = match bold {
            true => DefaultFont::BoldItalics,
            false => DefaultFont::Italics,
        };
        self.push_theme_font(kind, 0, None)
    }

    pub fn push_bold_italics(&mut self) -> bool {
        self.push_theme_font(DefaultFont::BoldItalics, 0, None)
    }

    pub fn push_mono(&mut self) -> bool {
        self.push_theme_font(DefaultFont::Mono, 0, None)
    }

    pub fn push_font_size(&mut self, size: i32) -> bool {
        self.push(ItemKind::FontSize(size), false)
    }

    pub fn push_outline_size(&mut self, size: i32) -> bool {
        self.push(ItemKind::OutlineSize(size), false)
    }

    pub fn push_color(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::Color(color), false)
    }

    pub fn push_outline_color(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::OutlineColor(color), false)
    }

    pub fn push_underline(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::Underline(color), false)
    }

    pub fn push_strikethrough(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::Strikethrough(color), false)
    }

    /// A paragraph; it starts a new one unless the current one is still empty.
    pub fn push_paragraph(&mut self, p: ParagraphItem) -> bool {
        self.push(ItemKind::Paragraph(p), true)
    }

    /// Indents by `level` tab sizes; false for a negative level.
    pub fn push_indent(&mut self, level: i32) -> bool {
        level >= 0 && self.push(ItemKind::Indent(level), true)
    }

    /// A list: each paragraph in it is a row with a prefix; false for a negative level.
    pub fn push_list(
        &mut self,
        level: i32,
        list_type: ListType,
        capitalize: bool,
        bullet: &str,
    ) -> bool {
        let l = ListItem {
            level,
            list_type,
            capitalize,
            bullet: bullet.into(),
        };
        level >= 0 && self.push(ItemKind::List(l), true)
    }

    pub fn push_meta(&mut self, meta: &str, underline: MetaUnderline, tooltip: &str) -> bool {
        let k = ItemKind::Meta {
            meta: meta.into(),
            underline,
            tooltip: tooltip.into(),
        };
        self.push(k, false)
    }

    pub fn push_hint(&mut self, description: &str) -> bool {
        self.push(ItemKind::Hint(description.into()), false)
    }

    pub fn push_language(&mut self, language: &str) -> bool {
        self.push(ItemKind::Language(language.into()), false)
    }

    /// A table of `columns` columns (at least 1); only cells go into it.
    pub fn push_table(&mut self, columns: i32, inline_align: u8, align_to_row: i32) -> bool {
        self.push_named_table(columns, inline_align, align_to_row, "")
    }

    pub fn push_named_table(
        &mut self,
        columns: i32,
        inline_align: u8,
        align_to_row: i32,
        name: &str,
    ) -> bool {
        if columns < 1 {
            return false;
        }
        let col = Column {
            expand: false,
            shrink: true,
            ratio: 1,
            name: String::new(),
        };
        let t = TableItem {
            columns: vec![col; columns as usize],
            inline_align,
            align_to_row,
            name: name.into(),
        };
        self.push(ItemKind::Table(Box::new(t)), false)
    }

    fn table_mut(&mut self) -> Option<&mut TableItem> {
        match &mut self.items[self.current as usize].kind {
            ItemKind::Table(t) => Some(t),
            _ => None,
        }
    }

    /// Lets `column` of the current table take spare width by `ratio`; false outside a table
    /// or for a column it lacks.
    pub fn set_table_column_expand(
        &mut self,
        column: i32,
        expand: bool,
        ratio: i32,
        shrink: bool,
    ) -> bool {
        let Some(c) = (self.table_mut()).and_then(|t| {
            usize::try_from(column)
                .ok()
                .and_then(|i| t.columns.get_mut(i))
        }) else {
            return false;
        };
        (c.expand, c.ratio, c.shrink) = (expand, ratio, shrink);
        true
    }

    pub fn set_table_column_name(&mut self, column: i32, name: &str) -> bool {
        let Some(c) = (self.table_mut()).and_then(|t| {
            usize::try_from(column)
                .ok()
                .and_then(|i| t.columns.get_mut(i))
        }) else {
            return false;
        };
        c.name = name.into();
        true
    }

    /// The column the next cell of the current table goes to; -1 outside a table.
    pub fn current_table_column(&self) -> i32 {
        let ItemKind::Table(t) = &self.items[self.current as usize].kind else {
            return -1;
        };
        let cur = self.current;
        let end = self.items[cur as usize].end;
        let cells = (cur + 1..end)
            .filter(|&i| self.items[i as usize].parent == Some(cur))
            .count();
        (cells % t.columns.len()) as i32
    }

    /// A cell of the current table; its paragraphs are its own. False outside a table.
    pub fn push_cell(&mut self) -> bool {
        if !self.in_table() {
            return false;
        }
        let idx = self.add_item(ItemKind::Frame(Box::new(FrameItem::new(true))), false);
        self.current_frame = idx;
        true
    }

    fn cell_mut(&mut self) -> Option<&mut FrameItem> {
        match &mut self.items[self.current as usize].kind {
            ItemKind::Frame(f) if f.cell => Some(f),
            _ => None,
        }
    }

    pub fn set_cell_row_background_color(&mut self, odd: Rgba, even: Rgba) -> bool {
        self.cell_mut()
            .map(|c| (c.odd_row_bg, c.even_row_bg) = (odd, even))
            .is_some()
    }

    pub fn set_cell_border_color(&mut self, color: Rgba) -> bool {
        self.cell_mut().map(|c| c.border = color).is_some()
    }

    pub fn set_cell_size_override(&mut self, min: [f32; 2], max: [f32; 2]) -> bool {
        self.cell_mut()
            .map(|c| (c.min_size, c.max_size) = (min, max))
            .is_some()
    }

    /// Left, top, right, bottom.
    pub fn set_cell_padding(&mut self, padding: [f32; 4]) -> bool {
        self.cell_mut().map(|c| c.padding = padding).is_some()
    }

    /// A drop cap for the paragraph; no `pop` closes it. False inside a table, for an empty
    /// text or a size of 0 or less.
    pub fn push_dropcap(&mut self, dc: DropcapItem) -> bool {
        if dc.text.is_empty() || dc.size <= 0 {
            return false;
        }
        let dc = DropcapItem {
            text: dc.text.replace("\r\n", "\n"),
            ..dc
        };
        self.push(ItemKind::Dropcap(Box::new(dc)), false)
    }

    pub fn push_fade(&mut self, start: i32, length: i32) -> bool {
        self.push(ItemKind::Fade { start, length }, false)
    }

    pub fn push_shake(&mut self, strength: i32, rate: f32, connected: bool) -> bool {
        let k = ItemKind::Shake {
            strength,
            rate,
            connected,
        };
        self.push(k, false)
    }

    pub fn push_wave(&mut self, frequency: f32, amplitude: f32, connected: bool) -> bool {
        let k = ItemKind::Wave {
            frequency,
            amplitude,
            connected,
        };
        self.push(k, false)
    }

    pub fn push_tornado(&mut self, frequency: f32, radius: f32, connected: bool) -> bool {
        let k = ItemKind::Tornado {
            radius,
            frequency,
            connected,
        };
        self.push(k, false)
    }

    pub fn push_rainbow(
        &mut self,
        saturation: f32,
        value: f32,
        frequency: f32,
        speed: f32,
    ) -> bool {
        let k = ItemKind::Rainbow {
            saturation,
            value,
            frequency,
            speed,
        };
        self.push(k, false)
    }

    /// Unlike the other effects, also allowed in a table (as Godot's).
    pub fn push_pulse(&mut self, color: Rgba, frequency: f32, ease: f32) -> bool {
        let k = ItemKind::Pulse {
            color,
            frequency,
            ease,
        };
        self.add_item(k, false);
        true
    }

    pub fn push_bgcolor(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::BgColor(color), false)
    }

    pub fn push_fgcolor(&mut self, color: Rgba) -> bool {
        self.push(ItemKind::FgColor(color), false)
    }

    pub fn push_customfx(&mut self, name: &str, env: Vec<(String, String)>) -> bool {
        let k = ItemKind::CustomFx {
            name: name.into(),
            env,
        };
        self.push(k, false)
    }

    /// A mark [`Self::pop_context`] closes everything up to.
    pub fn push_context(&mut self) -> bool {
        self.push(ItemKind::Context, false)
    }

    fn close_current(&mut self) {
        let it = &self.items[self.current as usize];
        if matches!(it.kind, ItemKind::Frame(_)) {
            self.current_frame = it.frame;
        }
        self.current = it.parent.unwrap_or(0);
        if !self.parsing {
            self.tag_stack.pop();
        }
    }

    /// Closes the current item; false at the root.
    pub fn pop(&mut self) -> bool {
        if self.items[self.current as usize].parent.is_none() {
            return false;
        }
        self.close_current();
        true
    }

    /// Closes items up to and including the innermost context mark (all of them without one).
    pub fn pop_context(&mut self) -> bool {
        if self.items[self.current as usize].parent.is_none() {
            return false;
        }
        while self.current != 0 {
            let context = self.is(self.current, |k| matches!(k, ItemKind::Context));
            self.close_current();
            if context {
                break;
            }
        }
        true
    }

    /// Closes every item; open BBCode tags stay open.
    pub fn pop_all(&mut self) {
        self.current = 0;
        self.current_frame = 0;
    }

    /// Godot's `remove_paragraph`: removes root paragraph `paragraph` and its items; items
    /// after it whose tag was removed move to the nearest tag left. Paragraphs from it on are
    /// shaped again. False when there is no such paragraph.
    pub fn remove_paragraph(&mut self, paragraph: usize) -> bool {
        let n = self.paragraph_count();
        if paragraph >= n {
            return false;
        }
        self.modified = true;
        if n == 1 {
            let modified = self.modified;
            self.clear();
            self.modified = modified;
            return true;
        }
        let lines = self.lines().to_vec();
        let Some(from) = lines[paragraph] else {
            // The last paragraph, empty: only its line goes.
            self.frame_mut(0).lines.pop();
            self.first_invalid_line = self.first_invalid_line.min(paragraph as u32);
            return true;
        };
        let to = (lines[paragraph + 1..].iter().flatten().next().copied())
            .unwrap_or(self.items.len() as u32);
        let removed = to - from;
        let chars: u32 = (from..to)
            .map(|i| self.items[i as usize].kind.chars())
            .sum();
        let gone = |i: u32| (from..to).contains(&i);
        let remap = |i: u32| if i >= to { i - removed } else { i };
        let mut kept = Vec::with_capacity(self.items.len() - removed as usize);
        for (i, it) in self.items.iter().enumerate() {
            let i = i as u32;
            if gone(i) {
                continue;
            }
            let mut it = it.clone();
            let mut p = it.parent;
            while let Some(q) = p.filter(|&q| gone(q)) {
                p = self.items[q as usize].parent;
            }
            it.parent = p.map(remap);
            it.frame = remap(it.frame);
            if i >= to {
                it.char_ofs -= chars;
                if it.frame == 0 {
                    it.line -= 1;
                }
            }
            kept.push(it);
        }
        self.items = kept;
        let mut lines = lines;
        lines.remove(paragraph);
        let lines = lines.into_iter().map(|l| l.map(remap)).collect();
        self.frame_mut(0).lines = lines;
        for f in 0..self.items.len() {
            if let ItemKind::Frame(fr) = &mut self.items[f].kind
                && f != 0
            {
                for l in fr.lines.iter_mut().flatten() {
                    *l = remap(*l);
                }
            }
        }
        self.recompute_ends();
        for c in [&mut self.current, &mut self.current_frame] {
            *c = if gone(*c) { 0 } else { remap(*c) };
        }
        self.char_ofs -= chars;
        self.first_invalid_line = self.first_invalid_line.min(paragraph as u32);
        true
    }

    fn recompute_ends(&mut self) {
        for i in 0..self.items.len() {
            self.items[i].end = i as u32 + 1;
        }
        for i in (0..self.items.len()).rev() {
            let end = self.items[i].end;
            if let Some(p) = self.items[i].parent {
                let p = &mut self.items[p as usize];
                p.end = p.end.max(end);
            }
        }
    }

    /// The items of root paragraph `p` in order, without the insides of tables.
    pub fn paragraph_items(&self, p: usize) -> Vec<u32> {
        self.frame_paragraph_items(0, p)
    }

    /// The first item of each paragraph of frame `f` (the root frame or a table cell).
    pub fn frame_lines(&self, f: u32) -> &[Option<u32>] {
        &self.frame(f).lines
    }

    /// The items of paragraph `p` of frame `f` in order, without the insides of tables.
    pub fn frame_paragraph_items(&self, f: u32, p: usize) -> Vec<u32> {
        let lines = self.frame_lines(f);
        let Some(Some(from)) = lines.get(p).copied() else {
            return vec![];
        };
        let to =
            (lines[p + 1..].iter().flatten().next().copied()).unwrap_or(self.items[f as usize].end);
        let mut out = vec![];
        let mut i = from;
        while i < to {
            out.push(i);
            i = match self.items[i as usize].kind {
                ItemKind::Table(_) => self.items[i as usize].end,
                _ => i + 1,
            };
        }
        out
    }

    /// Characters of every item under `i` (a table's cells).
    pub fn subtree_chars(&self, i: u32) -> u32 {
        let end = self.items[i as usize].end;
        (i + 1..end)
            .map(|j| self.items[j as usize].kind.chars())
            .sum()
    }

    /// The document character root paragraph `p` starts at.
    pub fn paragraph_char_offset(&self, p: usize) -> Option<u32> {
        let lines = self.lines();
        match lines.get(p)? {
            Some(from) => Some(self.items[*from as usize].char_ofs),
            None => Some(self.char_ofs),
        }
    }

    /// Text, image and newline characters of the whole document.
    pub fn total_character_count(&self) -> u32 {
        self.char_ofs
    }

    /// The document's text without tags (Godot's `get_parsed_text`): a space per image, a tab
    /// per indent or list, drop caps' text.
    pub fn parsed_text(&self) -> String {
        let mut s = String::new();
        for it in &self.items {
            match &it.kind {
                ItemKind::Dropcap(d) => s.push_str(&d.text),
                ItemKind::Text(t) => s.push_str(t),
                ItemKind::Newline => s.push('\n'),
                ItemKind::Image(_) => s.push(' '),
                ItemKind::Indent(_) | ItemKind::List(_) => s.push('\t'),
                _ => {}
            }
        }
        s
    }

    /// The nearest enclosing colour of `i`, else `base`.
    pub fn find_color(&self, i: u32, base: Rgba) -> Rgba {
        self.find(i, |k| match k {
            ItemKind::Color(c) => Some(*c),
            _ => None,
        })
        .unwrap_or(base)
    }

    /// The nearest enclosing item for which `f` holds, `i` itself included.
    pub fn find_item(&self, i: u32, f: impl Fn(&ItemKind) -> bool) -> Option<u32> {
        self.chain(i).find(|&c| f(&self.items[c as usize].kind))
    }

    /// The cells of table `t` in order (row by row).
    pub fn table_cells(&self, t: u32) -> Vec<u32> {
        let end = self.items[t as usize].end;
        (t + 1..end)
            .filter(|&i| self.items[i as usize].parent == Some(t))
            .collect()
    }

    /// The text of document characters `from..to` (Godot's selected text): text, a newline per
    /// paragraph end, a space per image, and drop caps whose paragraph starts in the range.
    pub fn text_range(&self, from: u32, to: u32) -> String {
        let mut s = String::new();
        for it in &self.items {
            let at = it.char_ofs;
            match &it.kind {
                ItemKind::Text(t) => {
                    let n = t.chars().count() as u32;
                    let (a, b) = (from.max(at), to.min(at + n));
                    if a < b {
                        s.extend(t.chars().skip((a - at) as usize).take((b - a) as usize));
                    }
                }
                ItemKind::Newline if from <= at && at < to => s.push('\n'),
                ItemKind::Image(_) if from <= at && at < to => s.push(' '),
                ItemKind::Dropcap(d) if from <= at && at < to => s.push_str(&d.text),
                _ => {}
            }
        }
        s
    }

    /// The nearest enclosing item `f` picks, `i` itself included.
    pub fn find<'a, T>(&'a self, i: u32, f: impl Fn(&'a ItemKind) -> Option<T>) -> Option<T> {
        self.chain(i).find_map(|c| f(&self.items[c as usize].kind))
    }

    /// The paragraph item that sets root paragraph `p`'s properties: the nearest one enclosing
    /// its first item.
    pub fn paragraph_of(&self, p: usize) -> Option<&ParagraphItem> {
        self.frame_paragraph_of(0, p)
    }

    /// [`Self::paragraph_of`] for paragraph `p` of frame `f`.
    pub fn frame_paragraph_of(&self, f: u32, p: usize) -> Option<&ParagraphItem> {
        let from = (*self.frame_lines(f).get(p)?)?;
        self.find(from, |k| match k {
            ItemKind::Paragraph(p) => Some(p),
            _ => None,
        })
    }

    /// The innermost list of root paragraph `p`.
    pub fn list_of(&self, p: usize) -> Option<u32> {
        self.frame_list_of(0, p)
    }

    /// The innermost list of paragraph `p` of frame `f`.
    pub fn frame_list_of(&self, f: u32, p: usize) -> Option<u32> {
        let from = (*self.frame_lines(f).get(p)?)?;
        self.list_item(from)
    }

    fn list_item(&self, i: u32) -> Option<u32> {
        self.chain(i)
            .find(|&c| self.is(c, |k| matches!(k, ItemKind::List(_))))
    }

    /// The row number of root paragraph `p` in each list enclosing it, innermost first
    /// (Godot's `_find_list`).
    pub fn list_indices(&self, p: usize) -> Vec<(u32, usize)> {
        self.frame_list_indices(0, p)
    }

    /// [`Self::list_indices`] for paragraph `p` of frame `f`.
    pub fn frame_list_indices(&self, f: u32, p: usize) -> Vec<(u32, usize)> {
        let lines = self.frame_lines(f);
        let Some(Some(from)) = lines.get(p).copied() else {
            return vec![];
        };
        let mut prev = from;
        let mut out = vec![];
        for c in self.chain(from) {
            if !self.is(c, |k| matches!(k, ItemKind::List(_))) {
                continue;
            }
            let it = &self.items[c as usize];
            let prev_line = self.items[prev as usize].line as usize;
            let start = it.line as usize + 1;
            let index = 1
                + (start..lines.len())
                    .filter(|&i| {
                        i <= prev_line && lines[i].and_then(|l| self.list_item(l)) == Some(c)
                    })
                    .count();
            out.push((c, index));
            prev = c;
        }
        out
    }

    /// Root paragraph `p`'s list prefix (Godot's `_get_prefix`): its bullet, or its row
    /// numbers from the outermost numbered list in, each followed by a dot; none outside lists.
    pub fn list_prefix(&self, p: usize) -> Option<String> {
        self.frame_list_prefix(0, p)
    }

    /// [`Self::list_prefix`] for paragraph `p` of frame `f`.
    pub fn frame_list_prefix(&self, f: u32, p: usize) -> Option<String> {
        let lists = self.frame_list_indices(f, p);
        if lists.is_empty() {
            return None;
        }
        let mut prefix = String::new();
        for (n, &(l, index)) in lists.iter().enumerate() {
            let ItemKind::List(list) = &self.items[l as usize].kind else {
                continue;
            };
            if list.list_type == ListType::Dots {
                if n == 0 {
                    prefix = list.bullet.clone();
                }
                break;
            }
            let segment = match list.list_type {
                ListType::Numbers => index.to_string(),
                ListType::Letters => letters(index as u64, list.capitalize),
                _ => roman(index as u64, list.capitalize),
            };
            prefix = format!("{segment}.{prefix}");
        }
        Some(prefix + " ")
    }
}

/// An image's laid-out size from its texture's, the requested width and height (0 keeps the
/// aspect) and its region (Godot's `_get_image_size`).
pub fn image_size(texture: [f32; 2], width: f32, height: f32, region: [f32; 4]) -> [f32; 2] {
    let area = region[2] > 0.0 && region[3] > 0.0;
    let [bw, bh] = if area {
        [region[2], region[3]]
    } else {
        texture
    };
    match (width > 0.0, height > 0.0) {
        (true, true) => [width, height],
        (true, false) => [width, bh * width / bw],
        (false, true) => [bw * height / bh, height],
        (false, false) => [bw, bh],
    }
}

/// Bijective base 26 (Godot's `_letters`): 1 is `a`, 27 is `aa`.
pub fn letters(n: u64, capitalize: bool) -> String {
    let a = if capitalize { b'A' } else { b'a' };
    let mut n = n;
    let mut out = vec![];
    while n > 0 {
        n -= 1;
        out.push((a + (n % 26) as u8) as char);
        n /= 26;
    }
    out.iter().rev().collect()
}

/// Roman numerals (Godot's `_roman`): `ERR` above 3999.
pub fn roman(n: u64, capitalize: bool) -> String {
    if n > 3999 {
        return "ERR".into();
    }
    const M: [&str; 4] = ["", "M", "MM", "MMM"];
    const C: [&str; 10] = ["", "C", "CC", "CCC", "CD", "D", "DC", "DCC", "DCCC", "CM"];
    const X: [&str; 10] = ["", "X", "XX", "XXX", "XL", "L", "LX", "LXX", "LXXX", "XC"];
    const I: [&str; 10] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];
    let n = n as usize;
    let s = [M[n / 1000], C[n % 1000 / 100], X[n % 100 / 10], I[n % 10]].concat();
    if capitalize { s } else { s.to_lowercase() }
}
