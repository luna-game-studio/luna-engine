//! BBCode into a [`RichDoc`] (Godot's `append_text`): its full tag table, value parsing and
//! literal fallbacks, plus the Godot string conversions the tags use.

use super::doc::*;
use super::names::NAMED;

/// An image by path: its texture and size.
pub type ImageResolver<'a> = dyn Fn(&str) -> Option<(u64, [f32; 2])> + 'a;
/// A font by path.
pub type FontResolver<'a> = dyn Fn(&str) -> Option<u64> + 'a;

/// What BBCode reads from its owner: the theme values tags fall back to, the owner's paragraph
/// defaults, and how paths name the owner's images, fonts and custom effects.
#[derive(Clone)]
pub struct BbcodeEnv<'a> {
    /// The theme's `default_color`: bad colours, rules and drop caps.
    pub default_color: Rgba,
    /// The theme's `font_outline_color`: drop cap outlines.
    pub font_outline_color: Rgba,
    /// The theme's `normal_font_size`: drop caps are three times it.
    pub normal_font_size: i32,
    /// The theme's `outline_size`: drop cap outlines.
    pub outline_size: i32,
    /// Direction, language, parser, justification and tab stops of `[center]`, `[fill]`,
    /// `[left]`, `[right]`, and the defaults of `[p …]` (its alignment is unused).
    pub paragraph: ParagraphItem,
    /// The theme's `horizontal_rule` texture and its size.
    pub rule: (u64, [f32; 2]),
    /// An image by path and its size; none skips the image.
    pub image: Option<&'a ImageResolver<'a>>,
    /// A font by path; none keeps the current font.
    pub font: Option<&'a FontResolver<'a>>,
    /// Whether a custom effect answers the tag name.
    pub effect: Option<&'a dyn Fn(&str) -> bool>,
}

impl Default for BbcodeEnv<'_> {
    fn default() -> Self {
        Self {
            default_color: [1.0; 4],
            font_outline_color: [0.0, 0.0, 0.0, 1.0],
            normal_font_size: 16,
            outline_size: 0,
            paragraph: ParagraphItem {
                direction: TextDir::Auto,
                ..ParagraphItem::default()
            },
            rule: (0, [2.0, 2.0]),
            image: None,
            font: None,
            effect: None,
        }
    }
}

/// Godot's `String::to_int`: the digits before the first `.`, concatenated; a `-` before any
/// non-zero digit flips the sign.
pub fn godot_to_int(s: &str) -> i64 {
    let s = s.split('.').next().unwrap_or("");
    let (mut n, mut positive) = (0i64, true);
    for c in s.chars() {
        if let Some(d) = c.to_digit(10) {
            n = n.saturating_mul(10).saturating_add(d as i64);
        } else if n == 0 && c == '-' {
            positive = !positive;
        }
    }
    if positive { n } else { -n }
}

fn int(s: &str) -> i32 {
    godot_to_int(s).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Godot's `String::to_float`: the longest leading decimal number, else 0.
pub fn godot_to_float(s: &str) -> f64 {
    let s = s.trim_start();
    let b = s.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let at = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > at
    };
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut any = digits(&mut i);
    if i < b.len() && b[i] == b'.' {
        i += 1;
        any |= digits(&mut i);
    }
    if !any {
        return 0.0;
    }
    let mantissa = i;
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        i = if digits(&mut j) { j } else { mantissa };
    }
    s[..i].parse().unwrap_or(0.0)
}

fn float(s: &str) -> f32 {
    godot_to_float(s) as f32
}

/// Godot's `String::hex_to_int`: an optional sign and `0x`, then hex digits; 0 on any other
/// character.
fn hex_to_int(s: &str) -> i64 {
    let (sign, s) = match s.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, s),
    };
    let s = match s.len() > 2 && (s.starts_with("0x") || s.starts_with("0X")) {
        true => &s[2..],
        false => s,
    };
    let mut n = 0i64;
    for c in s.chars() {
        match c.to_digit(16) {
            Some(d) => n = n.saturating_mul(16).saturating_add(d as i64),
            None => return 0,
        }
    }
    sign * n
}

