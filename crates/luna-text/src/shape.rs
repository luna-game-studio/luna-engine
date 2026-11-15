//! Shaping a paragraph into luna's visual-order glyph model.

use std::cell::RefCell;
use std::ops::{BitOr, BitOrAssign, Range};
use std::sync::{Arc, LazyLock};

use fontique::{Blob, Synthesis};
use icu_properties::props::{BidiClass, Script, VerticalOrientation};
use icu_properties::{CodePointMapData, PropertyNamesShort};
use parlance::{BaseDirection, FontFeature, FontVariation, Language, Tag};
use parley_engine::itemize::{Item, Segment};
use parley_engine::shape::CharCluster;
use parley_engine::{
    Analysis, AnalysisOptions, Analyzer, FontData, FontInstance, FontInstanceRef, FontSelector,
    LineBreakConfig, ShapeOptions, ShapedText as EngineText, Shaper,
};

use crate::fonts::{FontDb, FontId, Source};
use crate::hyphenation::Hyphenator;
use crate::unicode::{
    character_breaks, is_linebreak, is_punct, is_whitespace, kashida_position, word_boundaries,
};

thread_local! {
    // ICU data handles and HarfRust plan caches, reused by every paragraph shaped on this thread.
    static CX: RefCell<(Analyzer, Shaper)> = RefCell::new((Analyzer::new(), Shaper::default()));
}

/// An empty face run over clusters luna does not shape with HarfRust (objects, bitmap text).
static PLACEHOLDER: LazyLock<Blob<u8>> =
    LazyLock::new(|| Blob::new(Arc::new(include_bytes!("placeholder.ttf").as_slice())));

const OBJECT: char = '\u{fffc}';
const SOFT_HYPHEN: char = '\u{ad}';
const TATWEEL: char = '\u{640}';

/// Glyph flags, as Godot's grapheme flags.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlyphFlags(pub u16);

impl GlyphFlags {
    /// The cluster's glyphs exist in its font (unset: draw a hex box).
    pub const VALID: Self = Self(1 << 0);
    pub const RTL: Self = Self(1 << 1);
    /// Inserted by layout, not from the text (ellipsis, break points, tatweel).
    pub const VIRTUAL: Self = Self(1 << 2);
    pub const SPACE: Self = Self(1 << 3);
    pub const BREAK_HARD: Self = Self(1 << 4);
    pub const BREAK_SOFT: Self = Self(1 << 5);
    pub const TAB: Self = Self(1 << 6);
    /// Can repeat to stretch the line (tatweel).
    pub const ELONGATION: Self = Self(1 << 7);
    pub const PUNCTUATION: Self = Self(1 << 8);
    pub const UNDERSCORE: Self = Self(1 << 9);
    /// Breaking before this glyph needs reshaping.
    pub const CONNECTED: Self = Self(1 << 10);
    pub const SAFE_TO_INSERT_TATWEEL: Self = Self(1 << 11);
    pub const EMBEDDED_OBJECT: Self = Self(1 << 12);
    pub const SOFT_HYPHEN: Self = Self(1 << 13);
    /// In vertical text: drawn turned 90 degrees clockwise (rasterize with
    /// [`crate::GlyphKey::sideways`]).
    pub const SIDEWAYS: Self = Self(1 << 14);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) fn any(self, other: Self) -> bool {
        self.0 & other.0 != 0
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
    /// `None` for embedded objects and hex boxes.
    pub font: Option<FontId>,
    /// Glyph index in `font`; 0 is missing. For bitmap fonts and hex boxes, the character code.
    pub id: u32,
    /// Font size in pixels (0 for objects).
    pub size: f32,
    pub advance: f32,
    /// For objects, `offset[1]` is the object's top relative to the baseline.
    pub offset: [f32; 2],
    /// Number of glyphs in the cluster on its first glyph (visual order), 0 on the others.
    pub count: u16,
    /// Times the glyph is drawn, each `advance` further: 0 for an unused kashida point, more
    /// for a stretched one or the three dots of an ellipsis.
    pub repeat: u8,
    pub flags: GlyphFlags,
}

impl Glyph {
    /// Space the glyph takes on the line.
    pub fn width(&self) -> f32 {
        self.advance * self.repeat as f32
    }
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

/// Glyphs of a shaped paragraph, or of one line of it, in visual order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapedText {
    pub glyphs: Vec<Glyph>,
    pub runs: Vec<Run>,
    /// Sum of the glyph widths.
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    /// Characters of the paragraph covered.
    pub chars: Range<u32>,
    /// The paragraph's base direction is right-to-left.
    pub rtl: bool,
    /// Glyphs of the ellipsis added by [`ShapedText::overrun_trim`]; empty when none.
    pub ellipsis: Range<u32>,
    /// Vertical lines run down: advances, widths, carets, selection ranges and hit-test
    /// positions are along the line (down), `ascent` and `descent` are the extents left and
    /// right of the line's axis, and glyph offsets are `[across, along]` from the pen on the
    /// axis.
    pub orientation: Orientation,
    pub(crate) data: Arc<TextData>,
}

