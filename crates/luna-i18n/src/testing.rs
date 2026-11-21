//! For tests: the system's languages replaced, and the checks every module with tables runs.

use std::cell::RefCell;

use crate::format::Format;
use crate::message::{Token, scan};
use crate::table::{self, FORMS, File, Msg};

thread_local! {
    static SYSTEM: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Makes `tags` the system's languages, in preference order, for code on this thread.
pub fn set_system_languages(tags: &[&str]) {
    SYSTEM.with(|s| *s.borrow_mut() = Some(tags.iter().map(|t| t.to_string()).collect()));
}

/// A number argument as a message in `language` writes it.
pub fn number(language: &str, arg: &crate::Arg) -> String {
    Format::new(language).number(arg)
}

/// The player's languages in preference order: the system's, or the browser's.
pub(crate) fn system_languages() -> Vec<String> {
    SYSTEM
        .with(|s| s.borrow().clone())
        .unwrap_or_else(|| sys_locale::get_locales().collect())
}

/// What translations are behind their English, per module and language. Never a failure: an
/// English change makes translations stale without breaking anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringsReport {
    pub languages: Vec<LanguageReport>,
}

/// One module's (or the project's) translations into one language.
#[derive(Clone, Debug, PartialEq)]
pub struct LanguageReport {
    /// The module, or `project`.
    pub module: String,
    pub language: String,
    /// English messages the language lacks.
    pub missing: Vec<Behind>,
    /// Translations whose `source` is not their English's hash, or that have none.
    pub stale: Vec<Behind>,
}

/// A message to translate: its id and the `source` its translation writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Behind {
    pub id: String,
    pub source: String,
}

/// The report of the tables loaded in `registry`.
pub fn report(registry: &luna_ecs::Registry) -> StringsReport {
    let mut out = StringsReport::default();
    crate::module::each_source(registry, |owner, files| {
        out.languages.extend(behind(owner, files));
    });
    out
}

/// Per language other than English, the messages of `files` behind their English.
pub(crate) fn behind(owner: &str, files: &[File]) -> Vec<LanguageReport> {
    let english: Vec<&Msg> = messages(files, "en");
    let mut languages: Vec<&str> = files.iter().map(|f| f.language.as_str()).collect();
    languages.sort();
    languages.dedup();
    let source = |m: &Msg| Behind {
        id: m.id.clone(),
        source: format!("{:016x}", m.view),
    };
    let mut out = Vec::new();
    for language in languages.into_iter().filter(|l| *l != "en") {
        let translated = messages(files, language);
        let find = |id: &str| translated.iter().find(|t| t.id == id);
        out.push(LanguageReport {
            module: owner.to_string(),
            language: language.to_string(),
            missing: english
                .iter()
                .filter(|e| find(&e.id).is_none())
                .map(|e| source(e))
                .collect(),
            stale: english
                .iter()
                .filter(|e| find(&e.id).is_some_and(|t| t.source != Some(e.view)))
                .map(|e| source(e))
                .collect(),
        });
    }
    out
}

/// The messages of `files` in `language`, each id once.
pub(crate) fn messages<'a>(files: &'a [File], language: &str) -> Vec<&'a Msg> {
    let mut out: Vec<&Msg> = Vec::new();
    for f in files.iter().filter(|f| f.language == language) {
        for m in &f.messages {
            if !out.iter().any(|o| o.id == m.id) {
                out.push(m);
            }
        }
    }
    out
}

/// Checks the string tables in `dir` (`strings/`) of a module whose ids start with `prefix`
/// (`ui.`), or of a project (empty): every rule a table and its translations keep. Missing and
/// stale translations are reported, not failures.
pub fn check_strings(
    dir: impl AsRef<std::path::Path>,
    prefix: &str,
) -> Result<StringsReport, Vec<String>> {
    let dir = dir.as_ref();
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| vec![format!("{}: {e}", dir.display())])?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| table::language_of(&p.to_string_lossy()).is_some())
        .collect();
    paths.sort();
    let module = match prefix {
        "" => "project",
        p => p.trim_end_matches('.'),
    };
    let owner = table::Owner {
        name: "this module",
        prefix,
    };
    let mut read = Vec::new();
    for path in &paths {
        let name = path.display().to_string();
        let bytes = std::fs::read(path).map_err(|e| vec![format!("{name}: {e}")])?;
        read.push(table::read(&name, &bytes, name.ends_with(".json"), owner));
    }
    let files: Vec<File> = read.iter().filter_map(|(f, _)| f.clone()).collect();
    let english = messages(&files, "en");
    let mut problems = Vec::new();
    for (file, read_problems) in read {
        problems.extend(read_problems);
        if let Some(f) = file {
            problems.extend(check_file(&f, &english));
        }
    }
    match problems.is_empty() {
        true => Ok(StringsReport {
            languages: behind(module, &files),
        }),
        false => Err(problems),
    }
}

