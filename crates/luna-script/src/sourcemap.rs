//! Version 3 source maps, as the tools that write a module's JavaScript leave them: read, and
//! looked up from a position of the JavaScript to the author's file and position.

use luna_js::syntax::Budget;
use serde_json::Value;

/// A segment of the generated file: its `(line, column)` and the `(source, line, column)` it
/// comes from, all from 0; a segment that maps to nothing has none.
type Token = (u32, u32, Option<(u32, u32, u32)>);

/// A source map: where each segment of the generated file comes from.
#[derive(Clone, Debug)]
pub(crate) struct SourceMap {
    sources: Vec<String>,
    root: Option<String>,
    /// In the order of the generated file.
    tokens: Vec<Token>,
}

/// The base64 digit `c`'s value.
fn digit(c: u8) -> Option<u32> {
    Some(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    } as u32)
}

/// The numbers of one segment of `mappings`, base64 VLQ.
fn vlq(segment: &[u8]) -> Option<Vec<i64>> {
    let mut out = Vec::new();
    let (mut value, mut shift) = (0i64, 0);
    for &c in segment {
        let d = i64::from(digit(c)?);
        value += (d & 31) << shift;
        if d & 32 != 0 {
            shift += 5;
            if shift > 60 {
                return None;
            }
            continue;
        }
        out.push(if value & 1 != 0 {
            -(value >> 1)
        } else {
            value >> 1
        });
        (value, shift) = (0, 0);
    }
    (shift == 0).then_some(out)
}

/// Why a map is not read: what reading it takes is past what the module may take.
const TOO_LARGE: &str = "it takes more memory than the module may have";

impl SourceMap {
    /// Reads a map from its JSON, with what that takes from `budget`: the JSON's values, about
    /// its text's size, and the segments, as their list's capacity grows. An index map
    /// (`sections`) is refused.
    pub(crate) fn from_json(json: &str, budget: &mut dyn Budget) -> Result<SourceMap, String> {
        budget.take(json.len()).map_err(|_| TOO_LARGE)?;
        let map: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if map.get("sections").is_some() {
            return Err("an index map (`sections`) is not read".into());
        }
        if map["version"] != 3 {
            return Err("it is not a version 3 source map".into());
        }
        let strings = |key: &str| -> Vec<String> {
            let list = map[key].as_array().into_iter().flatten();
            list.map(|s| s.as_str().unwrap_or_default().to_string())
                .collect()
        };
        let sources = strings("sources");
        let mappings = map["mappings"].as_str().ok_or("it has no `mappings`")?;
        let mut tokens = Vec::new();
        let (mut source, mut src_line, mut src_col) = (0i64, 0i64, 0i64);
        for (line, text) in mappings.split(';').enumerate() {
            let mut col = 0i64;
            for segment in text.split(',').filter(|s| !s.is_empty()) {
                let n = vlq(segment.as_bytes()).ok_or("its `mappings` are not base64 VLQ")?;
                col += n[0];
                let from = match n[..] {
                    [_] => None,
                    [_, s, l, c, ..] => {
                        (source, src_line, src_col) = (source + s, src_line + l, src_col + c);
                        let ok = source >= 0 && (source as usize) < sources.len();
                        let ok = ok && src_line >= 0 && src_col >= 0;
                        Some(ok.then_some((source as u32, src_line as u32, src_col as u32)))
                            .ok_or("a segment names a source it does not have")?
                    }
                    _ => return Err("a segment of its `mappings` has 2 or 3 fields".into()),
                };
                if col < 0 {
                    return Err("a segment's column is negative".into());
                }
                if tokens.len() == tokens.capacity() {
                    let more = tokens.capacity().max(64);
                    let bytes = more.saturating_mul(std::mem::size_of::<Token>());
                    budget.take(bytes).map_err(|_| TOO_LARGE)?;
                    tokens.reserve_exact(more);
                }
                tokens.push((line as u32, col as u32, from));
            }
        }
        tokens.sort_by_key(|t| (t.0, t.1));
        Ok(SourceMap {
            sources,
            root: map["sourceRoot"].as_str().map(str::to_string),
            tokens,
        })
    }

