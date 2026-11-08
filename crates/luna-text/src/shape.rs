//! Shaping a paragraph into luna's visual-order glyph model.

use std::cell::RefCell;
use std::ops::{BitOr, BitOrAssign, Range};
use std::sync::{Arc, LazyLock};

use fontique::{Blob, Synthesis};
use parley_engine::itemize::{Item, Segment};
use parley_engine::shape::CharCluster;
use parley_engine::{
    AnalysisOptions, Analysis, Analyzer, FontData, FontInstance, FontInstanceRef, FontSelector,
    ShapeOptions, ShapedText as EngineText, Shaper,
};
use parlance::{FontFeature, FontVariation, Language, Tag};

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
    key: u64,
    kind: SpanKind,
}

/// Text and inline objects, shaped on demand and reshaped after any change.
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    text: String,
    chars: u32,
    spans: Vec<Span>,
    shaped: Option<ShapedText>,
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
        self.push(text, 0, SpanKind::Text(style));
    }

    /// Adds an inline object of `size` covering `length` placeholder characters (at least one).
    pub fn add_object(&mut self, key: u64, size: [f32; 2], length: u32) {
        let text = "\u{FFFC}".repeat(length.max(1) as usize);
        self.push(&text, key, SpanKind::Object { size });
    }

    fn push(&mut self, text: &str, key: u64, kind: SpanKind) {
        let start = self.chars;
        self.chars += text.chars().count() as u32;
        self.text.push_str(text);
        self.spans.push(Span {
            chars: start..self.chars,
            key,
            kind,
        });
        self.shaped = None;
    }

    /// The shaped glyphs, reshaping first when the content changed.
    pub fn shape(&mut self, db: &FontDb) -> &ShapedText {
        if self.shaped.is_none() {
            self.shaped = Some(shape(db, &self.text, &self.spans));
        }
        self.shaped.as_ref().unwrap()
    }
}

/// What shapes a character: its span and the face chosen from the span's stack.
struct Choice {
    span: u32,
    font: Option<FontId>,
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
        let placeholder = &*PLACEHOLDER;