/// Without enclosing quotes (Godot's `unquote`).
fn unquote(s: &str) -> &str {
    let quoted = s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')));
    if quoted { &s[1..s.len() - 1] } else { s }
}

/// The first `c` at or after `from` outside single and double quotes.
fn find_unquoted(s: &str, c: u8, from: usize) -> Option<usize> {
    let (mut single, mut double) = (false, false);
    for (i, &b) in s.as_bytes().iter().enumerate().skip(from) {
        if double {
            double = b != b'"';
        } else if single {
            single = b != b'\'';
        } else if b == b'"' {
            double = true;
        } else if b == b'\'' {
            single = true;
        } else if b == c {
            return Some(i);
        }
    }
    None
}

/// The non-empty pieces between unquoted `sep`s.
fn split_unquoted(s: &str, sep: u8) -> Vec<&str> {
    let mut out = vec![];
    let mut from = 0;
    while from <= s.len() {
        let end = find_unquoted(s, sep, from).unwrap_or(s.len());
        if end > from {
            out.push(&s[from..end]);
        }
        from = end + 1;
    }
    out
}

fn unquoted_list(s: &str) -> Vec<&str> {
    split_unquoted(s, b',').into_iter().map(unquote).collect()
}

/// The text after the first `=` of a whole tag (Godot's `_get_tag_value`).
fn tag_value(tag: &str) -> &str {
    tag.find('=').map_or(tag, |i| &tag[i + 1..])
}

fn hex_color(s: &str) -> Option<Rgba> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if !matches!(h.len(), 3 | 4 | 6 | 8) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize, n: usize| u32::from_str_radix(&h[i..i + n], 16).unwrap() as f32;
    Some(match h.len() {
        3 | 4 => {
            let a = if h.len() == 4 {
                digit(3, 1) / 15.0
            } else {
                1.0
            };
            [
                digit(0, 1) / 15.0,
                digit(1, 1) / 15.0,
                digit(2, 1) / 15.0,
                a,
            ]
        }
        _ => {
            let a = if h.len() == 8 {
                digit(6, 2) / 255.0
            } else {
                1.0
            };
            [
                digit(0, 2) / 255.0,
                digit(2, 2) / 255.0,
                digit(4, 2) / 255.0,
                a,
            ]
        }
    })
}

/// Godot's `Color::from_string`: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (`#` optional) or a
/// colour name (case, spaces, `-`, `_`, `'` and `.` ignored), else `fallback`.
pub fn color_from_string(s: &str, fallback: Rgba) -> Rgba {
    if let Some(c) = hex_color(s) {
        return c;
    }
    let name: String = (s.chars())
        .filter(|c| !" -_'.".contains(*c))
        .collect::<String>()
        .to_uppercase();
    match NAMED.binary_search_by(|(n, _)| (*n).cmp(name.as_str())) {
        Ok(i) => {
            let v = NAMED[i].1;
            let c = |shift: u32| ((v >> shift) & 0xff) as f32 / 255.0;
            [c(24), c(16), c(8), c(0)]
        }
        Err(_) => fallback,
    }
}

fn ot_tag(name: &str) -> [u8; 4] {
    let mut t = *b"    ";
    for (d, b) in t.iter_mut().zip(name.bytes()) {
        *d = b;
    }
    t
}

/// `tag=value` pairs separated by `,` (a bare tag is 1).
fn tag_values(s: &str, bare: bool) -> Vec<([u8; 4], f32)> {
    let mut out = vec![];
    for part in s.split(',') {
        let kv: Vec<&str> = part.split('=').map(unquote).collect();
        match kv.as_slice() {
            [k, v] => out.push((ot_tag(k), float(v))),
            [k] if bare => out.push((ot_tag(k), 1.0)),
            _ => {}
        }
    }
    out
}

