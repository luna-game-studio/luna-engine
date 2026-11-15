//! Doc files: Markdown with TOML front matter between `+++` lines. In an operation's file the
//! paragraphs before the steps are the goal and the first ordered list the steps. In a reference
//! doc's file, sections list descriptions of what its declaration declares: `## Fields` in a
//! component's or channel's, `## Params`, `## Returns` and `## Errors` in an API entry's, and
//! in a host or C function's `## Params`, `## Errors` and a `## Returns` paragraph. In all, each
//! `## Example: <title>` section's first fenced block is an example, and everything else the
//! details.

use luna_data::{Diagnostic, Item, Pos, Table, Value, Where};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};
use serde::Deserialize;

use super::DocExample;

const NO_FRONT: &str = "a doc file starts with its front matter: TOML between `+++` lines";

/// The sections whose lists describe what an entry declares; which of them a file takes depends
/// on its kind.
const LIST_SECTIONS: [&str; 4] = ["Fields", "Params", "Returns", "Errors"];

/// The sections a reference doc of `kind` takes besides `## Example: <title>`.
fn sections(kind: &str) -> &'static [&'static str] {
    match kind {
        "component" | "channel" => &["Fields"],
        _ => &["Params", "Returns", "Errors"],
    }
}

/// Whether a host or C function's `## Returns` section, which holds one paragraph.
fn paragraph(kind: &str, section: &str) -> bool {
    matches!(kind, "host_function" | "c_function") && section == "Returns"
}

/// An item of a section's list, `` - `name`: description ``: its section, its name, its text
/// with its lines joined, and where its name is.
pub(crate) struct ListItem {
    pub(crate) section: &'static str,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) at: Pos,
}

/// A Markdown doc file read into its parts, with the line each part starts on.
pub(crate) struct Markdown {
    pub(crate) front: Item,
    /// The line of the opening `+++`.
    pub(crate) front_line: u32,
    pub(crate) goal: String,
    pub(crate) goal_line: u32,
    pub(crate) steps: Vec<(String, u32)>,
    pub(crate) details: String,
    pub(crate) details_line: u32,
    pub(crate) examples: Vec<(DocExample, u32)>,
    /// The items of a reference doc's list sections, in the file's order.
    pub(crate) items: Vec<ListItem>,
    /// A host or C function's `## Returns` paragraph, its lines joined.
    pub(crate) returns: String,
    /// Each list or paragraph section with where its heading is.
    pub(crate) sections: Vec<(&'static str, Pos)>,
}

impl Markdown {
    /// The front matter as `T`, each error at its line in the file.
    pub(crate) fn front<'a, T: Deserialize<'a>>(&'a self) -> Result<T, Vec<Diagnostic>> {
        luna_data::from_item(&self.front).map_err(|d| self.shift(d))
    }

    /// Diagnostics of the front matter's text at their lines in the file; one without a place
    /// goes to the opening `+++`.
    pub(crate) fn shift(&self, mut found: Vec<Diagnostic>) -> Vec<Diagnostic> {
        for d in &mut found {
            d.at = match d.at {
                Where::Pos(p) if p != Pos::NONE => Where::Pos(Pos {
                    line: p.line + self.front_line,
                    ..p
                }),
                _ => Where::Pos(self.at(0)),
            };
        }
        found
    }