        let chars: Vec<char> = text.chars().collect();
        let mut choices: Vec<Choice> = Vec::new();
        let mut char_choice: Vec<u16> = Vec::with_capacity(chars.len());
        for (span_index, span) in spans.iter().enumerate() {
            let range = span.chars.start as usize..span.chars.end as usize;
            let choose = |font: Option<FontId>, choices: &mut Vec<Choice>| -> u16 {
                if let Some(i) = choices
                    .iter()
                    .rposition(|c| c.span == span_index as u32 && c.font == font)
                {
                    return i as u16;
                }
                choices.push(make_choice(db, span, span_index as u32, font, placeholder));
                (choices.len() - 1) as u16
            };
            match &span.kind {
                SpanKind::Object { .. } => {
                    let c = choose(None, &mut choices);
                    char_choice.extend(range.map(|_| c));
                }
                SpanKind::Text(style) => {
                    let mut i = range.start;
                    while i < range.end {
                        let mut end = i + 1;
                        while end < range.end && !analysis.char_info()[end].is_grapheme_start() {
                            end += 1;
                        }
                        let font = select(db, style.font, &chars[i..end]);
                        let c = choose(Some(font), &mut choices);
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

fn make_choice(db: &FontDb, span: &Span, span_index: u32, font: Option<FontId>, placeholder: &Blob<u8>) -> Choice {
    let mut choice = Choice {
        span: span_index,
        font,
        instance: instance(placeholder.clone(), 0),
        size: 16.0,
        language: None,
        features: Vec::new(),
        variations: Vec::new(),
    };
    if let (Some(font), SpanKind::Text(style)) = (font, &span.kind) {
        let face = db.face(font);
        if let Source::Sfnt { blob, index } = &face.source {
            choice.instance = instance(blob.clone(), *index);
        }
        choice.size = style.size;
        choice.language = style.language.as_deref().and_then(|l| l.parse().ok());
        choice.features = face
            .settings
            .features
            .iter()
            .chain(&style.features)
            .map(|(tag, value)| FontFeature {
                tag: Tag::new(tag),
                value: *value,
            })
            .collect();
        choice.variations = face
            .settings
            .variations
            .iter()
            .map(|(tag, value)| FontVariation {
                tag: Tag::new(tag),
                value: *value,
            })
            .collect();
    }
    choice
}

/// The first font of the stack that has every character of the grapheme, else the primary.
fn select(db: &FontDb, primary: FontId, grapheme: &[char]) -> FontId {
    let needed = || grapheme.iter().copied().filter(|&c| !ignorable(c));
    if needed().next().is_none() {
        return primary;
    }
    db.stack(primary)
        .into_iter()
        .find(|&f| needed().all(|c| db.glyph_index(f, c) != 0))
        .unwrap_or(primary)
}

/// Characters a font need not have: controls, joiners and variation selectors.
fn ignorable(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

fn convert(
    db: &FontDb,
    spans: &[Span],
    chars: &[char],
    choices: &[Choice],
    engine: &EngineText,
    scripts: &[(Range<usize>, [u8; 4])],
) -> ShapedText {
    let _ = chars;
    let mut out = ShapedText::default();
    // Runs in logical order, each a list of clusters, each a list of glyphs.
    let mut runs: Vec<(Run, Vec<Vec<Glyph>>)> = Vec::new();
    for (run_index, run) in engine.runs().iter().enumerate() {
        let slice = engine.run_slice(run_index as u32);
        let level = run.bidi_level.to_u8();
        let first_char = run.range.char_range.start;
        let script = scripts
            .iter()
            .find(|(r, _)| r.contains(&first_char))
            .map_or(*b"Zyyy", |(_, s)| *s);
        let mut clusters = Vec::new();
        for ci in slice.shaped_clusters_range() {
            let cluster = engine.shaped_clusters()[ci as usize];
            let range = cluster.chars_range();
            let choice = &choices[cluster.style_index as usize];
            let span = &spans[choice.span as usize];
            let mut glyphs = Vec::new();
            match &span.kind {
                SpanKind::Object { size } => {
                    // One glyph for the whole object, emitted with its first cluster.
                    if range.start == span.chars.start {
                        glyphs.push(Glyph {
                            cluster: span.chars.clone(),
                            span: choice.span,
                            font: None,
                            id: 0,
                            advance: size[0],
                            offset: [0.0, 0.0],
                            count: 1,
                            flags: GlyphFlags::VALID | GlyphFlags::EMBEDDED_OBJECT,
                        });
                    }
                }
                SpanKind::Text(_) => {
                    for g in slice.shaped_cluster_glyphs(ci) {
                        glyphs.push(Glyph {
                            cluster: range.clone(),
                            span: choice.span,
                            font: choice.font,
                            id: g.id,
                            advance: g.advance,
                            offset: [g.x, g.y],
                            count: 0,
                            flags: GlyphFlags::default(),
                        });
                    }
                    if glyphs.is_empty() {
                        glyphs.push(Glyph {
                            cluster: range.clone(),
                            span: choice.span,
                            font: choice.font,
                            id: 0,
                            advance: 0.0,
                            offset: [0.0, 0.0],
                            count: 0,
                            flags: GlyphFlags::default(),
                        });
                    }
                }
            }
            if !glyphs.is_empty() {
                clusters.push(glyphs);
            }
        }
        runs.push((
            Run {
                glyphs: 0..0,
                chars: run.range.char_range.start as u32..run.range.char_range.end as u32,
                level,
                script,
            },
            clusters,
        ));
    }
    let _ = db;

    for (mut run, mut clusters) in runs {
        let rtl = run.level % 2 == 1;
        if rtl {
            clusters.reverse();
        }
        let start = out.glyphs.len() as u32;
        for mut cluster in clusters {
            if rtl {
                cluster.reverse();
            }
            let n = cluster.len() as u16;
            if !cluster[0].flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
                cluster[0].count = n;
                if rtl {
                    cluster[0].flags |= GlyphFlags::RTL;
                }
                if cluster.iter().all(|g| g.id != 0) {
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