/// Direction lines run in.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    Horizontal,
    /// Top to bottom. Characters upright in vertical text (UAX #50: CJK, kana, symbols) stand
    /// upright with their vertical metrics and `vert` alternates; the rest (Latin, Arabic, …)
    /// lie sideways, turned clockwise.
    Vertical,
}

/// What lines need from their paragraph after shaping.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct TextData {
    pub(crate) text: Vec<char>,
    pub(crate) spans: Vec<Span>,
    /// Bidi level of every character.
    pub(crate) levels: Vec<u8>,
    pub(crate) rtl: bool,
    /// End of every grapheme cluster.
    pub(crate) graphemes: Vec<u32>,
    /// Ascent and descent of the face (with its top / bottom spacing) or hex box that draws
    /// each character; zero for objects.
    pub(crate) extents: Vec<[f32; 2]>,
    /// ISO 15924 script of every character.
    pub(crate) scripts: Vec<[u8; 4]>,
    /// Level of the override isolates before each character, which split its bidi runs.
    pub(crate) isolates: Vec<Option<u8>>,
    pub(crate) vertical: bool,
}

/// Paragraph or override direction.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// From the first strong character; left-to-right when there is none.
    #[default]
    Auto,
    Ltr,
    Rtl,
    /// The paragraph's direction (for overrides; a paragraph treats it as `Auto`).
    Inherited,
}

/// A point on a line or on an inline object, for vertical alignment.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum VAlign {
    Top,
    #[default]
    Center,
    Baseline,
    Bottom,
}

/// Places an inline object vertically: its `object` point goes on the line's `line` point.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct InlineAlign {
    pub object: VAlign,
    pub line: VAlign,
    /// The object's baseline, down from its top (for `object: Baseline`).
    pub baseline: f32,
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
    /// BCP-47 language for shaping and line breaking, e.g. `"tr"`.
    pub language: Option<String>,
    /// Breaks words at its hyphenation points as well as at soft hyphens.
    pub hyphenation: Option<Arc<Hyphenator>>,
}

impl TextStyle {
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            font,
            size,
            features: Vec::new(),
            language: None,
            hyphenation: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpanKind {
    Text(TextStyle),
    Object { size: [f32; 2], align: InlineAlign },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    pub(crate) chars: Range<u32>,
    pub(crate) kind: SpanKind,
}

/// Text and inline objects, shaped on demand and reshaped after any change.
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    text: String,
    chars: u32,
    spans: Vec<Span>,
    direction: Direction,
    overrides: Vec<(Range<u32>, Direction)>,
    orientation: Orientation,
    shaped: Option<ShapedText>,
    /// Revision of every face in the span stacks when last shaped.
    revisions: Vec<(FontId, u64)>,
    fallback_revision: u64,
    pack_revision: u64,
}