fn inline_point(s: &str, to: bool) -> Option<u8> {
    Some(match (s, to) {
        ("top" | "t", false) => 0,
        ("center" | "c", false) => INLINE_CENTER_TO,
        ("baseline" | "l", false) => INLINE_BASELINE_TO,
        ("bottom" | "b", false) => INLINE_BOTTOM_TO,
        ("top" | "t", true) => 0,
        ("center" | "c", true) => INLINE_TO_CENTER,
        ("baseline" | "l", true) => INLINE_TO_BASELINE,
        ("bottom" | "b", true) => INLINE_TO_BOTTOM,
        _ => return None,
    })
}

fn inline_preset(s: &str) -> Option<u8> {
    Some(match s {
        "top" | "t" => INLINE_TOP,
        "center" | "c" => INLINE_CENTER,
        "bottom" | "b" => INLINE_BOTTOM,
        _ => return None,
    })
}

/// Image alignment from `img=` or `align=`: a preset, or image point and text point (the
/// image point has no baseline).
fn image_align(sub: &[&str], default: u8) -> u8 {
    match sub {
        [img, text, ..] => {
            let img = inline_point(img, false).filter(|&p| p != INLINE_BASELINE_TO);
            img.unwrap_or(default) | inline_point(text, true).unwrap_or(0)
        }
        [one] => inline_preset(one).unwrap_or(default),
        [] => default,
    }
}

impl RichDoc {
    fn push_font_item(&mut self, f: FontItem) -> bool {
        self.push(ItemKind::Font(f), false)
    }

    /// The font a font tag varies: the nearest font item's, else the theme's normal font.
    fn base_font(&self) -> (DefaultFont, Option<u64>) {
        match self.find_font(self.current()) {
            Some(f) => (f.kind, f.font),
            None => (DefaultFont::Normal, None),
        }
    }