    /// The source, line and column (all lines and columns from 0) of the last segment at or
    /// before `line`, `col` on that line; the source with the map's `sourceRoot` before it.
    pub(crate) fn lookup(&self, line: u32, col: u32) -> Option<(String, u32, u32)> {
        let after = self.tokens.partition_point(|t| (t.0, t.1) <= (line, col));
        let &(at, _, from) = self.tokens.get(after.checked_sub(1)?)?;
        let (source, src_line, src_col) = from?;
        if at != line {
            return None;
        }
        let source = &self.sources[source as usize];
        // The root goes before the source as it is: `webpack:///` keeps its slashes.
        let source = match &self.root {
            Some(root) if root.is_empty() || root.ends_with('/') => format!("{root}{source}"),
            Some(root) => format!("{root}/{source}"),
            None => source.clone(),
        };
        Some((source, src_line, src_col))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` as base64 VLQ.
    fn encode(n: i64) -> String {
        const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut v = if n < 0 { (-n << 1) | 1 } else { n << 1 };
        let mut out = String::new();
        loop {
            let mut d = v & 31;
            v >>= 5;
            if v > 0 {
                d |= 32;
            }
            out.push(DIGITS[d as usize] as char);
            if v == 0 {
                return out;
            }
        }
    }

    #[test]
    fn vlq_numbers_round_trip() {
        for n in [
            0,
            1,
            -1,
            15,
            16,
            -16,
            31,
            32,
            1023,
            -1024,
            1 << 30,
            -(1 << 40),
        ] {
            assert_eq!(vlq(encode(n).as_bytes()), Some(vec![n]), "{n}");
        }
        assert_eq!(vlq(b"AAgBC"), Some(vec![0, 0, 16, 1]));
        assert_eq!(vlq(b"g"), None, "a digit that continues past the end");
    }

    #[test]
    fn a_lookup_finds_the_last_segment_at_or_before_the_position_on_its_line() {
        // Line 0: column 0 from a.ts 0:0, column 6 from a.ts 1:2; line 1: column 4 from 2:0.
        let json = r#"{"version":3,"sources":["a.ts"],"names":[],"mappings":"AAAA,MACE;IACF"}"#;
        let map = SourceMap::from_json(json, &mut luna_js::syntax::Unbounded).unwrap();
        assert_eq!(map.lookup(0, 3), Some(("a.ts".into(), 0, 0)));
        assert_eq!(map.lookup(0, 9), Some(("a.ts".into(), 1, 2)));
        assert_eq!(map.lookup(1, 4), Some(("a.ts".into(), 2, 0)));
        assert_eq!(
            map.lookup(1, 3),
            None,
            "the segment before is on another line"
        );
    }

    #[test]
    fn the_source_root_goes_before_each_source() {
        let map = |root: &str| {
            let json = format!(
                r#"{{"version":3,"sourceRoot":"{root}","sources":["a.ts"],"mappings":"AAAA"}}"#
            );
            SourceMap::from_json(&json, &mut luna_js::syntax::Unbounded)
                .unwrap()
                .lookup(0, 0)
                .unwrap()
                .0
        };
        assert_eq!(map("src"), "src/a.ts");
        assert_eq!(map("src/"), "src/a.ts");
        assert_eq!(map("webpack:///"), "webpack:///a.ts");
        assert_eq!(map(""), "a.ts");
    }

    #[test]
    fn a_map_with_sources_content_reads_and_an_index_map_does_not() {
        let json =
            r#"{"version":3,"sources":["a.ts"],"sourcesContent":["let a = 1;"],"mappings":"AAAA"}"#;
        assert!(SourceMap::from_json(json, &mut luna_js::syntax::Unbounded).is_ok());
        let index = r#"{"version":3,"sections":[]}"#;
        let err = SourceMap::from_json(index, &mut luna_js::syntax::Unbounded).unwrap_err();
        assert!(err.contains("sections"), "{err}");
    }
}