impl Paragraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The language its first text is shaped in.
    pub fn language(&self) -> Option<&str> {
        self.spans.iter().find_map(|s| match &s.kind {
            SpanKind::Text(style) => Some(style.language.as_deref()),
            _ => None,
        })?
    }

    pub fn add_text(&mut self, text: &str, style: TextStyle) {
        if text.is_empty() {
            return;
        }
        self.push(text, SpanKind::Text(style));
    }

    /// Adds an inline object of `size` covering `length` placeholder characters (at least one).
    /// Its glyph's `span` is the number of spans added before it.
    pub fn add_object(&mut self, size: [f32; 2], length: u32, align: InlineAlign) {
        let text = OBJECT.to_string().repeat(length.max(1) as usize);
        self.push(&text, SpanKind::Object { size, align });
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

    pub fn set_direction(&mut self, direction: Direction) {
        self.direction = direction;
        self.shaped = None;
    }

    pub fn set_orientation(&mut self, orientation: Orientation) {
        self.orientation = orientation;
        self.shaped = None;
    }

    /// Lays each range out as a directional isolate of its own direction (structured text:
    /// see [`crate::structured_text`]). Ranges are sorted, disjoint characters.
    pub fn set_bidi_override(&mut self, ranges: Vec<(Range<u32>, Direction)>) {
        self.overrides = ranges;
        self.shaped = None;
    }

    /// The shaped glyphs, reshaping first when the content or a font of its stacks changed.
    pub fn shape(&mut self, db: &FontDb) -> &ShapedText {
        if self.is_stale(db) {
            self.shaped = Some(shape(
                db,
                &self.text,
                &self.spans,
                self.direction,
                &self.overrides,
                self.orientation,
            ));
            self.revisions.clear();
            self.fallback_revision = db.fallback_revision();
            self.pack_revision = crate::dictionary::revision();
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

    /// The glyphs as last shaped, stale or not; none before the first [`Self::shape`].
    pub fn shaped(&self) -> Option<&ShapedText> {
        self.shaped.as_ref()
    }

    /// Whether [`Self::shape`] would reshape.
    pub fn is_stale(&self, db: &FontDb) -> bool {
        self.shaped.is_none()
            || self.fallback_revision != db.fallback_revision()
            || self.pack_revision != crate::dictionary::revision()
            || self.revisions.iter().any(|&(f, r)| db.revision(f) != r)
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
    /// Upright in vertical text.
    upright: bool,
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

/// Whether the first strong character of `text` is right-to-left; `None` without one.
fn first_strong_rtl(text: &[char]) -> Option<bool> {
    let class = CodePointMapData::<BidiClass>::new();
    text.iter().find_map(|&c| match class.get(c) {
        BidiClass::LeftToRight => Some(false),
        BidiClass::RightToLeft | BidiClass::ArabicLetter => Some(true),
        _ => None,
    })
}

/// The paragraph text with an isolate around every override range; `map[i]` is the paragraph
/// character at or after analysis character `i` (one entry past the end).
fn isolate(chars: &[char], rtl: bool, overrides: &[(Range<u32>, Direction)]) -> (String, Vec<u32>) {
    let mut text = String::new();
    let mut map = Vec::with_capacity(chars.len() + 2 * overrides.len() + 1);
    let mut next = 0u32;
    let copy_to = |end: u32, next: &mut u32, text: &mut String, map: &mut Vec<u32>| {
        while *next < end {
            text.push(chars[*next as usize]);
            map.push(*next);
            *next += 1;
        }
    };
    for (range, dir) in overrides {
        let (start, end) = (range.start.max(next), range.end.min(chars.len() as u32));
        if start >= end {
            continue;
        }
        copy_to(start, &mut next, &mut text, &mut map);
        let open = match dir {
            Direction::Ltr => '\u{2066}',
            Direction::Rtl => '\u{2067}',
            Direction::Auto => '\u{2068}',
            Direction::Inherited if rtl => '\u{2067}',
            Direction::Inherited => '\u{2066}',
        };
        text.push(open);
        map.push(next);
        copy_to(end, &mut next, &mut text, &mut map);
        text.push('\u{2069}');
        map.push(next);
    }
    copy_to(chars.len() as u32, &mut next, &mut text, &mut map);
    map.push(next);
    (text, map)
}

fn shape(
    db: &FontDb,
    text: &str,
    spans: &[Span],
    direction: Direction,
    overrides: &[(Range<u32>, Direction)],
    orientation: Orientation,
) -> ShapedText {
    let chars: Vec<char> = text.chars().collect();
    let vertical = orientation == Orientation::Vertical;
    let rtl = match direction {
        Direction::Ltr => false,
        Direction::Rtl => true,
        Direction::Auto | Direction::Inherited => first_strong_rtl(&chars).unwrap_or(false),
    };
    let mut data = TextData {
        graphemes: character_breaks(text),
        text: chars,
        spans: spans.to_vec(),
        rtl,
        vertical,
        ..Default::default()
    };
    if text.is_empty() {
        return ShapedText {
            rtl,
            orientation,
            data: Arc::new(data),
            ..Default::default()
        };
    }
    CX.with_borrow_mut(|(analyzer, shaper)| {
        let (atext, map) = isolate(&data.text, rtl, overrides);
        let achars: Vec<char> = atext.chars().collect();
        let n = achars.len();

        // Line breaking language per span, in analysis text bytes.
        let mut byte_at = Vec::with_capacity(n + 1);
        byte_at.extend(atext.char_indices().map(|(b, _)| b));
        byte_at.push(atext.len());
        let first_at = |c: u32| map.iter().position(|&m| m >= c).unwrap_or(n);
        let mut line_break = Vec::new();
        for span in spans {
            let SpanKind::Text(style) = &span.kind else {
                continue;
            };
            let language = style.language.as_deref().and_then(|l| l.parse().ok());
            if language.is_some() {
                let range = byte_at[first_at(span.chars.start)]..byte_at[first_at(span.chars.end)];
                let config = LineBreakConfig {
                    language,
                    ..Default::default()
                };
                line_break.push((range, config));
            }
        }
        let options = AnalysisOptions {
            base_direction: if rtl {
                BaseDirection::Rtl
            } else {
                BaseDirection::Ltr
            },
            line_break: &line_break,
            ..Default::default()
        };
        let mut analysis = Analysis::default();
        analyzer.analyze(&atext, &options, &mut analysis);

        // Pick the way every analysis character is shaped.
        let mut choices: Vec<Choice> = Vec::new();
        let mut char_choice: Vec<u16> = vec![0; n];
        let mut i = 0;
        while i < n {
            // Isolates take the span of the character after them.
            let c = map[i].min(data.text.len() as u32 - 1);
            let span_index = spans.iter().position(|s| s.chars.contains(&c)).unwrap() as u32;
            let span = &spans[span_index as usize];
            // Graphemes end at span ends, so a mark after an object is shaped as text.
            let mut end = i + 1;
            while end < n
                && !analysis.char_info()[end].is_grapheme_start()
                && map[end] < span.chars.end
            {
                end += 1;
            }
            let kind = match &span.kind {
                SpanKind::Object { .. } => Kind::Object,
                SpanKind::Text(style) => {
                    let script = analysis.char_info()[i].script;
                    let script = (PropertyNamesShort::<Script>::new().get(script))
                        .and_then(|s| s.as_bytes().try_into().ok());
                    select(db, &db.stack(style.font), script, &achars[i..end])
                }
            };
            let upright = vertical && is_upright(achars[i]);
            let found = (choices.iter())
                .rposition(|c| c.span == span_index && c.kind == kind && c.upright == upright);
            let choice = found.unwrap_or_else(|| {
                choices.push(make_choice(db, span, span_index, kind, upright));
                choices.len() - 1
            }) as u16;
            char_choice[i..end].fill(choice);
            i = end;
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
        shaper.shape_text(
            &atext,
            &analysis,
            &char_choice,
            items,
            selector,
            &mut engine,
        );

        let len = data.text.len();
        let para_level = rtl as u8;
        data.levels = vec![para_level; len];
        data.scripts = vec![*b"Zyyy"; len];
        data.isolates = vec![None; len + 1];
        for (i, &c) in map[..n].iter().enumerate() {
            let level = analysis
                .bidi_levels()
                .get(i)
                .map_or(para_level, |l| l.to_u8());
            if map[i + 1] == c {
                let before = &mut data.isolates[c as usize];
                *before = Some(before.map_or(level, |b| b.min(level)));
                continue;
            }
            data.levels[c as usize] = level;
            if let Some((_, s)) = scripts.iter().find(|(r, _)| r.contains(&i)) {
                data.scripts[c as usize] = *s;
            }
        }
        // A break opportunity before each paragraph character (and at the end).
        let mut soft = vec![false; len + 1];
        for (i, info) in analysis.char_info().iter().enumerate() {
            if info.is_soft_wrap_opportunity() {
                soft[map[i] as usize] = true;
            }
        }
        // A dictionary pack adds the breaks inside words of the scripts it has dictionaries for.
        if let Some(breaks) = crate::unicode::pack_line_breaks(&atext) {
            for b in breaks {
                let i = byte_at.partition_point(|&at| at < b);
                soft[map[i] as usize] = true;
            }
        }

        let mut groups = convert(db, spans, &achars, &map, &choices, &engine, &mut data);
        apply_spacing(db, &data.text, &mut groups);
        let mut glyphs = arrange(&data, groups, 0..len as u32);
        mark_breaks(&mut glyphs, &data.text, &soft);
        add_hyphenation_points(&mut glyphs, &data.text, spans);
        add_justification_points(db, &mut glyphs, &data.text);
        finish(glyphs, Arc::new(data), 0..len as u32)
    })
}

fn make_choice(db: &FontDb, span: &Span, span_index: u32, kind: Kind, upright: bool) -> Choice {
    let mut choice = Choice {
        span: span_index,
        kind,
        upright,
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
    // An unloaded face has no data to shape with; the placeholder's glyphs draw nothing.
    if let Source::Sfnt { blob, index } = &face.source
        && !blob.is_empty()
    {
        choice.instance = instance(blob.clone(), *index);
    }
    choice.language = style.language.as_deref().and_then(|l| l.parse().ok());
    // Vertical alternates, as HarfBuzz turns them on for top-to-bottom text.
    let vert = upright.then_some((*b"vert", 1));
    let features = (vert.iter())
        .chain(&face.settings.features)
        .chain(&style.features);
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

/// The first face of the stack, then of the language fallbacks, then of the fallbacks of the
/// grapheme's script, that has every character of the grapheme.
fn select(db: &FontDb, stack: &[FontId], script: Option<[u8; 4]>, grapheme: &[char]) -> Kind {
    let needed = || grapheme.iter().copied().filter(|&c| !ignorable(c));
    let font = if needed().next().is_none() {
        Some(stack[0])
    } else {
        let by_script = script.map_or(&[][..], |s| db.script_fallbacks(s));
        (stack
            .iter()
            .chain(db.language_fallbacks())
            .chain(by_script)
            .copied())
        .find(|&f| needed().all(|c| db.glyph_index(f, c) != 0))
    };
    match font {
        None => Kind::Missing,
        Some(f) if db.bitmap(f).is_some() => Kind::Bitmap(f),
        Some(f) => Kind::Sfnt(f),
    }
}

/// Whether `c` stands upright in vertical text (UAX #50 `U`, `Tu`, `Tr`).
fn is_upright(c: char) -> bool {
    CodePointMapData::<VerticalOrientation>::new().get(c) != VerticalOrientation::Rotated
}

/// Characters a font need not have: controls, joiners, isolates and variation selectors.
pub(crate) fn ignorable(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{2066}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0100}'..='\u{e01ef}')
}

/// Godot's hex code box size for a missing character at a font size.
pub(crate) fn hex_box_size(size: f32, code: u32) -> [f32; 2] {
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

/// The advance of a single glyph shaped on its own, rounded as shaping rounds it.
pub(crate) fn single_advance(db: &FontDb, font: FontId, id: u32, size: f32) -> f32 {
    let advance = db.glyph_advance(font, id, size);
    if db.settings(font).subpixel_positioning.fractional(size) {
        advance
    } else {
        advance.round()
    }
}

/// Advance, offset and orientation flag of glyph `id` that layout inserts for `c` (ellipsis,
/// hyphen, space), placed as shaping places it: upright or sideways in vertical text.
pub(crate) fn place_inserted(
    db: &FontDb,
    font: FontId,
    id: u32,
    c: char,
    size: f32,
    vertical: bool,
) -> (f32, [f32; 2], GlyphFlags) {
    let advance = single_advance(db, font, id, size);
    if !vertical {
        (advance, [0.0; 2], GlyphFlags::default())
    } else if is_upright(c) {
        let (along, origin) = db.vertical_metrics(font, id, size);
        let offset = [(-advance / 2.0).round(), origin.round()];
        (along.round(), offset, GlyphFlags::default())
    } else {
        let m = db.face_metrics(font, size);
        let offset = [(m.descent - m.ascent) / 2.0, 0.0];
        (advance, offset, GlyphFlags::SIDEWAYS)
    }
}

/// Clusters in logical order, each its glyphs in visual order. Fills the per-character extents.
fn convert(
    db: &FontDb,
    spans: &[Span],
    achars: &[char],
    map: &[u32],
    choices: &[Choice],
    engine: &EngineText,
    data: &mut TextData,
) -> Vec<Vec<Glyph>> {
    data.extents = vec![[0.0; 2]; data.text.len()];
    let mut extents_of: Vec<Option<[f32; 2]>> = vec![None; choices.len()];
    let mut groups = Vec::new();
    for (run_index, run) in engine.runs().iter().enumerate() {
        let slice = engine.run_slice(run_index as u32);
        let rtl = run.bidi_level.to_u8() % 2 == 1;
        // Rounding remainder carried between glyphs, as Godot keeps it.
        let mut remainder = 0.0;
        for ci in slice.shaped_clusters_range() {
            let cluster = engine.shaped_clusters()[ci as usize];
            let arange = cluster.chars_range();
            let range = map[arange.start as usize]..map[arange.end as usize];
            if range.is_empty() {
                continue; // only isolates
            }
            let choice = &choices[cluster.style_index as usize];
            let span = &spans[choice.span as usize];
            let glyph = |font, id, advance, offset| Glyph {
                cluster: range.clone(),
                span: choice.span,
                font,
                id,
                size: choice.size,
                advance,
                offset,
                count: 0,
                repeat: 1,
                flags: GlyphFlags::default(),
            };
            let mut glyphs = Vec::new();
            match (choice.kind, &span.kind) {
                (Kind::Object, SpanKind::Object { size, .. }) => {
                    // One glyph for the whole object, emitted with its first cluster.
                    if range.start == span.chars.start {
                        glyphs.push(Glyph {
                            cluster: span.chars.clone(),
                            size: 0.0,
                            flags: GlyphFlags::VALID | GlyphFlags::EMBEDDED_OBJECT,
                            ..glyph(None, 0, size[data.vertical as usize], [0.0; 2])
                        });
                    }
                }
                (Kind::Missing, _) => {
                    for &c in &achars[arange.start as usize..arange.end as usize] {
                        let [w, h] = hex_box_size(choice.size, c as u32);
                        let (along, extents) = match data.vertical {
                            false => (w, [h * 0.85, h * 0.15]),
                            true => (h, [w / 2.0, w / 2.0]),
                        };
                        let advance = if ignorable(c) { 0.0 } else { along };
                        glyphs.push(glyph(None, c as u32, advance, [0.0; 2]));
                        for e in &mut data.extents[range.start as usize..range.end as usize] {
                            *e = [e[0].max(extents[0]), e[1].max(extents[1])];
                        }
                    }
                }
                (Kind::Bitmap(font), _) => {
                    let bitmap = db.bitmap(font).unwrap();
                    let scale = choice.size / bitmap.size as f32;
                    for i in arange.start as usize..arange.end as usize {
                        let code = achars[i] as u32;
                        let Some(g) = bitmap.glyphs.get(&code) else {
                            glyphs.push(glyph(Some(font), 0, 0.0, [0.0; 2]));
                            continue;
                        };
                        let next = achars.get(i + 1).map(|&c| c as u32);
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
                let first = data.text[range.start as usize];
                if first == '\t' || first.is_whitespace() {
                    remainder = 0.0;
                }
                let e = if choice.upright {
                    // Half the horizontal advance either side of the axis, as Godot.
                    let half = glyphs.iter().map(|g| (g.advance / 2.0).round());
                    let half = half.fold(0.0, f32::max);
                    upright(db, font, choice.size, &mut glyphs);
                    [half, half]
                } else {
                    *extents_of[cluster.style_index as usize].get_or_insert_with(|| {
                        let m = db.face_metrics(font, choice.size);
                        let spacing = db.settings(font).spacing;
                        let e = [m.ascent + spacing.top, m.descent + spacing.bottom];
                        let half = (e[0] + e[1]) / 2.0;
                        if data.vertical { [half, half] } else { e }
                    })
                };
                apply_font(db, font, choice, &mut glyphs, &mut remainder);
                if data.vertical && !choice.upright {
                    sideways(db, font, choice.size, &mut glyphs);
                }
                data.extents[range.start as usize..range.end as usize].fill(e);
            }
            if glyphs.is_empty() {
                continue;
            }
            if rtl {
                glyphs.reverse();
            }
            if !glyphs[0].flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
                glyphs[0].count = glyphs.len() as u16;
                if rtl {
                    glyphs[0].flags |= GlyphFlags::RTL;
                }
                let text = &data.text[range.start as usize..range.end as usize];
                let blank = text.iter().all(|&c| ignorable(c) || c.is_whitespace());
                if glyphs[0].font.is_some() && (blank || glyphs.iter().all(|g| g.id != 0)) {
                    glyphs[0].flags |= GlyphFlags::VALID;
                }
            } else {
                glyphs[0].count = 1;
            }
            groups.push(glyphs);
        }
    }
    groups
}

/// Vertical advances and offsets of upright glyphs: the pen is on the line's axis at the top of
/// the glyph's vertical extent, the glyph's own origin half its horizontal advance left and its
/// vertical origin down.
fn upright(db: &FontDb, font: FontId, size: f32, glyphs: &mut [Glyph]) {
    for g in glyphs.iter_mut().filter(|g| g.id != 0) {
        let (advance, origin) = db.vertical_metrics(font, g.id, size);
        g.offset = [g.offset[0] - g.advance / 2.0, g.offset[1] + origin];
        g.advance = advance;
    }
}

/// Sideways glyphs turn clockwise about the pen: the horizontal offset runs down the line, the
/// baseline sits so that the em box is centred on the axis.
fn sideways(db: &FontDb, font: FontId, size: f32, glyphs: &mut [Glyph]) {
    let m = db.face_metrics(font, size);
    let baseline = (m.descent - m.ascent) / 2.0;
    for g in glyphs.iter_mut() {
        g.offset = [baseline - g.offset[1], g.offset[0]];
        g.flags |= GlyphFlags::SIDEWAYS;
    }
}

/// Embolden, whole-pixel rounding above the subpixel size and baseline offset, as Godot.
/// Upright vertical glyphs always round and take no embolden, as Godot's vertical text.
fn apply_font(db: &FontDb, font: FontId, choice: &Choice, glyphs: &mut [Glyph], rem: &mut f32) {
    let size = choice.size;
    let remainder = rem;
    let settings = db.settings(font);
    let extra = settings.embolden * size / 64.0;
    let subpixel = settings.subpixel_positioning.fractional(size)
        || db.bitmap(font).is_some_and(|b| b.size as f32 != size);
    let baseline = if settings.baseline_offset != 0.0 {
        let m = db.face_metrics(font, size);
        settings.baseline_offset * (m.ascent + m.descent)
    } else {
        0.0
    };
    for g in glyphs.iter_mut().filter(|g| g.id != 0) {
        if choice.upright {
            g.offset[1] = (*remainder + g.offset[1]).round();
            g.offset[0] = g.offset[0].round() + baseline;
            let full = *remainder + g.advance;
            g.advance = full.round();
            *remainder = full - g.advance;
            continue;
        }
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
fn apply_spacing(db: &FontDb, chars: &[char], groups: &mut [Vec<Glyph>]) {
    let mut glyphs: Vec<&mut Glyph> = groups.iter_mut().flatten().collect();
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

/// Bidi levels of the line `chars` after rule L1: trailing whitespace and isolates, and
/// whitespace before tabs and paragraph separators, return to the paragraph level.
fn line_levels(data: &TextData, chars: Range<u32>) -> Vec<u8> {
    let class = CodePointMapData::<BidiClass>::new();
    let para = data.rtl as u8;
    let range = chars.start as usize..chars.end as usize;
    let mut levels = data.levels[range.clone()].to_vec();
    let mut trailing = true;
    for i in range.rev() {
        let c = class.get(data.text[i]);
        if matches!(
            c,
            BidiClass::SegmentSeparator | BidiClass::ParagraphSeparator
        ) {
            levels[i - chars.start as usize] = para;
            trailing = true;
        } else if trailing
            && matches!(
                c,
                BidiClass::WhiteSpace
                    | BidiClass::LeftToRightIsolate
                    | BidiClass::RightToLeftIsolate
                    | BidiClass::FirstStrongIsolate
                    | BidiClass::PopDirectionalIsolate
                    | BidiClass::BoundaryNeutral
            )
        {
            levels[i - chars.start as usize] = para;
        } else {
            trailing = false;
        }
    }
    levels
}

/// Clusters of `chars` (logical order, glyphs of each in visual order) laid out in visual order.
pub(crate) fn arrange(data: &TextData, groups: Vec<Vec<Glyph>>, chars: Range<u32>) -> Vec<Glyph> {
    let levels = line_levels(data, chars.clone());
    let level = |g: &[Glyph]| levels[(g[0].cluster.start - chars.start) as usize];
    // Runs of clusters with one level, in logical order.
    let mut runs: Vec<(u8, Vec<Vec<Glyph>>)> = Vec::new();
    for group in groups {
        let start = group[0].cluster.start;
        // An override isolate between clusters stands as an empty run at its own level.
        if start > chars.start
            && let Some(Some(l)) = data.isolates.get(start as usize)
            && runs.last().is_some_and(|(rl, _)| rl != l)
        {
            runs.push((*l, Vec::new()));
        }
        let l = level(&group);
        match runs.last_mut() {
            Some((rl, run)) if *rl == l => run.push(group),
            _ => runs.push((l, vec![group])),
        }
    }
    let run_levels: Vec<u8> = runs.iter().map(|(l, _)| *l).collect();
    let mut runs: Vec<_> = runs.into_iter().map(Some).collect();
    let mut out = Vec::new();
    for index in visual_order(&run_levels) {
        let (level, mut groups) = runs[index].take().unwrap();
        if level % 2 == 1 {
            groups.reverse();
        }
        out.extend(groups.into_iter().flatten());
    }
    out
}

/// Width, extents, object placement and runs of visual-order glyphs covering `chars`.
pub(crate) fn finish(glyphs: Vec<Glyph>, data: Arc<TextData>, chars: Range<u32>) -> ShapedText {
    let mut out = ShapedText {
        width: glyphs.iter().map(Glyph::width).sum(),
        chars: chars.clone(),
        rtl: data.rtl,
        orientation: if data.vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        },
        ..Default::default()
    };
    for e in &data.extents[chars.start as usize..chars.end as usize] {
        out.ascent = out.ascent.max(e[0]);
        out.descent = out.descent.max(e[1]);
    }
    let (ascent, descent) = (out.ascent, out.descent);
    out.glyphs = glyphs;
    for g in &mut out.glyphs {
        if !g.flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
            continue;
        }
        let Some(Span {
            kind: SpanKind::Object { size, align },
            ..
        }) = data.spans.get(g.span as usize)
        else {
            continue;
        };
        let line = match align.line {
            VAlign::Top => -ascent,
            VAlign::Center => (-ascent + descent) / 2.0,
            VAlign::Baseline => 0.0,
            VAlign::Bottom => descent,
        };
        // Vertical lines align the object's width across the line.
        let (across, along) = if data.vertical { (0, 1) } else { (1, 0) };
        let top = line
            - match align.object {
                VAlign::Top => 0.0,
                VAlign::Center => size[across] / 2.0,
                VAlign::Baseline => align.baseline,
                VAlign::Bottom => size[across],
            };
        g.offset[across] = top;
        g.offset[along] = 0.0;
        out.ascent = out.ascent.max(-top);
        out.descent = out.descent.max(top + size[across]);
    }
    // Runs: clusters in visual order with one level, script and font.
    let mut start = 0;
    for i in 1..=out.glyphs.len() {
        let key = |g: &Glyph| {
            let c = g.cluster.start as usize;
            (
                data.levels.get(c).copied(),
                data.scripts.get(c).copied(),
                g.font,
            )
        };
        let split = i == out.glyphs.len()
            || (out.glyphs[i].count > 0 && key(&out.glyphs[i]) != key(&out.glyphs[start]));
        if split {
            let run = &out.glyphs[start..i];
            let first = run.iter().map(|g| g.cluster.start).min().unwrap_or(0);
            let last = run.iter().map(|g| g.cluster.end).max().unwrap_or(0);
            let c = run[0].cluster.start as usize;
            out.runs.push(Run {
                glyphs: start as u32..i as u32,
                chars: first..last,
                level: data.levels.get(c).copied().unwrap_or(0),
                script: data.scripts.get(c).copied().unwrap_or(*b"Zyyy"),
            });
            start = i;
        }
    }
    out.data = data;
    out
}

/// Break and character-class flags, and a zero-width virtual break glyph after every break
/// opportunity that is not a space (Thai and CJK words, after punctuation).
fn mark_breaks(glyphs: &mut Vec<Glyph>, text: &[char], soft: &[bool]) {
    let len = text.len();
    let breaks = |end: usize| -> Option<bool> {
        let before = text[end - 1];
        let hard = is_linebreak(before) && !(before == '\r' && text.get(end) == Some(&'\n'));
        (hard || soft[end] || end == len).then_some(hard)
    };
    let mut out = Vec::with_capacity(glyphs.len());
    let mut i = 0;
    while i < glyphs.len() {
        let count = (glyphs[i].count as usize).max(1);
        let mut group: Vec<Glyph> = glyphs[i..(i + count).min(glyphs.len())].to_vec();
        i += group.len();
        if glyphs[i - group.len()].count == 0 {
            out.extend(group);
            continue;
        }
        let g = &mut group[0];
        let c = text[g.cluster.start as usize];
        if c == OBJECT {
            out.extend(group);
            continue;
        }
        if c == '\t' || c == '\u{b}' {
            g.flags |= GlyphFlags::TAB;
        }
        if c == SOFT_HYPHEN {
            g.flags |= GlyphFlags::SOFT_HYPHEN;
        }
        if is_whitespace(c) {
            g.flags |= GlyphFlags::SPACE;
        }
        let punct = is_punct(c) && c != '_';
        if punct {
            g.flags |= GlyphFlags::PUNCTUATION;
        }
        if c == '_' {
            g.flags |= GlyphFlags::UNDERSCORE;
        }
        let end = g.cluster.end as usize;
        match breaks(end) {
            Some(true) if is_linebreak(c) => g.flags |= GlyphFlags::BREAK_HARD,
            Some(_) if is_whitespace(c) || c == SOFT_HYPHEN => g.flags |= GlyphFlags::BREAK_SOFT,
            Some(_) if end != len => {
                let rtl = g.flags.contains(GlyphFlags::RTL);
                let mut flags = GlyphFlags::BREAK_SOFT | GlyphFlags::VIRTUAL | GlyphFlags::SPACE;
                if punct {
                    // Not stretched by justification.
                    flags |= GlyphFlags::PUNCTUATION;
                }
                if rtl {
                    flags |= GlyphFlags::RTL;
                }
                let virt = virtual_glyph(g, flags);
                if rtl {
                    group.insert(0, virt);
                } else {
                    group.push(virt);
                }
            }
            _ => {}
        }
        out.extend(group);
    }
    *glyphs = out;
}

/// A zero-width virtual soft hyphen after every cluster that ends at a hyphenation point of its
/// span's hyphenator.
fn add_hyphenation_points(glyphs: &mut Vec<Glyph>, text: &[char], spans: &[Span]) {
    let mut points = vec![false; text.len() + 1];
    for span in spans {
        let SpanKind::Text(TextStyle {
            hyphenation: Some(hyphenator),
            ..
        }) = &span.kind
        else {
            continue;
        };
        let chars = &text[span.chars.start as usize..span.chars.end as usize];
        let mut start = 0;
        for (end, word) in word_boundaries(&chars.iter().collect::<String>()) {
            if word {
                let w: String = chars[start as usize..end as usize].iter().collect();
                for p in hyphenator.hyphenate(&w) {
                    points[(span.chars.start + start + p) as usize] = true;
                }
            }
            start = end;
        }
    }
    let mut i = 0;
    while i < glyphs.len() {
        let g = &glyphs[i];
        let count = (g.count as usize).max(1);
        let end = g.cluster.end as usize;
        if g.count > 0 && points[end] {
            points[end] = false;
            let rtl = g.flags.contains(GlyphFlags::RTL);
            let mut flags = GlyphFlags::BREAK_SOFT | GlyphFlags::SOFT_HYPHEN | GlyphFlags::VIRTUAL;
            if rtl {
                flags |= GlyphFlags::RTL;
                glyphs.insert(i, virtual_glyph(g, flags));
            } else {
                let virt = virtual_glyph(g, flags);
                glyphs.insert(i + count, virt);
            }
            i += 1;
        }
        i += count;
    }
}

/// A zero-width glyph of `host`'s cluster.
fn virtual_glyph(host: &Glyph, flags: GlyphFlags) -> Glyph {
    Glyph {
        cluster: host.cluster.clone(),
        span: host.span,
        font: host.font,
        id: 0,
        size: host.size,
        advance: 0.0,
        offset: [0.0; 2],
        count: 1,
        repeat: 1,
        flags,
    }
}

/// Elongation flags on tatweels, an unused tatweel (repeat 0) at the kashida point of every
/// Arabic word and a zero-width space after words that do not end at one, for justification.
fn add_justification_points(db: &FontDb, glyphs: &mut Vec<Glyph>, text: &[char]) {
    let len = text.len();
    // Per position: Some(true) a kashida point, Some(false) a word end.
    let mut stops: Vec<Option<bool>> = vec![None; len + 1];
    let mut limit = 0;
    for (pos, word) in word_boundaries(&text.iter().collect::<String>()) {
        if word {
            stops[pos as usize] = Some(false);
            if let Some(k) = kashida_position(text, limit, pos as usize) {
                stops[k] = Some(true);
            }
            limit = pos as usize;
        }
    }
    let mut i = 0;
    while i < glyphs.len() {
        let g = &glyphs[i];
        if g.count == 0 {
            i += 1;
            continue;
        }
        let start = g.cluster.start as usize;
        let c = text[start];
        if c == TATWEEL && g.cluster.len() == 1 {
            glyphs[i].flags |= GlyphFlags::ELONGATION;
        }
        let g = &glyphs[i];
        let count = g.count as usize;
        match stops[start] {
            _ if c == OBJECT || c == SOFT_HYPHEN => {}
            Some(true) => {
                if let Some(font) = g.font
                    && c != TATWEEL
                    && g.flags.contains(GlyphFlags::VALID)
                {
                    let id = db.glyph_index(font, TATWEEL);
                    if id != 0 {
                        let mut tatweel = virtual_glyph(
                            g,
                            GlyphFlags::RTL
                                | GlyphFlags::VALID
                                | GlyphFlags::ELONGATION
                                | GlyphFlags::VIRTUAL,
                        );
                        tatweel.id = id;
                        tatweel.advance = single_advance(db, font, id, g.size);
                        tatweel.offset[1] = g.offset[1];
                        tatweel.repeat = 0;
                        glyphs.insert(i, tatweel);
                        i += 1;
                    }
                }
            }
            Some(false)
                if !g.flags.any(GlyphFlags::SPACE | GlyphFlags::PUNCTUATION)
                    && g.cluster.end as usize != len =>
            {
                let rtl = g.flags.contains(GlyphFlags::RTL);
                let after_space = |j: usize| {
                    glyphs[j]
                        .flags
                        .contains(GlyphFlags::SPACE | GlyphFlags::BREAK_SOFT)
                };
                let skip = if rtl {
                    i + count < glyphs.len() - 1 && after_space(i + count)
                } else {
                    i > 0 && after_space(i - 1)
                };
                if !skip {
                    let mut flags = GlyphFlags::SPACE | GlyphFlags::VIRTUAL;
                    if rtl {
                        flags |= GlyphFlags::RTL;
                        glyphs.insert(i, virtual_glyph(g, flags));
                    } else {
                        let virt = virtual_glyph(g, flags);
                        glyphs.insert(i + count, virt);
                    }
                    i += count;
                }
            }
            _ => {}
        }
        i += 1;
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
