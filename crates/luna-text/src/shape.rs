//! Shaping a paragraph into luna's visual-order glyph model.

use std::cell::RefCell;
use std::ops::{BitOr, BitOrAssign, Range};
use std::sync::{Arc, LazyLock};

use fontique::{Blob, Synthesis};
use parlance::{FontFeature, FontVariation, Language, Tag};
use parley_engine::itemize::{Item, Segment};
use parley_engine::shape::CharCluster;
use parley_engine::{
    Analysis, AnalysisOptions, Analyzer, FontData, FontInstance, FontInstanceRef, FontSelector,
    ShapeOptions, ShapedText as EngineText, Shaper,
};

use crate::fonts::{FontDb, FontId, Source};

thread_local! {
    // ICU data handles and HarfRust plan caches, reused by every paragraph shaped on this thread.
    static CX: RefCell<(Analyzer, Shaper)> = RefCell::new((Analyzer::new(), Shaper::default()));
}

/// An empty face run over clusters luna does not shape with HarfRust (objects, bitmap text).
static PLACEHOLDER: LazyLock<Blob<u8>> =
    LazyLock::new(|| Blob::new(Arc::new(include_bytes!("placeholder.ttf").as_slice())));

/// Glyph flags, as Godot's grapheme flags.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlyphFlags(pub u16);

impl GlyphFlags {
    /// The cluster's glyphs exist in its font (unset: draw a hex box).
    pub const VALID: Self = Self(1 << 0);
    pub const RTL: Self = Self(1 << 1);
    /// Inserted by layout, not from the text (ellipsis, hyphen, tatweel).
    pub const VIRTUAL: Self = Self(1 << 2);
    pub const SPACE: Self = Self(1 << 3);
    pub const BREAK_HARD: Self = Self(1 << 4);
    pub const BREAK_SOFT: Self = Self(1 << 5);
    pub const TAB: Self = Self(1 << 6);
    pub const ELONGATION: Self = Self(1 << 7);
    pub const PUNCTUATION: Self = Self(1 << 8);
    pub const UNDERSCORE: Self = Self(1 << 9);
    /// Breaking before this glyph needs reshaping.
    pub const CONNECTED: Self = Self(1 << 10);
    pub const SAFE_TO_INSERT_TATWEEL: Self = Self(1 << 11);
    pub const EMBEDDED_OBJECT: Self = Self(1 << 12);
    pub const SOFT_HYPHEN: Self = Self(1 << 13);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for GlyphFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for GlyphFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// One positioned glyph. Pixels, y down.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Characters (not bytes) of the cluster this glyph belongs to.
    pub cluster: Range<u32>,
    /// Index of the span the cluster came from.
    pub span: u32,
    /// `None` for embedded objects.
    pub font: Option<FontId>,
    /// Glyph index in `font`; 0 is missing. For bitmap fonts, the character code.
    pub id: u32,
    pub advance: f32,
    pub offset: [f32; 2],
    /// Number of glyphs in the cluster on its first glyph (visual order), 0 on the others.
    pub count: u16,
    pub flags: GlyphFlags,
}

/// A visual run: constant font, script and bidi level.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Range into [`ShapedText::glyphs`].
    pub glyphs: Range<u32>,
    /// Characters covered.
    pub chars: Range<u32>,
    /// Bidi embedding level; odd is right-to-left.
    pub level: u8,
    /// ISO 15924 script tag, e.g. `*b"Latn"`.
    pub script: [u8; 4],
}

/// Glyphs of a shaped paragraph in visual order, on one line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedText {
    pub glyphs: Vec<Glyph>,
    pub runs: Vec<Run>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// Style of a text span.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// The font; its fallbacks are tried for characters it lacks.
    pub font: FontId,
    /// Pixels.
    pub size: f32,
    /// OpenType features after the font's own, e.g. `(*b"liga", 0)`.
    pub features: Vec<([u8; 4], u16)>,
    /// BCP-47 language for shaping, e.g. `"tr"`.
    pub language: Option<String>,
}

