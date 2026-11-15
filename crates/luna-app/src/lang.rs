//! Language tags: BCP 47, parsed by ICU4X; how a file or a list names a language; and which
//! listed language a tag reaches, through CLDR's fallback chain and likely subtags, else English.
//! Engine docs and a game's string tables resolve a language the same way.

use icu_locale_core::{DataLocale, Locale};
use icu_locale_fallback::{LocaleFallbackConfig, LocaleFallbackPriority, LocaleFallbacker};

/// A tag that is not BCP 47; the message names the tag to write when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangError(pub String);

impl std::fmt::Display for LangError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LangError {}

/// The tag in its canonical BCP 47 spelling (`zh-cn` is `zh-CN`). A POSIX spelling
/// (`zh_CN`, `en_US.UTF-8`) or a tag that does not parse is refused.
pub fn parse(tag: &str) -> Result<String, LangError> {
    if tag.contains(['_', '.', '@']) {
        let bcp47 = tag.split(['.', '@']).next().unwrap_or("").replace('_', "-");
        return Err(match Locale::try_from_str(&bcp47) {
            Ok(l) => LangError(format!("write the language as a BCP 47 tag: {l}")),
            Err(_) => not_a_tag(tag),
        });
    }
    Locale::try_from_str(tag)
        .map(|l| l.to_string())
        .map_err(|_| not_a_tag(tag))
}

fn not_a_tag(tag: &str) -> LangError {
    LangError(format!(
        "\"{tag}\" is not a BCP 47 language tag; write one such as en or zh-CN"
    ))
}

/// How a file name, a package's `docs` list or a project's `languages` and `[fonts]` keys spell a
/// language: the canonical BCP 47 tag, Chinese by its region, so `zh`, `zh-Hans`, `zh-hans`,
/// `zh_CN` and `zh-Hans-CN` are written `zh-CN`, and `zh-Hant` is written `zh-TW`. Another region
/// is a language of its own (`zh-HK`, `zh-SG`), and a script its region does not imply is kept
/// (`zh-Hans-HK`). A tag that does not parse, with `-` for `_`, is refused.
pub fn spelling(tag: &str) -> Result<String, LangError> {
    let tag = parse(&tag.replace('_', "-"))?;
    if tag == "zh" || tag.starts_with("zh-") {
        let named = likely(&Locale::try_from_str(&tag).map_err(|_| not_a_tag(&tag))?);
        if named.script.is_none() {
            return Ok(named.to_string());
        }
    }
    Ok(tag)
}

/// The languages of `languages` that `tag` reaches, best first. First those on its CLDR fallback
/// chain, in chain order (`en-GB` reaches `en`, `fr` does not, so English is in it only when the
/// chain reaches it); then those of its language and script after likely subtags, its likely
/// region first: `zh`, `zh-Hans`, `zh-SG` and `zh-Hans-CN` reach `zh-CN`; `zh-TW`, `zh-HK` and
/// `zh-Hant` reach `zh-TW`, never `zh-CN`.
pub fn chain<S: AsRef<str>>(tag: &str, languages: &[S]) -> Result<Vec<String>, LangError> {
    let reach = |l: &Locale| (steps(l), likely(l).region);
    let locale = Locale::try_from_str(&parse(tag)?).map_err(|_| not_a_tag(tag))?;
    let (asked, region) = reach(&locale);
    let listed: Vec<_> = (languages.iter().map(AsRef::as_ref))
        .filter_map(|l| Some((reach(&Locale::try_from_str(l).ok()?), l)))
        .collect();
    let on_chain = (asked.iter())
        .flat_map(|step| (listed.iter()).filter(move |((s, _), _)| s.first() == Some(step)));
    // The language and script are the first step without a region.
    let script = |s: &[DataLocale]| s.iter().find(|d| d.region.is_none()).copied();
    let mut same: Vec<_> = (listed.iter())
        .filter(|((s, _), _)| script(&asked).is_some() && script(s) == script(&asked))
        .collect();
    same.sort_by_key(|((_, r), _)| *r != region);
    let mut out: Vec<String> = Vec::new();
    for (_, name) in on_chain.chain(same) {
        if !out.iter().any(|o| o == name) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// The first of `languages` that `tag` reaches, else English.
pub fn resolve<S: AsRef<str>>(tag: &str, languages: &[S]) -> Result<String, LangError> {
    Ok(chain(tag, languages)?
        .into_iter()
        .next()
        .unwrap_or_else(|| "en".to_string()))
}

/// `locale` with the region likely subtags give it, its script written only where the region
/// does not imply it: `zh` is `zh-CN`, `zh-Hant` is `zh-TW`, `zh-Hans-HK` stays.
fn likely(locale: &Locale) -> DataLocale {
    let mut config = LocaleFallbackConfig::default();
    config.priority = LocaleFallbackPriority::Region;
    let fallbacker = LocaleFallbacker::new().for_config(config);
    fallbacker.fallback_for(locale.into()).take()
}

/// `locale`'s CLDR fallback chain, from its normal form to its language, without the root.
/// The normal form drops a script the rest implies (`zh-Hans-CN` is `zh-CN`).
fn steps(locale: &Locale) -> Vec<DataLocale> {
    let fallbacker = LocaleFallbacker::new().for_config(LocaleFallbackConfig::default());
    let mut it = fallbacker.fallback_for(locale.into());
    let mut out = Vec::new();
    while !it.get().is_unknown() {
        out.push(*it.get());
        it.step();
    }
    out
}
