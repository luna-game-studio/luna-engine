//! The pseudo-locale `en-XA`: English accented, lengthened and bracketed, so text that overflows,
//! text no table holds and text built outside the tables show without a translation.

use crate::message::{Template, Token, scan};
use crate::table::Msg;

const PLAIN: &str = "acdeghijklnorstuwyzACDEGHIJKLNORSTUWYZ";
const ACCENTED: &str = "àçďéĝĥíĵķļñöŕšţüŵýžÀÇĎÉĜĤÍĴĶĻÑÖŔŠŢÜŴÝŽ";
/// Every character `en-XA` adds to English text.
pub(crate) const WRITTEN: &str = "àçďéĝĥíĵķļñöŕšţüŵýžÀÇĎÉĜĤÍĴĶĻÑÖŔŠŢÜŴÝŽ«»~";

/// `text` in `en-XA`: letters accented, placeholders, braces and tags kept, `~` added for 40% of
/// the other characters (rounded up), all inside `«…»`.
fn text(text: &str) -> String {
    let mut out = String::from("«");
    let mut n = 0usize;
    for t in scan(text).unwrap_or_default() {
        match t {
            Token::Char(c) => {
                n += 1;
                let at = PLAIN.chars().position(|p| p == c);
                out.push(at.and_then(|i| ACCENTED.chars().nth(i)).unwrap_or(c));
            }
            Token::Brace(s) | Token::Placeholder(s, _) | Token::Tag(s) => out.push_str(s),
        }
    }
    out.extend(std::iter::repeat_n('~', (2 * n).div_ceil(5)));
    out.push('»');
    out
}

/// English message `m` in `en-XA`.
pub(crate) fn message(m: &Msg) -> Msg {
    let pseudo = |t: &Option<Template>| {
        let t = t.as_ref()?;
        Template::parse(&text(&t.raw)).ok()
    };
    Msg {
        text: pseudo(&m.text),
        plural: m.plural.each_ref().map(pseudo),
        ..m.clone()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_characters_written_are_the_accented_letters_the_brackets_and_the_filler() {
        assert_eq!(super::WRITTEN, format!("{}«»~", super::ACCENTED));
        assert!(
            super::text("Go")
                .chars()
                .all(|c| super::WRITTEN.contains(c))
        );
    }
}