impl TextStyle {
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            font,
            size,
            features: Vec::new(),
            language: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SpanKind {
    Text(TextStyle),
    Object { size: [f32; 2] },
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    chars: Range<u32>,
    kind: SpanKind,
}

/// Text and inline objects, shaped on demand and reshaped after any change.
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    text: String,
    chars: u32,
    spans: Vec<Span>,
    shaped: Option<ShapedText>,
    /// Revision of every face in the span stacks when last shaped.
    revisions: Vec<(FontId, u64)>,
}

impl Paragraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn add_text(&mut self, text: &str, style: TextStyle) {
        if text.is_empty() {
            return;
        }
        self.push(text, SpanKind::Text(style));
    }

    /// Adds an inline object of `size` covering `length` placeholder characters (at least one).
    /// Its glyph's `span` is the number of spans added before it.
    pub fn add_object(&mut self, size: [f32; 2], length: u32) {
        let text = "\u{FFFC}".repeat(length.max(1) as usize);
        self.push(&text, SpanKind::Object { size });
    }

    fn push(&mut self, text: &str, kind: SpanKind) {
        let start = self.chars;
        self.chars += text.chars().count() as u32;
        self.text.push_str(text);
        self.spans.push(Span {
            chars: start..self.chars,
            kind,
        });
        self.shaped = None;
    }

    /// The shaped glyphs, reshaping first when the content or a font of its stacks changed.
    pub fn shape(&mut self, db: &FontDb) -> &ShapedText {
        if self.is_stale(db) {
            self.shaped = Some(shape(db, &self.text, &self.spans));
            self.revisions.clear();
            for span in &self.spans {
                if let SpanKind::Text(style) = &span.kind {
                    for f in db.stack(style.font) {
                        if !self.revisions.iter().any(|(id, _)| *id == f) {
                            self.revisions.push((f, db.revision(f)));
                        }
                    }
                }
            }
        }
        self.shaped.as_ref().unwrap()
    }

    /// Whether [`Self::shape`] would reshape.
    pub fn is_stale(&self, db: &FontDb) -> bool {
        self.shaped.is_none() || self.revisions.iter().any(|&(f, r)| db.revision(f) != r)
    }
}

/// How a character is shaped.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Kind {
    Object,
    /// No face of the stack has the grapheme: hex boxes.
    Missing,
    Bitmap(FontId),
    Sfnt(FontId),
}

/// A span and the way its characters are shaped; one per distinct pair in a paragraph.
struct Choice {
    span: u32,
    kind: Kind,
    instance: FontInstance,
    size: f32,
    language: Option<Language>,
    features: Vec<FontFeature>,
    variations: Vec<FontVariation>,
}

struct Selector<'a> {
    choices: &'a [Choice],
    scripts: &'a mut Vec<(Range<usize>, [u8; 4])>,
}

impl FontSelector for Selector<'_> {
    fn begin_segment(&mut self, segment: &Segment, _: &ShapeOptions<'_>) {
        self.scripts
            .push((segment.range.char_range.clone(), segment.script.to_bytes()));
    }

    fn select_font(
        &mut self,
        _: &Segment,
        _: &ShapeOptions<'_>,
        cluster: &mut CharCluster,
    ) -> Option<FontInstanceRef<'_>> {
        let choice = cluster.chars().first()?.style_index;
        Some(self.choices[choice as usize].instance.as_ref())
    }
}

fn instance(blob: Blob<u8>, index: u32) -> FontInstance {
    FontInstance {
        font: FontData { data: blob, index },
        synthesis: Synthesis::default(),
    }
}

