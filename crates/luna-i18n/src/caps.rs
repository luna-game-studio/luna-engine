//! What agents use: `i18n.check`, `i18n.missing.list` and `i18n.language.set`, and the keys
//! other modules bind, which `i18n.check` checks.

use std::sync::{Arc, Mutex, Weak};

use luna_app::lang;
use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::Registry;
use serde_json::{Value, json};

use crate::module::{CACHE, Cache, apply};
use crate::table::{self, Msg};
use crate::testing::{behind, check_file, messages};

/// What reads the message keys a module binds in a Registry: `(where, key)` pairs, `where`
/// naming what binds it (`entity hud/keys`, `window title`).
pub type BoundKeys = fn(&mut Registry) -> Vec<(String, String)>;

/// Each App's registrations, by Registry id, in the order they were made; an entry ends when
/// its owner drops what [`check_bound_keys`] returned.
static BOUND: Mutex<Vec<(u64, &'static str, Weak<BoundKeys>)>> = Mutex::new(Vec::new());

/// Has `i18n.check` of `registry`'s App ask `of` for the keys `owner` binds, in place of what
/// `owner` gave before: a key English lacks fails the check. The registration lasts while the
/// returned value is held, so the module that registers keeps it and drops it when it unloads.
/// luna-ui gives its `UiText` and `text_keys`, luna.platform its window title.
pub fn check_bound_keys(registry: &Registry, owner: &'static str, of: BoundKeys) -> Arc<BoundKeys> {
    let held = Arc::new(of);
    let mut bound = BOUND.lock().unwrap_or_else(|e| e.into_inner());
    bound.retain(|(id, o, w)| w.strong_count() > 0 && (*id, *o) != (registry.id(), owner));
    bound.push((registry.id(), owner, Arc::downgrade(&held)));
    held
}

/// The registrations of `registry`'s App.
fn bound_keys(registry: &Registry) -> Vec<Arc<BoundKeys>> {
    let bound = BOUND.lock().unwrap_or_else(|e| e.into_inner());
    let own = bound.iter().filter(|(id, _, _)| *id == registry.id());
    own.filter_map(|(_, _, w)| w.upgrade()).collect()
}

fn invalid(why: impl Into<String>) -> CapError {
    CapError::InvalidArgs(why.into())
}

/// Optional string argument `key`.
fn optional<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, CapError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(invalid(format!("`{key}` must be a string"))),
    }
}

fn cache(app: &App) -> Result<luna_app::SlotRef<Cache>, CapError> {
    CACHE
        .read(&app.registry)
        .ok_or_else(|| CapError::Failed("luna.i18n is not loaded".into()))
}

/// `path:line:col: message` as the `at` and the message.
// shortcut: splits at the first ": ", so a table path holding ": " splits early; carry the
// position apart from the message if one ever does.
fn located(problem: &str) -> Value {
    let (at, message) = problem.split_once(": ").unwrap_or(("", problem));
    json!({ "at": at, "message": message })
}