    /// Where line `n` of the front matter's text is in the file.
    pub(crate) fn at(&self, n: u32) -> Pos {
        Pos {
            line: self.front_line + n,
            col: 1,
        }
    }
}

#[derive(PartialEq)]
enum Section {
    Goal,
    Body,
    Example,
    /// The list of the named section.
    Items(&'static str),
    /// A host or C function's `## Returns`.
    Returns,
}

/// Reads a Markdown doc file into its front matter (parsed, not yet typed) and its body: an
/// operation's, or with `reference` the file of a reference doc of that kind, which has no goal
/// or steps and takes its kind's sections.
pub(crate) fn read(text: &str, reference: Option<&str>) -> Result<Markdown, Vec<Diagnostic>> {
    // A CRLF checkout reads as the LF one, so its English hashes the same.
    let text = &*text.replace("\r\n", "\n");
    let line = |at: usize| text[..at].matches('\n').count() as u32 + 1;
    let fail = |at: usize, message: &str| {
        let at = Pos {
            line: line(at),
            col: 1,
        };
        Err(vec![Diagnostic::new(at, message)])
    };
    if text.trim_start().starts_with("---") {
        return fail(0, "front matter is TOML between `+++` lines, not `---`");
    }
    let mut md = Markdown {
        front: Item::new(Value::Table(Table::new())),
        front_line: 0,
        goal: String::new(),
        goal_line: 0,
        steps: Vec::new(),
        details: String::new(),
        details_line: 0,
        examples: Vec::new(),
        items: Vec::new(),
        returns: String::new(),
        sections: Vec::new(),
    };
    let (mut goal, mut details): (Vec<String>, Vec<(u32, &str)>) = (Vec::new(), Vec::new());
    let mut front: Option<(usize, String)> = None;
    let start = match reference {
        Some(_) => Section::Body,
        None => Section::Goal,
    };
    let (mut depth, mut first, mut section) = (0, true, start);
    // What the open top-level block collects: front matter, an example's code, steps, the
    // items of a `## Fields` list.
    let (mut in_front, mut in_code, mut in_steps, mut in_items) = (false, false, false, false);
    // The open step or item has its paragraph; a loose list wraps each one's text in one.
    let mut step_paragraph = false;
    let options = Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        let slice = &text[range.clone()];
        match event {
            Event::Start(tag) if depth == 0 => {
                depth += 1;
                let opening = std::mem::replace(&mut first, false);
                match tag {
                    Tag::MetadataBlock(_) if opening => in_front = true,
                    Tag::MetadataBlock(_) => return fail(range.start, "a second `+++` block"),
                    _ if opening => return fail(0, NO_FRONT),
                    Tag::Heading {
                        level: HeadingLevel::H1,
                        ..
                    } => {
                        return fail(
                            range.start,
                            "a doc file has no first-level heading: its summary is the title",
                        );
                    }
                    Tag::Heading {
                        level: HeadingLevel::H2,
                        ..
                    } if reference.is_some() && LIST_SECTIONS.contains(&heading(slice)) => {
                        let kind = reference.unwrap_or_default();
                        let takes = sections(kind);
                        let Some(name) = takes.iter().find(|n| **n == heading(slice)) else {
                            let mut list: Vec<String> =
                                takes.iter().map(|n| format!("`## {n}`")).collect();
                            list.push("`## Example: <title>`".into());
                            let last = list.pop().unwrap_or_default();
                            let m = format!(
                                "a {kind}'s file takes {} and {last} sections, not `## {}`",
                                list.join(", "),
                                heading(slice)
                            );
                            return fail(range.start, &m);
                        };
                        let at = Pos {
                            line: line(range.start),
                            col: 1,
                        };
                        md.sections.push((name, at));
                        section = match paragraph(kind, name) {
                            true => Section::Returns,
                            false => Section::Items(name),
                        };
                    }
                    Tag::Heading {
                        level: HeadingLevel::H2,
                        ..
                    } if example_title(slice).is_some() => {
                        section = Section::Example;
                        let title = example_title(slice).unwrap_or_default().to_string();
                        let example = DocExample {
                            title,
                            ..Default::default()
                        };
                        md.examples.push((example, line(range.start)));
                    }
                    Tag::Paragraph if section == Section::Goal => {
                        if goal.is_empty() {
                            md.goal_line = line(range.start);
                        }
                        goal.push(joined(slice));
                    }
                    Tag::List(Some(_))
                        if reference.is_none()
                            && section != Section::Example
                            && md.steps.is_empty() =>
                    {
                        (section, in_steps) = (Section::Body, true);
                    }
                    Tag::CodeBlock(CodeBlockKind::Fenced(info))
                        if section == Section::Example
                            && md.examples.last().is_some_and(|e| e.0.lang.is_empty()) =>
                    {
                        let lang = info.split_whitespace().next().unwrap_or("");
                        if lang.is_empty() {
                            return fail(range.start, "an example's fence names its language");
                        }
                        md.examples.last_mut().unwrap().0.lang = lang.to_string();
                        in_code = true;
                    }
                    Tag::Heading {
                        level: HeadingLevel::H2,
                        ..
                    } => {
                        section = Section::Body;
                        details.push((line(range.start), slice.trim_end()));
                    }
                    Tag::List(_) if matches!(section, Section::Items(_)) => in_items = true,
                    Tag::Paragraph if section == Section::Returns && md.returns.is_empty() => {
                        md.returns = joined(slice);
                    }
                    _ if section == Section::Returns => {
                        return fail(
                            range.start,
                            "a `## Returns` section holds one paragraph and nothing else",
                        );
                    }
                    _ if matches!(section, Section::Items(_)) => {
                        let Section::Items(name) = section else {
                            unreachable!()
                        };
                        let m = format!("a `## {name}` section holds its list and nothing else");
                        return fail(range.start, &m);
                    }
                    _ => {
                        if section == Section::Goal {
                            section = Section::Body;
                        }
                        details.push((line(range.start), slice.trim_end()));
                    }
                }
            }
            Event::Start(Tag::Item) if depth == 1 && in_steps => {
                (depth, step_paragraph) = (depth + 1, false);
                md.steps.push((joined(item_text(slice)), line(range.start)));
            }
            Event::Start(Tag::Item) if depth == 1 && in_items => {
                (depth, step_paragraph) = (depth + 1, false);
                let item = joined(item_text(slice));
                let named = item.strip_prefix('`').and_then(|t| t.split_once("`:"));
                let Section::Items(within) = section else {
                    unreachable!("items are read in a list section")
                };
                let Some((name, described)) = named else {
                    let what = match within {
                        "Params" => "its param's name",
                        "Errors" => "its status",
                        _ => "its field's name",
                    };
                    let m = format!(
                        "an item starts with {what} as a code span and a colon: \
                         - `name`: description"
                    );
                    return fail(range.start, &m);
                };
                if described.trim().is_empty() {
                    return fail(
                        range.start,
                        &format!(
                            "the item of `{name}` describes nothing: \
                             write its description, or leave the item out"
                        ),
                    );
                }
                // The name is at the item's first backtick.
                let at = range.start + slice.find('`').unwrap_or(0);
                let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
                md.items.push(ListItem {
                    section: within,
                    name: name.to_string(),
                    text: described.trim().to_string(),
                    at: Pos {
                        line: line(at),
                        col: text[line_start..at].chars().count() as u32 + 1,
                    },
                });
            }
            Event::Start(tag) if depth == 2 && (in_steps || in_items) && !inline(&tag) => {
                if !matches!(tag, Tag::Paragraph) || std::mem::replace(&mut step_paragraph, true) {
                    let m = match md.items.last() {
                        Some(item) if in_items => format!(
                            "the item of `{}` holds more than its text: an item is a single \
                             paragraph, without lists, code blocks or more paragraphs",
                            item.name
                        ),
                        _ => format!(
                            "step {} holds more than its text: a step is a single paragraph, \
                             without lists, code blocks or more paragraphs",
                            md.steps.len()
                        ),
                    };
                    return fail(range.start, &m);
                }
                depth += 1;
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth -= 1;
                if depth == 0 {
                    (in_front, in_code, in_steps, in_items) = (false, false, false, false);
                }
            }
            Event::Text(t) if in_front => {
                let (_, front) = front.get_or_insert_with(|| (range.start, String::new()));
                front.push_str(&t);
            }
            Event::Text(t) if in_code => md.examples.last_mut().unwrap().0.code.push_str(&t),
            Event::Rule if depth == 0 => {
                if std::mem::replace(&mut first, false) {
                    return fail(0, NO_FRONT);
                }
                if section == Section::Goal {
                    section = Section::Body;
                }
                details.push((line(range.start), slice.trim_end()));
            }
            _ => {}
        }
    }
    let Some((at, front)) = front else {
        return fail(0, NO_FRONT);
    };
    md.front_line = line(at) - 1;
    md.front = luna_data::toml::parse(&front).map_err(|d| md.shift(d))?;
    if let Some((_, at)) = md.examples.iter().find(|e| e.0.lang.is_empty()) {
        let at = Pos { line: *at, col: 1 };
        return Err(vec![Diagnostic::new(
            at,
            "an example section holds its code in a fenced block, its language after the fence",
        )]);
    }
    md.goal = goal.join("\n\n");
    md.details_line = details.first().map_or(0, |d| d.0);
    md.details = (details.iter().map(|d| d.1))
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(md)
}

/// A heading's text, without its `#`s.
fn heading(heading: &str) -> &str {
    let text = heading.lines().next().unwrap_or("");
    text.trim_start_matches('#').trim()
}

/// The title of a `## Example: <title>` heading (empty for `## Example`), else `None`.
fn example_title(text: &str) -> Option<&str> {
    match heading(text).strip_prefix("Example") {
        Some("") => Some(""),
        Some(rest) => Some(rest.strip_prefix(':')?.trim()),
        None => None,
    }
}

/// Whether `tag` is inline: emphasis, a link or an image within a paragraph's text.
fn inline(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

/// A list item's text without its marker (`1.`, `2)`, `-`, `*`, `+`).
fn item_text(item: &str) -> &str {
    let item = item
        .trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit());
    item.strip_prefix(['.', ')', '-', '*', '+']).unwrap_or(item)
}

/// Text as written, its lines joined by single spaces, as Markdown reads a paragraph.
fn joined(text: &str) -> String {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.collect::<Vec<_>>().join(" ")
}

/// The code spans and link targets of Markdown `text`, in order.
pub(crate) fn spans(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut code, mut links) = (Vec::new(), Vec::new());
    for event in Parser::new(text) {
        match event {
            Event::Code(c) => code.push(c.to_string()),
            Event::Start(Tag::Link { dest_url, .. }) => links.push(dest_url.to_string()),
            _ => {}
        }
    }
    (code, links)
}
