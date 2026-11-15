//! Numbers and plural categories for a language, by ICU4X on every target.

use fixed_decimal::Decimal;
use icu_decimal::DecimalFormatter;
use icu_locale_core::Locale;
use icu_plurals::{PluralCategory, PluralRules};

use crate::Arg;

/// What formats a language's numbers and chooses its plural forms.
pub(crate) struct Format {
    plurals: PluralRules,
    decimals: DecimalFormatter,
    /// Whether the language is written right to left.
    pub rtl: bool,
}

/// Whether `language` is written right to left: Arabic, Dhivehi, Hebrew, Persian, Fula, Kurdish
/// or Urdu.
pub fn is_rtl(language: &str) -> bool {
    let primary = language.split(['-', '_']).next().unwrap_or("");
    ["ar", "dv", "he", "fa", "ff", "ku", "ur"].contains(&primary)
}

impl Format {
    /// `language`'s rules; `en-XA`'s are English's.
    pub(crate) fn new(language: &str) -> Format {
        let language = if language == "en-XA" { "en" } else { language };
        let locale = Locale::try_from_str(language).unwrap_or(Locale::UNKNOWN);
        Format {
            plurals: PluralRules::try_new_cardinal((&locale).into())
                .or_else(|_| PluralRules::try_new_cardinal(Default::default()))
                .expect("compiled plural rules have a root"),
            decimals: DecimalFormatter::try_new((&locale).into(), Default::default())
                .or_else(|_| DecimalFormatter::try_new(Default::default(), Default::default()))
                .expect("compiled decimal data has a root"),
            rtl: is_rtl(language),
        }
    }

    /// The index in `table::FORMS` of the category of `count`, as it is written.
    pub(crate) fn category(&self, count: &Decimal) -> usize {
        index(self.plurals.category_for(count))
    }

    /// The [`crate::table::FORMS`] indices of the categories the language selects.
    pub(crate) fn categories(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.plurals.categories().map(index).collect();
        out.sort();
        out
    }

    /// A number argument written for the language; a float that is not finite as JavaScript
    /// writes it.
    pub(crate) fn number(&self, arg: &Arg) -> String {
        match (arg, decimal(arg)) {
            (_, Some(d)) => self.decimals.format_to_string(&d),
            (Arg::Number(f), None) if f.is_nan() => "NaN".into(),
            (Arg::Number(f), None) if *f > 0.0 => "Infinity".into(),
            _ => "-Infinity".into(),
        }
    }
}

/// The characters `language` is drawn with that no table's text holds: those its numbers are
/// written with (every digit, the sign and the grouping and decimal separators) and, for
/// `en-XA`, those the pseudo-locale writes English in. A cook keeps them in the fonts it cuts.
pub fn drawn_characters(language: &str) -> String {
    let mut out = Format::new(language).number(&Arg::Number(-1234567890.5));
    if language == "en-XA" {
        out.push_str(crate::pseudo::WRITTEN);
    }
    out
}

/// The [`crate::table::FORMS`] index of `c`.
fn index(c: PluralCategory) -> usize {
    match c {
        PluralCategory::Zero => 0,
        PluralCategory::One => 1,
        PluralCategory::Two => 2,
        PluralCategory::Few => 3,
        PluralCategory::Many => 4,
        _ => 5,
    }
}

/// The number an argument writes, with its fraction digits: an integer, a finite float's
/// shortest round-trip digits, or a string that is a number. `None` for anything else.
pub(crate) fn decimal(arg: &Arg) -> Option<Decimal> {
    match arg {
        Arg::Int(i) => Some(Decimal::from(*i)),
        Arg::Number(f) if f.is_finite() => Decimal::try_from_str(&format!("{f}")).ok(),
        Arg::Str(s) => Decimal::try_from_str(s).ok(),
        _ => None,
    }
}