fn check(app: &mut App, args: Value) -> Result<Value, CapError> {
    let module = optional(&args, "module")?;
    let language = optional(&args, "language")?;
    let c = cache(app)?;
    let shown = |l: &str| language.is_none_or(|x| x == l);
    let mut tables = Vec::new();
    let mut problems = Vec::new();
    let mut english_ids: Vec<&String> = Vec::new();
    for s in &c.sources {
        let english = messages(&s.files, "en");
        english_ids.extend(english.iter().map(|m| &m.id));
        if module.is_some_and(|m| m != s.owner) {
            continue;
        }
        let behind = behind(&s.owner, &s.files);
        for (path, p) in &s.problems {
            if table::language_of(path).is_none_or(shown) {
                problems.push(located(p));
            }
        }
        for f in s.files.iter().filter(|f| shown(&f.language)) {
            let r = behind.iter().find(|r| r.language == f.language);
            tables.push(json!({
                "module": s.owner,
                "language": f.language,
                "messages": f.messages.len(),
                "missing": r.map_or(0, |r| r.missing.len()),
                "stale": r.map_or(0, |r| r.stale.len()),
                "path": f.path,
            }));
            problems.extend(check_file(f, &english).iter().map(|p| located(p)));
        }
    }
    // English's `[assets]` is check_file's; a translation's needs the project's assets.
    let remapping: Vec<&crate::table::File> = (c.sources.iter())
        .filter(|s| module.is_none_or(|m| m == s.owner))
        .flat_map(|s| &s.files)
        .filter(|f| f.language != "en" && shown(&f.language))
        .collect();
    let remaps = crate::remap::check(&app.registry, &remapping);
    problems.extend(remaps.iter().map(|p| located(p)));
    if module.is_none() {
        let bound = bound_keys(&app.registry);
        for (at, key) in bound.iter().flat_map(|of| of(&mut app.registry)) {
            if key.is_empty() || english_ids.contains(&&key) {
                continue;
            }
            let message = match crate::module::nearest(&key, english_ids.iter().copied()) {
                Some(n) => format!("no message \"{key}\"; nearest: {n}"),
                None => format!("no message \"{key}\""),
            };
            problems.push(json!({ "at": at, "message": message }));
        }
        let listed = c.listed_from.as_ref().is_some_and(|b| !b.is_empty());
        let has_table = |l: &str| {
            c.sources
                .iter()
                .flat_map(|s| &s.files)
                .any(|f| f.language == l)
        };
        for l in c
            .listed
            .iter()
            .filter(|l| listed && *l != "en" && shown(l) && !has_table(l))
        {
            problems.push(json!({
                "at": "project",
                "message": format!("the game lists {l}, which no table has; write strings/{l}.strings.toml"),
            }));
        }
    }
    Ok(json!({
        "language": crate::language(&app.registry),
        "languages": c.listed,
        "tables": tables,
        "ok": problems.is_empty(),
        "problems": problems,
    }))
}

fn missing(app: &mut App, args: Value) -> Result<Value, CapError> {
    let language = optional(&args, "language")?.ok_or_else(|| {
        invalid("`language` is required: the language to translate into, such as zh-CN")
    })?;
    let language = lang::spelling(language).map_err(|e| invalid(e.0))?;
    let module = optional(&args, "module")?;
    let only_stale = match args.get("stale") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(invalid("`stale` must be true or false")),
    };
    let c = cache(app)?;
    let mut entries = Vec::new();
    let sources = c
        .sources
        .iter()
        .filter(|s| module.is_none_or(|m| m == s.owner));
    for s in sources.filter(|_| !["en", "en-XA"].contains(&language.as_str())) {
        let Some(en) = s.files.iter().find(|f| f.language == "en") else {
            continue;
        };
        let write_to = match en.path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{language}.strings.toml"),
            None => format!("{language}.strings.toml"),
        };
        let translated = messages(&s.files, &language);
        for e in messages(&s.files, "en") {
            let t: Option<&&Msg> = translated.iter().find(|t| t.id == e.id);
            let state = match t {
                None if only_stale => continue,
                None => "missing",
                Some(t) if t.source != Some(e.view) => "stale",
                Some(_) => continue,
            };
            let mut entry = json!({
                "id": e.id,
                "state": state,
                "module": s.owner,
                "write_to": write_to,
                "english": e.view(),
                "description": e.description,
                "source": format!("{:016x}", e.view),
            });
            if let Some(t) = t {
                entry["translation"] = Value::Object(t.view());
            }
            entries.push(entry);
        }
    }
    Ok(json!({ "total": entries.len(), "entries": entries }))
}