/// Checks the `[assets]` of every table loaded in `registry` against its project: a pair in
/// English, a reference that names no asset, an asset that is no import, and two imports by
/// different importers, each at its `path:line:col`.
pub fn check_remaps(registry: &luna_ecs::Registry) -> Vec<String> {
    let mut all = Vec::new();
    crate::module::each_source(registry, |_, files| all.extend(files.iter().cloned()));
    crate::remap::check(registry, &all.iter().collect::<Vec<_>>())
}

/// The placeholders and tags of a message, each as often as the form that holds it most.
fn marks(m: &Msg) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in m.text.iter().chain(m.plural.iter().flatten()) {
        let mut these: Vec<String> = Vec::new();
        for token in scan(&t.raw).unwrap_or_default() {
            if let Token::Placeholder(s, _) | Token::Tag(s) = token {
                these.push(s.to_string());
            }
        }
        for mark in &these {
            let (have, want) = (count(&out, mark), count(&these, mark));
            out.extend(std::iter::repeat_n(mark.clone(), want.saturating_sub(have)));
        }
    }
    out.sort();
    out
}

fn count(marks: &[String], mark: &str) -> usize {
    marks.iter().filter(|m| *m == mark).count()
}

/// What `marks` holds more often than `other`, each once.
fn more(marks: &[String], other: &[String]) -> Vec<String> {
    let mut out: Vec<String> = marks
        .iter()
        .filter(|m| count(marks, m) > count(other, m))
        .cloned()
        .collect();
    out.dedup();
    out
}

/// The problems of table `f` against the English messages.
pub(crate) fn check_file(f: &File, english: &[&Msg]) -> Vec<String> {
    let lang = f.language.as_str();
    let rules = Format::new(lang);
    let selects = rules.categories();
    let names = |forms: &[usize]| {
        let names: Vec<&str> = forms.iter().map(|&i| FORMS[i]).collect();
        names.join(", ")
    };
    let mut out = Vec::new();
    if lang == "en" {
        out.extend(f.assets.iter().map(|r| crate::remap::english(&f.path, r)));
    }
    for m in &f.messages {
        let mut problem = |why: String| out.push(table::located(&f.path, m.at, why));
        let id = &m.id;
        let forms: Vec<usize> = (0..6).filter(|&i| m.plural[i].is_some()).collect();
        if !forms.is_empty() {
            if m.plural[5].is_none() {
                problem(format!(
                    "{id}: a plural message needs other, the form for every other count"
                ));
            } else if let Some(&extra) = forms.iter().find(|i| !selects.contains(i)) {
                let only = if selects.len() == 1 { "only " } else { "" };
                problem(format!(
                    "{id}: {lang} selects {only}{}; remove {}",
                    names(&selects),
                    FORMS[extra]
                ));
            } else if let Some(&lacks) = selects.iter().find(|i| !forms.contains(i)) {
                problem(format!(
                    "{id}: {lang} selects {}; add {}",
                    names(&selects),
                    FORMS[lacks]
                ));
            }
        }
        if lang == "en" {
            if m.source_text.is_some() {
                problem(format!(
                    "{id}: source is a translation's; remove it from English"
                ));
            }
            continue;
        }
        let Some(e) = english.iter().find(|e| e.id == m.id) else {
            let ids: Vec<&String> = english.iter().map(|e| &e.id).collect();
            match crate::module::nearest(id, ids.into_iter()) {
                Some(n) => problem(format!("English has no {id}; nearest: {n}")),
                None => problem(format!("English has no {id}")),
            }
            continue;
        };
        let hash = format!("{:016x}", e.view);
        if m.description.is_some() {
            problem(format!(
                "{id}: description is English's; remove it from the translation"
            ));
        }
        match &m.source_text {
            None => problem(format!(
                "{id}: source is missing; the English hashes to \"{hash}\""
            )),
            Some(s) if m.source.is_none() => problem(format!(
                "{id}: source \"{s}\" is not 16 lower-case hex digits; the English hashes to \"{hash}\""
            )),
            _ => {}
        }
        let english_forms: Vec<usize> = (0..6).filter(|&i| e.plural[i].is_some()).collect();
        if e.text.is_some() && m.text.is_none() {
            problem(format!(
                "{id}: English has text; write text, not plural forms"
            ));
            continue;
        }
        if e.text.is_none() && m.text.is_some() {
            problem(format!(
                "{id}: English has the plural forms {}; write the forms {lang} selects: {}",
                names(&english_forms),
                names(&selects)
            ));
            continue;
        }
        if m.source != Some(e.view) {
            continue;
        }
        let (have, want) = (marks(m), marks(e));
        for lacks in more(&want, &have) {
            problem(format!("{id} lacks {lacks}, which English has"));
        }
        for extra in more(&have, &want) {
            problem(format!("{id} has {extra}, which English lacks"));
        }
    }
    out
}