fn shape(db: &FontDb, text: &str, spans: &[Span]) -> ShapedText {
    if text.is_empty() {
        return ShapedText::default();
    }
    CX.with_borrow_mut(|(analyzer, shaper)| {
        let mut analysis = Analysis::default();
        analyzer.analyze(text, &AnalysisOptions::default(), &mut analysis);

        let chars: Vec<char> = text.chars().collect();
        let mut choices: Vec<Choice> = Vec::new();
        let mut char_choice: Vec<u16> = Vec::with_capacity(chars.len());
        for (span_index, span) in spans.iter().enumerate() {
            let span_index = span_index as u32;
            let mut choose = |kind: Kind| -> u16 {
                let found = choices
                    .iter()
                    .rposition(|c| c.span == span_index && c.kind == kind);
                found.unwrap_or_else(|| {
                    choices.push(make_choice(db, span, span_index, kind));
                    choices.len() - 1
                }) as u16
            };
            let range = span.chars.start as usize..span.chars.end as usize;
            match &span.kind {
                SpanKind::Object { .. } => {
                    let c = choose(Kind::Object);
                    char_choice.extend(range.map(|_| c));
                }
                SpanKind::Text(style) => {
                    let stack = db.stack(style.font);
                    let mut i = range.start;
                    while i < range.end {
                        let mut end = i + 1;
                        while end < range.end && !analysis.char_info()[end].is_grapheme_start() {
                            end += 1;
                        }
                        let c = choose(select(db, &stack, &chars[i..end]));
                        char_choice.extend((i..end).map(|_| c));
                        i = end;
                    }
                }
            }
        }

        let mut items = Vec::new();
        for (i, c) in char_choice.iter().enumerate() {
            if char_choice.get(i + 1) != Some(c) {
                let choice = &choices[*c as usize];
                items.push(Item {
                    char_end: i as u32 + 1,
                    options: ShapeOptions {
                        font_size: choice.size,
                        language: choice.language,
                        features: &choice.features,
                        variations: &choice.variations,
                    },
                });
            }
        }

        let mut scripts = Vec::new();
        let selector = Selector {
            choices: &choices,
            scripts: &mut scripts,
        };
        let mut engine = EngineText::default();
        shaper.shape_text(text, &analysis, &char_choice, items, selector, &mut engine);
        convert(db, spans, &chars, &choices, &engine, &scripts)
    })
}

fn make_choice(db: &FontDb, span: &Span, span_index: u32, kind: Kind) -> Choice {
    let mut choice = Choice {
        span: span_index,
        kind,
        instance: instance(PLACEHOLDER.clone(), 0),
        size: 16.0,
        language: None,
        features: Vec::new(),
        variations: Vec::new(),
    };
    let SpanKind::Text(style) = &span.kind else {
        return choice;
    };
    choice.size = style.size;
    let Kind::Sfnt(font) = kind else {
        return choice;
    };
    let face = db.face(font);
    if let Source::Sfnt { blob, index } = &face.source {
        choice.instance = instance(blob.clone(), *index);
    }
    choice.language = style.language.as_deref().and_then(|l| l.parse().ok());
    let features = face.settings.features.iter().chain(&style.features);
    choice.features = features
        .map(|(tag, value)| FontFeature {
            tag: Tag::new(tag),
            value: *value,
        })
        .collect();
    choice.variations = (face.settings.variations.iter())
        .map(|(tag, value)| FontVariation {
            tag: Tag::new(tag),
            value: *value,
        })
        .collect();
    choice
}

/// The first face of the stack that has every character of the grapheme.
fn select(db: &FontDb, stack: &[FontId], grapheme: &[char]) -> Kind {
    let needed = || grapheme.iter().copied().filter(|&c| !ignorable(c));
    let font = if needed().next().is_none() {
        Some(stack[0])
    } else {
        (stack.iter().copied()).find(|&f| needed().all(|c| db.glyph_index(f, c) != 0))
    };
    match font {
        None => Kind::Missing,
        Some(f) if db.bitmap(f).is_some() => Kind::Bitmap(f),
        Some(f) => Kind::Sfnt(f),
    }
}