    /// Parses `bbcode` and appends it (Godot's `append_text`). Tags left open stay open for the
    /// next call; a closer that is not the innermost open tag, an unknown tag and a `[` without
    /// `]` are text.
    pub fn append_text(&mut self, bbcode: &str, env: &BbcodeEnv) {
        self.parsing = true;
        let bb = bbcode.replace("\r\n", "\n");
        let len = bb.len();
        let (mut in_bold, mut in_italics, mut after_open, mut after_close) =
            (false, false, false, false);
        let mut pos = 0;
        while pos <= len {
            let brk_pos = bb[pos..].find('[').map_or(len, |i| pos + i);
            let mut txt = bb[pos..brk_pos].to_string();
            if (after_close || after_open) && txt.starts_with('\n') {
                txt.remove(0);
            }
            if brk_pos == len {
                if txt.is_empty() && after_open {
                    txt = "\n".into();
                }
                self.add_text(&txt);
                break;
            }
            let Some(brk_end) = find_unquoted(&bb, b']', brk_pos + 1) else {
                txt.push_str(&bb[brk_pos..]);
                self.add_text(&txt);
                break;
            };
            let tag = &bb[brk_pos + 1..brk_end];
            let block = split_unquoted(tag, b' ');
            let mut options: Vec<(&str, &str)> = vec![];
            let mut name = tag;
            if let Some((first, rest)) = block.split_first() {
                name = first;
                for expr in rest {
                    if let Some(at) = expr.find('=') {
                        options.push((&expr[..at], unquote(&expr[at + 1..])));
                    }
                }
            }
            let opt = |keys: &[&str]| {
                keys.iter()
                    .find_map(|k| options.iter().rev().find(|(o, _)| o == k).map(|(_, v)| *v))
            };
            let (name, value) = match name.find('=') {
                Some(at) => (&name[..at], &name[at + 1..]),
                None => (name, ""),
            };

            if tag.starts_with('/') && !self.tag_stack.is_empty() {
                let top = self.tag_stack.last().unwrap().clone();
                if top == "b" {
                    in_bold = false;
                }
                if top == "i" {
                    in_italics = false;
                }
                if top != tag[1..] {
                    txt.push('[');
                    txt.push_str(tag);
                    self.add_text(&txt);
                    (after_open, after_close) = (false, false);
                    pos = brk_end;
                    continue;
                }
                if txt.is_empty() && after_open {
                    txt = "\n".into();
                }
                after_open = false;
                if tag == "/ol" || tag == "/ul" {
                    if !txt.is_empty() {
                        if !txt.ends_with('\n') {
                            txt.push('\n');
                        }
                    } else if !after_close {
                        txt = "\n".into();
                    }
                    after_close = true;
                } else {
                    after_close = false;
                }
                self.add_text(&txt);
                self.tag_stack.pop();
                pos = brk_end + 1;
                if tag != "/img" && tag != "/dropcap" {
                    self.pop();
                }
                continue;
            }

            let list_tag = tag == "ol" || tag.starts_with("ol ") || tag == "ul";
            if list_tag || tag.starts_with("ul ") {
                if txt.is_empty() && after_open {
                    txt = "\n".into();
                }
                after_open = true;
            } else {
                after_open = false;
            }
            self.add_text(&txt);
            after_close = false;

            let next = brk_end + 1;
            let stack = |d: &mut RichDoc, s: &str| d.tag_stack.push(s.into());
            let paragraph = |alignment| ParagraphItem {
                alignment,
                ..env.paragraph.clone()
            };
            pos = next;
            match tag {
                "b" => {
                    in_bold = true;
                    let kind = match in_italics {
                        true => DefaultFont::BoldItalics,
                        false => DefaultFont::Bold,
                    };
                    self.push_theme_font(kind, 0, None);
                    stack(self, tag);
                }
                "i" => {
                    in_italics = true;
                    let kind = match in_bold {
                        true => DefaultFont::BoldItalics,
                        false => DefaultFont::Italics,
                    };
                    self.push_theme_font(kind, 0, None);
                    stack(self, tag);
                }
                "code" => {
                    self.push_mono();
                    stack(self, tag);
                }
                _ if tag.starts_with("table=") => {
                    let sub = unquoted_list(tag_value(tag));
                    let columns = sub.first().map_or(1, |c| int(c)).max(1);
                    let align = match sub.as_slice() {
                        [_, img, text, ..] => {
                            inline_point(img, false).unwrap_or(0)
                                | inline_point(text, true).unwrap_or(0)
                        }
                        [_, one] => inline_preset(one).unwrap_or(INLINE_TOP),
                        _ => INLINE_TOP,
                    };
                    let row = sub.get(3).map_or(-1, |r| int(r));
                    let name = opt(&["name"]).unwrap_or("");
                    self.push_named_table(columns, align, row, name);
                    stack(self, "table");
                }
                "cell" => {
                    self.push_cell();
                    stack(self, tag);
                }
                _ if tag.starts_with("cell=") => {
                    let ratio = int(tag_value(tag)).max(1);
                    let col = self.current_table_column();
                    self.set_table_column_expand(col, true, ratio, true);
                    self.push_cell();
                    stack(self, "cell");
                }
                _ if tag.starts_with("cell ") => {
                    let shrink = opt(&["shrink"]).is_none_or(|s| s == "true");
                    if let Some(e) = opt(&["expand"]) {
                        let col = self.current_table_column();
                        self.set_table_column_expand(col, true, int(e).max(1), shrink);
                    }
                    self.push_cell();
                    let clear = [0.0; 4];
                    if let Some(b) = opt(&["border"]) {
                        self.set_cell_border_color(color_from_string(b, clear));
                    }
                    if let Some(bg) = opt(&["bg"]) {
                        match unquoted_list(bg).as_slice() {
                            [odd, even] => {
                                let (o, e) = (
                                    color_from_string(odd, clear),
                                    color_from_string(even, clear),
                                );
                                self.set_cell_row_background_color(o, e);
                            }
                            [_] => {
                                let c = color_from_string(bg, clear);
                                self.set_cell_row_background_color(c, c);
                            }
                            _ => {}
                        }
                    }
                    if let Some(p) = opt(&["padding"])
                        && let [l, t, r, b] = unquoted_list(p).as_slice()
                    {
                        self.set_cell_padding([float(l), float(t), float(r), float(b)]);
                    }
                    stack(self, "cell");
                }
                "u" | "s" => {
                    match tag {
                        "u" => self.push_underline([0.0; 4]),
                        _ => self.push_strikethrough([0.0; 4]),
                    };
                    stack(self, tag);
                }
                _ if tag.starts_with("u ") || tag.starts_with("s ") => {
                    let c = opt(&["color"]).map_or([0.0; 4], |c| color_from_string(c, [0.0; 4]));
                    match tag.starts_with('u') {
                        true => self.push_underline(c),
                        false => self.push_strikethrough(c),
                    };
                    stack(self, &tag[..1]);
                }
                _ if tag.starts_with("char=") => {
                    let code = hex_to_int(tag_value(tag));
                    if let Some(c) = u32::try_from(code).ok().and_then(char::from_u32)
                        && c != '\0'
                    {
                        self.add_text(c.encode_utf8(&mut [0; 4]));
                    }
                }
                _ if char_tag(tag).is_some() => {
                    let c = char_tag(tag).unwrap();
                    self.add_text(c.encode_utf8(&mut [0; 4]));
                }
                "center" | "fill" | "left" | "right" => {
                    let a = match tag {
                        "center" => Align::Center,
                        "fill" => Align::Fill,
                        "left" => Align::Left,
                        _ => Align::Right,
                    };
                    self.push_paragraph(paragraph(a));
                    stack(self, tag);
                }
                "ul" => {
                    self.push_list(1, ListType::Dots, false, "•");
                    stack(self, tag);
                }
                _ if tag.starts_with("ul bullet=") => {
                    self.push_list(1, ListType::Dots, false, tag_value(tag));
                    stack(self, "ul");
                }
                "ol" | "ol type=1" | "ol type=a" | "ol type=A" | "ol type=i" | "ol type=I" => {
                    let (t, cap) = match tag {
                        "ol type=a" => (ListType::Letters, false),
                        "ol type=A" => (ListType::Letters, true),
                        "ol type=i" => (ListType::Roman, false),
                        "ol type=I" => (ListType::Roman, true),
                        _ => (ListType::Numbers, false),
                    };
                    self.push_list(1, t, cap, "•");
                    stack(self, "ol");
                }
                "indent" => {
                    self.push_indent(1);
                    stack(self, tag);
                }
                _ if tag.starts_with("lang=") => {
                    self.push_language(unquote(tag_value(tag)));
                    stack(self, "lang");
                }
                "br" => self.add_text("\r"),
                "p" => {
                    self.push_paragraph(ParagraphItem::default());
                    stack(self, "p");
                }
                _ if tag.starts_with("p ") => {
                    let mut p = ParagraphItem {
                        alignment: Align::Left,
                        direction: TextDir::Inherited,
                        st_parser: StParser::Default,
                        ..env.paragraph.clone()
                    };
                    if let Some(j) = opt(&["justification_flags", "jst"]) {
                        p.justify = 0;
                        for f in split_unquoted(j, b',') {
                            p.justify |= match f {
                                "kashida" | "k" => 1,
                                "word" | "w" => 2,
                                "trim" | "tr" => 4,
                                "after_last_tab" | "lt" => 8,
                                "skip_last" | "sl" => 32,
                                "skip_last_with_chars" | "sv" => 64,
                                "do_not_skip_single" | "ns" => 128,
                                _ => 0,
                            };
                        }
                    }
                    if let Some(t) = opt(&["tab_stops"]) {
                        p.tab_stops = (t.split([',', ';']))
                            .filter(|s| !s.is_empty())
                            .map(float)
                            .collect();
                    }
                    if let Some(a) = opt(&["align"]) {
                        p.alignment = match a {
                            "l" | "left" => Align::Left,
                            "c" | "center" => Align::Center,
                            "r" | "right" => Align::Right,
                            "f" | "fill" => Align::Fill,
                            _ => p.alignment,
                        };
                    }
                    if let Some(d) = opt(&["direction", "dir"]) {
                        p.direction = match d {
                            "a" | "auto" => TextDir::Auto,
                            "l" | "ltr" => TextDir::Ltr,
                            "r" | "rtl" => TextDir::Rtl,
                            _ => p.direction,
                        };
                    }
                    if let Some(l) = opt(&["language", "lang"]) {
                        p.language = l.into();
                    }
                    if let Some(s) = opt(&["bidi_override", "st"]) {
                        p.st_parser = match s {
                            "d" | "default" => StParser::Default,
                            "u" | "uri" => StParser::Uri,
                            "f" | "file" => StParser::File,
                            "e" | "email" => StParser::Email,
                            "l" | "list" => StParser::List,
                            "n" | "gdscript" => StParser::GdScript,
                            "c" | "custom" => StParser::Custom,
                            _ => p.st_parser,
                        };
                    }
                    self.push_paragraph(p);
                    stack(self, "p");
                }
                "url" => {
                    let end = bb[brk_end..].find('[').map_or(len, |i| brk_end + i);
                    let url = unquote(&bb[brk_end + 1..end]);
                    self.push_meta(url, MetaUnderline::Always, "");
                    stack(self, tag);
                }
                _ if tag.starts_with("url ") => {
                    let underline = match opt(&["underline"]) {
                        Some("never") => MetaUnderline::Never,
                        Some("hover") => MetaUnderline::OnHover,
                        _ => MetaUnderline::Always,
                    };
                    let tooltip = opt(&["tooltip"]).unwrap_or("");
                    self.push_meta(opt(&["href"]).unwrap_or(""), underline, tooltip);
                    stack(self, "url");
                }
                _ if tag.starts_with("url=") => {
                    self.push_meta(unquote(tag_value(tag)), MetaUnderline::Always, "");
                    stack(self, "url");
                }
                _ if tag.starts_with("hint=") => {
                    self.push_hint(unquote(tag_value(tag)));
                    stack(self, "hint");
                }
                _ if tag.starts_with("dropcap") => {
                    let font = opt(&["font", "f"]).and_then(|f| env.font.and_then(|load| load(f)));
                    let margins = match opt(&["margins"]).map(unquoted_list).as_deref() {
                        Some([l, t, r, b]) => [float(l), float(t), float(r), float(b)],
                        _ => [0.0; 4],
                    };
                    let end = bb[brk_end..].find('[').map_or(len, |i| brk_end + i);
                    let dc = DropcapItem {
                        text: bb[brk_end + 1..end].into(),
                        font,
                        size: opt(&["font_size"]).map_or(env.normal_font_size * 3, int),
                        margins,
                        color: opt(&["color"]).map_or(env.default_color, |c| {
                            color_from_string(c, env.default_color)
                        }),
                        outline_size: opt(&["outline_size"]).map_or(env.outline_size, int),
                        outline_color: (opt(&["outline_color"]))
                            .map_or(env.font_outline_color, |c| {
                                color_from_string(c, env.font_outline_color)
                            }),
                    };
                    self.push_dropcap(dc);
                    pos = end;
                    stack(self, name);
                }
                _ if tag.starts_with("hr") => {
                    let align = match opt(&["align"]) {
                        Some("l" | "left") => Align::Left,
                        Some("r" | "right") => Align::Right,
                        _ => Align::Center,
                    };
                    let color = (opt(&["color"])).map_or(env.default_color, |c| {
                        color_from_string(c, env.default_color)
                    });
                    let (w, wp) =
                        opt(&["width"]).map_or((90, true), |w| (int(w), w.ends_with('%')));
                    let (h, hp) =
                        opt(&["height"]).map_or((2, false), |h| (int(h), h.ends_with('%')));
                    self.add_hr(env.rule, w, h, color, align, wp, hp);
                }
                _ if tag.starts_with("img") => {
                    let mut align = INLINE_CENTER;
                    if tag.starts_with("img=")
                        && let Some(first) = block.first()
                    {
                        align = image_align(&unquoted_list(tag_value(first)), align);
                    }
                    let end = bb[brk_end..].find('[').map_or(len, |i| brk_end + i);
                    let path = &bb[brk_end + 1..end];
                    if let Some((image, texture_size)) = env.image.and_then(|load| load(path)) {
                        let mut img = ImageItem {
                            image,
                            texture_size,
                            color: [1.0; 4],
                            ..ImageItem::default()
                        };
                        if let Some(r) = opt(&["region"])
                            && let [x, y, w, h] = split_unquoted(r, b',').as_slice()
                        {
                            img.region = [float(x), float(y), float(w), float(h)];
                        }
                        if let Some(c) = opt(&["color"]) {
                            img.color = color_from_string(c, img.color);
                        }
                        img.alt = opt(&["alt"]).unwrap_or("").into();
                        if !value.is_empty() {
                            let (w, h) = value.split_once('x').unwrap_or((value, ""));
                            if w.ends_with('%') || h.ends_with('%') {
                                img.width_unit = UNIT_PERCENT;
                            }
                            (img.width, img.height) = (float(w), float(h));
                        } else {
                            if let Some(a) = opt(&["align"]) {
                                align = image_align(&unquoted_list(a), align);
                            }
                            let sized = |v: &str| {
                                if let Some(p) = v.strip_suffix('%') {
                                    (float(p), UNIT_PERCENT)
                                } else if let Some(e) = v.strip_suffix("em") {
                                    (float(e), UNIT_EM)
                                } else {
                                    (float(v), UNIT_PIXEL)
                                }
                            };
                            if let Some(w) = opt(&["width"]) {
                                (img.width, img.width_unit) = sized(w);
                            }
                            if let Some(h) = opt(&["height"]) {
                                (img.height, img.height_unit) = sized(h);
                            }
                            img.tooltip = opt(&["tooltip"]).unwrap_or("").into();
                            img.pad = opt(&["pad"]) == Some("true");
                        }
                        img.inline_align = align;
                        self.add_image(img);
                    }
                    pos = end;
                    stack(self, name);
                }
                _ if tag.starts_with("color=") => {
                    self.push_color(color_from_string(
                        unquote(tag_value(tag)),
                        env.default_color,
                    ));
                    stack(self, "color");
                }
                _ if tag.starts_with("outline_color=") => {
                    let c = color_from_string(unquote(tag_value(tag)), env.default_color);
                    self.push_outline_color(c);
                    stack(self, "outline_color");
                }
                _ if tag.starts_with("font_size=") => {
                    self.push_font_size(int(tag_value(tag)));
                    stack(self, "font_size");
                }
                _ if tag.starts_with("opentype_features=") || tag.starts_with("otf=") => {
                    let at = tag.find('=').unwrap();
                    let (kind, font) = self.base_font();
                    let options = FontOptions {
                        features: tag_values(&tag[at + 1..], true),
                        ..FontOptions::default()
                    };
                    self.push_font_item(FontItem {
                        kind,
                        font,
                        size: 0,
                        def_size: kind != DefaultFont::Custom,
                        options: Some(Box::new(options)),
                    });
                    stack(self, &tag[..at]);
                }
                _ if tag.starts_with("font") => {
                    let (mut kind, mut font) = self.base_font();
                    let load = |path: &str| env.font.and_then(|f| f(path));
                    if tag.starts_with("font=")
                        && let Some(f) = block.first().and_then(|b| load(unquote(tag_value(b))))
                    {
                        (kind, font) = (DefaultFont::Custom, Some(f));
                    }
                    if let Some(f) = opt(&["name", "n"]).and_then(load) {
                        (kind, font) = (DefaultFont::Custom, Some(f));
                    }
                    let size = opt(&["size", "s"]).map_or(-1, int);
                    let mut o = FontOptions::default();
                    for (i, keys) in [
                        ["glyph_spacing", "gl"],
                        ["space_spacing", "sp"],
                        ["top_spacing", "top"],
                        ["bottom_spacing", "bt"],
                    ]
                    .iter()
                    .enumerate()
                    {
                        o.spacing[i] = opt(keys).map(int);
                    }
                    o.embolden = opt(&["embolden", "emb"]).map(float);
                    o.face_index = opt(&["face_index", "fi"]).map(int);
                    o.slant = opt(&["slant", "sln"]).map(float);
                    if let Some(v) = opt(&["opentype_variation", "otv"]) {
                        o.variations = tag_values(v, false);
                    }
                    if let Some(f) = opt(&["opentype_features", "otf"]) {
                        o.features = tag_values(f, true);
                    }
                    self.push_font_item(FontItem {
                        kind,
                        font,
                        size,
                        def_size: kind != DefaultFont::Custom && size <= 0,
                        options: Some(Box::new(o)),
                    });
                    stack(self, "font");
                }
                _ if tag.starts_with("outline_size=") => {
                    self.push_outline_size(int(tag_value(tag)).max(0));
                    stack(self, "outline_size");
                }
                _ if name == "fade" => {
                    let start = opt(&["start"]).map_or(0, int);
                    self.push_fade(start, opt(&["length"]).map_or(10, int));
                    stack(self, "fade");
                }
                _ if name == "shake" => {
                    let connected = opt(&["connected"]).is_none_or(|c| godot_to_int(c) != 0);
                    let level = opt(&["level"]).map_or(5, int);
                    self.push_shake(level, opt(&["rate"]).map_or(20.0, float), connected);
                    stack(self, "shake");
                }
                _ if name == "wave" => {
                    let connected = opt(&["connected"]).is_none_or(|c| godot_to_int(c) != 0);
                    let amp = opt(&["amp"]).map_or(20.0, float);
                    self.push_wave(opt(&["freq"]).map_or(5.0, float), amp, connected);
                    stack(self, "wave");
                }
                _ if name == "tornado" => {
                    let connected = opt(&["connected"]).is_none_or(|c| godot_to_int(c) != 0);
                    let radius = opt(&["radius"]).map_or(10.0, float);
                    self.push_tornado(opt(&["freq"]).map_or(1.0, float), radius, connected);
                    stack(self, "tornado");
                }
                _ if name == "rainbow" => {
                    let f = |k: &str, d: f32| opt(&[k]).map_or(d, float);
                    self.push_rainbow(
                        f("sat", 0.8),
                        f("val", 0.8),
                        f("freq", 1.0),
                        f("speed", 1.0),
                    );
                    stack(self, "rainbow");
                }
                _ if name == "pulse" => {
                    let d = [1.0, 1.0, 1.0, 0.25];
                    let color = opt(&["color"]).map_or(d, |c| color_from_string(c, d));
                    let freq = opt(&["freq"]).map_or(1.0, float);
                    self.push_pulse(color, freq, opt(&["ease"]).map_or(-2.0, float));
                    stack(self, "pulse");
                }
                _ if tag.starts_with("bgcolor=") || tag.starts_with("fgcolor=") => {
                    let c = color_from_string(unquote(tag_value(tag)), env.default_color);
                    match tag.starts_with('b') {
                        true => self.push_bgcolor(c),
                        false => self.push_fgcolor(c),
                    };
                    stack(self, &tag[..7]);
                }
                _ => {
                    let effect = block.first().filter(|id| env.effect.is_some_and(|e| e(id)));
                    match effect {
                        Some(id) => {
                            let props = (block[1..].iter())
                                .map(|e| match e.split_once('=') {
                                    Some((k, v)) => (k.to_string(), v.to_string()),
                                    None => (e.to_string(), String::new()),
                                })
                                .collect();
                            self.push_customfx(id, props);
                            stack(self, id);
                        }
                        None => {
                            self.add_text("[");
                            pos = brk_pos + 1;
                        }
                    }
                }
            }
        }
        self.parsing = false;
    }
}

/// The character a character tag stands for.
fn char_tag(tag: &str) -> Option<char> {
    Some(match tag {
        "lb" => '[',
        "rb" => ']',
        "lrm" => '\u{200e}',
        "rlm" => '\u{200f}',
        "lre" => '\u{202a}',
        "rle" => '\u{202b}',
        "lro" => '\u{202d}',
        "rlo" => '\u{202e}',
        "pdf" => '\u{202c}',
        "alm" => '\u{061c}',
        "lri" => '\u{2066}',
        // Godot's table maps `rli` here, not to U+2067.
        "rli" => '\u{2027}',
        "fsi" => '\u{2068}',
        "pdi" => '\u{2069}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        "wj" => '\u{2060}',
        "shy" => '\u{ad}',
        _ => return None,
    })
}
