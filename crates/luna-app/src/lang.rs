//! Language tags: BCP 47, parsed by ICU4X, and CLDR's fallback chain, which ends in English.
//! Engine docs and a game's string tables resolve a language the same way.

use icu_locale_core::{DataLocale, Locale};
use icu_locale_fallback::{LocaleFallbackConfig, LocaleFallbacker};

/// A tag that is not BCP 47; the message names the tag to write when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LangError(pub String);

impl std::fmt::Display for LangError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LangError {}

/// The tag in its canonical BCP 47 spelling (`zh-hans` is `zh-Hans`). A POSIX spelling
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
        "\"{tag}\" is not a BCP 47 language tag; write one such as en or zh-Hans"
    ))
}

/// How a file name or a package's `docs` list spells a language: the canonical BCP 47 tag,
/// Chinese with its script (`zh-Hans`, `zh-Hant`), so `zh-hans`, `zh-CN` and `zh_CN` are
/// written `zh-Hans`. A tag that does not parse, with `-` for `_`, is refused.
pub fn spelling(tag: &str) -> Result<String, LangError> {
    let tag = parse(&tag.replace('_', "-"))?;
    if tag == "zh" || tag.starts_with("zh-") {
        let scripts = chain(&tag, &["zh-Hans", "zh-Hant"])?;
        return Ok(scripts.into_iter().next().unwrap_or(tag));
    }
    Ok(tag)
}

/// The languages of `languages` that `tag`'s CLDR fallback chain reaches, in chain order:
/// `zh-CN`, `zh-SG` and `zh` reach `zh-Hans`; `zh-TW` reaches `zh-Hant`, never `zh-Hans`.
/// Languages are compared in the form the fallbacker normalizes to, which drops a default
/// script. English is in it only when the chain reaches it (`en-GB` does, `fr` does not).
pub fn chain<S: AsRef<str>>(tag: &str, languages: &[S]) -> Result<Vec<String>, LangError> {
    let fallbacker = LocaleFallbacker::new().for_config(LocaleFallbackConfig::default());
    let normal = |l: &Locale| fallbacker.fallback_for(DataLocale::from(l)).take();
    let listed: Vec<(DataLocale, &str)> = (languages.iter().map(AsRef::as_ref))
        .filter_map(|l| Some((normal(&Locale::try_from_str(l).ok()?), l)))
        .collect();
    let locale = Locale::try_from_str(&parse(tag)?).map_err(|_| not_a_tag(tag))?;
    let mut out: Vec<String> = Vec::new();
    let mut it = fallbacker.fallback_for(DataLocale::from(&locale));
    while !it.get().is_unknown() {
        for (l, name) in &listed {
            if l == it.get() && !out.iter().any(|o| o == name) {
                out.push(name.to_string());
            }
        }
        it.step();
    }
    Ok(out)
}

/// The first of `languages` on `tag`'s fallback chain, else English.
pub fn resolve<S: AsRef<str>>(tag: &str, languages: &[S]) -> Result<String, LangError> {
    Ok(chain(tag, languages)?
        .into_iter()
        .next()
        .unwrap_or_else(|| "en".to_string()))
}