/// Characters a font need not have: controls, joiners and variation selectors.
fn ignorable(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Godot's hex code box size for a missing character at a font size.
fn hex_box_size(size: f32, code: u32) -> [f32; 2] {
    let w = if code <= 0xFF {
        1.0
    } else if code <= 0xFFFF {
        2.0
    } else {
        3.0
    };
    let sz = (size / 15.0).round().max(1.0);
    [(4.0 + 3.0 * w + (w - 1.0) + 1.0) * sz, 15.0 * sz]
}

/// Godot's automatic subpixel positioning: fractional advances up to 20 px, whole pixels above.
const SUBPIXEL_MAX_SIZE: f32 = 20.0;

fn convert(
    db: &FontDb,
    spans: &[Span],
    chars: &[char],
    choices: &[Choice],
    engine: &EngineText,
    scripts: &[(Range<usize>, [u8; 4])],
) -> ShapedText {
    let mut out = ShapedText::default();
    // Runs in logical order, each a list of clusters, each a list of glyphs.
    let mut runs: Vec<(Run, Vec<Vec<Glyph>>)> = Vec::new();
    for (run_index, run) in engine.runs().iter().enumerate() {
        let slice = engine.run_slice(run_index as u32);
        let first_char = run.range.char_range.start;
        let script =
            (scripts.iter().find(|(r, _)| r.contains(&first_char))).map_or(*b"Zyyy", |(_, s)| *s);
        let mut clusters = Vec::new();
        // Rounding remainder carried between glyphs, as Godot keeps it.
        let mut remainder = 0.0;
        for ci in slice.shaped_clusters_range() {
            let cluster = engine.shaped_clusters()[ci as usize];
            let range = cluster.chars_range();
            let choice = &choices[cluster.style_index as usize];
            let span = &spans[choice.span as usize];
            let glyph = |font, id, advance, offset| Glyph {
                cluster: range.clone(),
                span: choice.span,
                font,
                id,
                advance,
                offset,
                count: 0,
                flags: GlyphFlags::default(),
            };
            let mut glyphs = Vec::new();
            match (choice.kind, &span.kind) {
                (Kind::Object, SpanKind::Object { size }) => {
                    // One glyph for the whole object, emitted with its first cluster.
                    if range.start == span.chars.start {
                        glyphs.push(Glyph {
                            cluster: span.chars.clone(),
                            count: 1,
                            flags: GlyphFlags::VALID | GlyphFlags::EMBEDDED_OBJECT,
                            ..glyph(None, 0, size[0], [0.0; 2])
                        });
                    }
                }
                (Kind::Missing, _) => {
                    for &c in &chars[range.start as usize..range.end as usize] {
                        let advance = if ignorable(c) {
                            0.0
                        } else {
                            hex_box_size(choice.size, c as u32)[0]
                        };
                        glyphs.push(glyph(None, c as u32, advance, [0.0; 2]));
                    }
                }
                (Kind::Bitmap(font), _) => {
                    let bitmap = db.bitmap(font).unwrap();
                    let scale = choice.size / bitmap.size as f32;
                    for i in range.start as usize..range.end as usize {
                        let code = chars[i] as u32;
                        let Some(g) = bitmap.glyphs.get(&code) else {
                            glyphs.push(glyph(Some(font), 0, 0.0, [0.0; 2]));
                            continue;
                        };
                        let next = chars.get(i + 1).map(|&c| c as u32);
                        let kern = next.and_then(|n| bitmap.kerning.get(&(code, n))).copied();
                        let advance = (g.advance + kern.unwrap_or(0.0)) * scale;
                        glyphs.push(glyph(Some(font), code, advance, [0.0; 2]));
                    }
                }
                (Kind::Sfnt(font), _) => {
                    for g in slice.shaped_cluster_glyphs(ci) {
                        glyphs.push(glyph(Some(font), g.id, g.advance, [g.x, g.y]));
                    }
                    if glyphs.is_empty() {
                        // The engine drops newline glyphs; keep one so every cluster has a glyph.
                        glyphs.push(glyph(Some(font), 0, 0.0, [0.0; 2]));
                    }
                }
                (Kind::Object, SpanKind::Text(_)) => unreachable!("objects come from object spans"),
            }
            if let Kind::Sfnt(font) | Kind::Bitmap(font) = choice.kind {
                let first = chars[range.start as usize];
                if first == '\t' || first.is_whitespace() {
                    remainder = 0.0;
                }
                apply_font(db, font, choice.size, &mut glyphs, &mut remainder);
            }
            if !glyphs.is_empty() {
                clusters.push(glyphs);
            }
        }
        if clusters.is_empty() {
            continue;
        }
        let run = Run {
            glyphs: 0..0,
            chars: first_char as u32..run.range.char_range.end as u32,
            level: run.bidi_level.to_u8(),
            script,
        };
        runs.push((run, clusters));
    }

    apply_spacing(db, chars, &mut runs);

    // Line extents from every face used (with its top / bottom spacing) and every hex box.
    let mut seen: Vec<(FontId, u32)> = Vec::new();
    for g in runs.iter().flat_map(|(_, cl)| cl.iter().flatten()) {
        let SpanKind::Text(style) = &spans[g.span as usize].kind else {
            continue;
        };
        let (ascent, descent) = match g.font {
            Some(f) if seen.contains(&(f, g.span)) => continue,
            Some(f) => {
                seen.push((f, g.span));
                let m = db.face_metrics(f, style.size);
                let spacing = db.settings(f).spacing;
                (m.ascent + spacing.top, m.descent + spacing.bottom)
            }
            None => {
                let h = hex_box_size(style.size, g.id)[1];
                (h * 0.85, h * 0.15)
            }
        };
        out.ascent = out.ascent.max(ascent);
        out.descent = out.descent.max(descent);
    }

    let levels: Vec<u8> = runs.iter().map(|(r, _)| r.level).collect();
    let mut runs: Vec<_> = runs.into_iter().map(Some).collect();
    for index in visual_order(&levels) {
        let (mut run, mut clusters) = runs[index].take().unwrap();
        let rtl = run.level % 2 == 1;
        if rtl {
            clusters.reverse();
        }
        let start = out.glyphs.len() as u32;
        for mut cluster in clusters {
            if rtl {
                cluster.reverse();
            }
            if !cluster[0].flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
                cluster[0].count = cluster.len() as u16;
                if rtl {
                    cluster[0].flags |= GlyphFlags::RTL;
                }
                let text =
                    &chars[cluster[0].cluster.start as usize..cluster[0].cluster.end as usize];
                let blank = text.iter().all(|&c| ignorable(c) || c.is_whitespace());
                if cluster[0].font.is_some() && (blank || cluster.iter().all(|g| g.id != 0)) {
                    cluster[0].flags |= GlyphFlags::VALID;
                }
            }
            out.width += cluster.iter().map(|g| g.advance).sum::<f32>();
            out.glyphs.extend(cluster);
        }
        run.glyphs = start..out.glyphs.len() as u32;
        out.runs.push(run);
    }
    out
}