fn language_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let requested = optional(&args, "language")?.ok_or_else(|| {
        invalid("`language` is required: a BCP 47 tag such as zh-CN, empty for the player's")
    })?;
    let from = crate::language(&app.registry);
    crate::set_language(&mut app.registry, requested).map_err(|e| invalid(e.0))?;
    if let Some(mut c) = CACHE.write(&app.registry) {
        apply(&mut app.registry, &mut c);
    }
    Ok(json!({
        "requested": requested,
        "language": crate::language(&app.registry),
        "from": from,
    }))
}

/// Registers the three capabilities.
pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let string = |what: &str| json!({ "type": "string", "description": what });
    ctx.capability(
        CapabilityDesc {
            title: "Check string tables".into(),
            summary:
                "Checks every string table loaded and the message keys bound in the Registry; \
                      counts messages, missing and stale translations per module and language."
                    .into(),
            description: "Fails (`ok` false) on what `check_strings` fails on, with each \
                          problem's `at` (`path:line:col`) and `message`, and on a key that UI \
                          text or the window title binds and English lacks, and on an asset a \
                          translation's `[assets]` shows in place of another that is no import \
                          of the same importer, names nothing or is remapped itself. Missing and \
                          stale \
                          translations are counted, never failures: list them with \
                          `i18n.missing.list`. `luna-asset check` runs it."
                .into(),
            keywords: vec![
                "translation".into(),
                "localization".into(),
                "strings".into(),
                "language".into(),
            ],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "module": string("Only this module's tables (`project` for the project's)."),
                    "language": string("Only this language's tables, a BCP 47 tag."),
                }
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({}), "check every table"),
                Example::new(
                    json!({ "module": "project", "language": "zh-CN" }),
                    "check the project's Chinese",
                ),
            ],
            ..CapabilityDesc::new("i18n.check", Effects::ReadOnly)
        },
        check,
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "List missing translations".into(),
            summary: "Messages a language lacks or translated from older English, with the \
                      English, its description, the source to write and the table to write it to."
                .into(),
            description: "To translate, write each entry into `write_to` under its `id`, with \
                          the text fields `english` has and `source` as given; the running game \
                          reads a saved table again. A stale entry also has its `translation` \
                          now."
                .into(),
            keywords: vec![
                "translate".into(),
                "translation".into(),
                "untranslated".into(),
                "stale".into(),
            ],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "language": string("The language to translate into, a BCP 47 tag (`zh-CN`)."),
                    "module": string("Only this module's messages (`project` for the project's)."),
                    "stale": { "type": "boolean", "description": "List only stale translations." },
                },
                "required": ["language"]
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "language": "zh-CN" }), "what Chinese lacks"),
                Example::new(
                    json!({ "language": "zh-CN", "stale": true }),
                    "Chinese made from old English",
                ),
            ],
            ..CapabilityDesc::new("i18n.missing.list", Effects::ReadOnly)
        },
        missing,
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Set language".into(),
            summary: "Switches the game's language at once, so the next frame draws it; returns \
                      the listed language the tag reached."
                .into(),
            description: "Any BCP 47 form is asked for and reaches a listed language through \
                          CLDR's fallback chain (`zh-Hans` reaches `zh-CN`), else English; `en-XA` \
                          shows English accented and lengthened. A POSIX spelling (`zh_CN`) is \
                          `INVALID`, naming the form to write. Follow with `platform.screenshot` \
                          to see the result."
                .into(),
            keywords: vec![
                "language".into(),
                "locale".into(),
                "switch".into(),
                "translation".into(),
            ],
            input_schema: json!({
                "type": "object",
                "properties": {
                    "language": string("A BCP 47 tag (`zh-CN`); empty for the player's."),
                },
                "required": ["language"]
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "language": "zh-CN" }), "show Simplified Chinese"),
                Example::new(
                    json!({ "language": "en-XA" }),
                    "find text that is not in the tables",
                ),
            ],
            ..CapabilityDesc::new("i18n.language.set", Effects::Mutating)
        },
        language_set,
    )?;
    Ok(())
}