/// Embolden, whole-pixel rounding above the subpixel size and baseline offset, as Godot.
fn apply_font(db: &FontDb, font: FontId, size: f32, glyphs: &mut [Glyph], remainder: &mut f32) {
    let settings = db.settings(font);
    let extra = settings.embolden * size / 64.0;
    let subpixel =
        size <= SUBPIXEL_MAX_SIZE || db.bitmap(font).is_some_and(|b| b.size as f32 != size);
    let baseline = if settings.baseline_offset != 0.0 {
        let m = db.face_metrics(font, size);
        settings.baseline_offset * (m.ascent + m.descent)
    } else {
        0.0
    };
    for g in glyphs.iter_mut().filter(|g| g.id != 0) {
        if subpixel {
            g.advance += extra;
        } else {
            g.offset[0] = (*remainder + g.offset[0]).round();
            let full = *remainder + g.advance + extra;
            g.advance = full.round();
            *remainder = full - g.advance;
        }
        g.offset[1] = g.offset[1].round() + baseline;
    }
}

/// Extra glyph and space spacing on every glyph but the paragraph's last with an advance.
fn apply_spacing(db: &FontDb, chars: &[char], runs: &mut [(Run, Vec<Vec<Glyph>>)]) {
    let mut glyphs: Vec<&mut Glyph> = runs
        .iter_mut()
        .flat_map(|(_, c)| c.iter_mut().flatten())
        .collect();
    if let Some(last) = glyphs.iter().rposition(|g| g.advance != 0.0) {
        glyphs.truncate(last);
    }
    for g in glyphs {
        let Some(font) = g.font else { continue };
        if g.advance == 0.0 || g.flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
            continue;
        }
        let spacing = db.settings(font).spacing;
        if spacing.space != 0.0 && chars[g.cluster.start as usize].is_whitespace() {
            g.advance += spacing.space;
        } else {
            g.advance += spacing.glyph;
        }
    }
}

/// Visual order of runs from their bidi levels (UAX #9 rule L2).
fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let (Some(&max), Some(&min)) = (levels.iter().max(), levels.iter().min()) else {
        return order;
    };
    let lowest_odd = min | 1;
    for level in (lowest_odd..=max).rev() {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
    }
    order
}
