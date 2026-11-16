//! Writes `src/unicode/tables.rs` and `src/unicode/tables.toml` from the Unicode Character
//! Database, the way QuickJS's `unicode_gen` writes its tables: one version of Unicode for the
//! whole engine, generated once and checked in.
//!
//!     cargo run -p luna-js --example unicode_gen [-- <directory of the database's files>]
//!
//! The directory defaults to `$HOME/.cache/luna/unicode/<version>`, where the files of
//! `https://www.unicode.org/Public/<version>/ucd/` are kept (`emoji/emoji-data.txt` beside
//! the others), with the emoji sequence files of `https://www.unicode.org/Public/<version>/emoji/`.

use std::collections::BTreeMap;
use std::fmt::{Display, Write as _};
use std::path::{Path, PathBuf};

/// The version of Unicode the tables are generated from.
pub const VERSION: &str = "17.0.0";

/// The files the tables are generated from.
pub const INPUTS: [&str; 13] = [
    "CaseFolding.txt",
    "CompositionExclusions.txt",
    "DerivedCoreProperties.txt",
    "DerivedNormalizationProps.txt",
    "PropList.txt",
    "PropertyValueAliases.txt",
    "ScriptExtensions.txt",
    "Scripts.txt",
    "SpecialCasing.txt",
    "UnicodeData.txt",
    "emoji-data.txt",
    "emoji-sequences.txt",
    "emoji-zwj-sequences.txt",
];

/// The files the tests of the tables read.
pub const TEST_INPUTS: [&str; 1] = ["NormalizationTest.txt"];

/// The general categories in the order of their numbers in the tables.
const CATEGORIES: [&str; 30] = [
    "Cn", "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No", "Sm", "Sc", "Sk", "So",
    "Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po", "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co",
];

/// The binary properties a regular expression can name that have a table, each with its
/// other name if it has one. `ASCII`, `Any` and `Assigned` need no table.
const PROPERTIES: [(&str, &str); 50] = [
    ("ASCII_Hex_Digit", "AHex"),
    ("Alphabetic", "Alpha"),
    ("Bidi_Control", "Bidi_C"),
    ("Bidi_Mirrored", "Bidi_M"),
    ("Case_Ignorable", "CI"),
    ("Cased", ""),
    ("Changes_When_Casefolded", "CWCF"),
    ("Changes_When_Casemapped", "CWCM"),
    ("Changes_When_Lowercased", "CWL"),
    ("Changes_When_NFKC_Casefolded", "CWKCF"),
    ("Changes_When_Titlecased", "CWT"),
    ("Changes_When_Uppercased", "CWU"),
    ("Dash", ""),
    ("Default_Ignorable_Code_Point", "DI"),
    ("Deprecated", "Dep"),
    ("Diacritic", "Dia"),
    ("Emoji", ""),
    ("Emoji_Component", "EComp"),
    ("Emoji_Modifier", "EMod"),
    ("Emoji_Modifier_Base", "EBase"),
    ("Emoji_Presentation", "EPres"),
    ("Extended_Pictographic", "ExtPict"),
    ("Extender", "Ext"),
    ("Grapheme_Base", "Gr_Base"),
    ("Grapheme_Extend", "Gr_Ext"),
    ("Hex_Digit", "Hex"),
    ("IDS_Binary_Operator", "IDSB"),
    ("IDS_Trinary_Operator", "IDST"),
    ("ID_Continue", "IDC"),
    ("ID_Start", "IDS"),
    ("Ideographic", "Ideo"),
    ("Join_Control", "Join_C"),
    ("Logical_Order_Exception", "LOE"),
    ("Lowercase", "Lower"),
    ("Math", ""),
    ("Noncharacter_Code_Point", "NChar"),
    ("Pattern_Syntax", "Pat_Syn"),
    ("Pattern_White_Space", "Pat_WS"),
    ("Quotation_Mark", "QMark"),
    ("Radical", ""),
    ("Regional_Indicator", "RI"),
    ("Sentence_Terminal", "STerm"),
    ("Soft_Dotted", "SD"),
    ("Terminal_Punctuation", "Term"),
    ("Unified_Ideograph", "UIdeo"),
    ("Uppercase", "Upper"),
    ("Variation_Selector", "VS"),
    ("White_Space", "space"),
    ("XID_Continue", "XIDC"),
    ("XID_Start", "XIDS"),
];

/// The properties of strings, each listed by type in one of the emoji sequence files. The
/// seventh, `RGI_Emoji`, is all of them together and has no table.
const STRING_PROPERTIES: [&str; 6] = [
    "Basic_Emoji",
    "Emoji_Keycap_Sequence",
    "RGI_Emoji_Flag_Sequence",
    "RGI_Emoji_Modifier_Sequence",
    "RGI_Emoji_Tag_Sequence",
    "RGI_Emoji_ZWJ_Sequence",
];

/// The properties the engine itself looks up, which get a named index.
const NAMED: [&str; 4] = ["Case_Ignorable", "Cased", "ID_Continue", "ID_Start"];

const LAST: u32 = 0x10FFFF;
const COUNT: usize = LAST as usize + 1;

/// The two generated files.
pub struct Output {
    pub tables_rs: String,
    pub tables_toml: String,
}

/// Where the database's files are kept when no directory is given.
pub fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME").expect("HOME is set");
    Path::new(&home).join(".cache/luna/unicode").join(VERSION)
}

/// Generates both files from the database's files in `dir`.
pub fn generate(dir: &Path) -> Output {
    let read = |name: &str| {
        let path = dir.join(name);
        std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let mut tables_toml = format!(
        "# Written with tables.rs by `cargo run -p luna-js --example unicode_gen`.\n\
         unicode = \"{VERSION}\"\n"
    );
    let mut texts = BTreeMap::new();
    for (section, names) in [("inputs", &INPUTS[..]), ("test_inputs", &TEST_INPUTS[..])] {
        write!(tables_toml, "\n[{section}]\n").unwrap();
        for name in names {
            let bytes = read(name);
            writeln!(tables_toml, "\"{name}\" = \"sha256:{}\"", sha256(&bytes)).unwrap();
            texts.insert(
                *name,
                String::from_utf8(bytes).expect("the database is UTF-8"),
            );
        }
    }
    let header = format!("# DerivedCoreProperties-{VERSION}.txt");
    assert!(
        texts["DerivedCoreProperties.txt"].starts_with(&header),
        "the files in {} are not Unicode {VERSION}",
        dir.display()
    );
    for name in ["emoji-sequences.txt", "emoji-zwj-sequences.txt"] {
        let major_minor = VERSION
            .rsplit_once('.')
            .map_or(VERSION, |(version, _)| version);
        assert!(
            texts[name].contains(&format!("\n# Version: {major_minor}\n")),
            "{name} in {} is not of Unicode {VERSION}",
            dir.display()
        );
    }
    let tables_rs = tables(&texts);
    Output {
        tables_rs,
        tables_toml,
    }
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .map_or_else(default_dir, PathBuf::from);
    let output = generate(&dir);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/unicode");
    std::fs::write(out.join("tables.rs"), output.tables_rs).expect("tables.rs is written");
    std::fs::write(out.join("tables.toml"), output.tables_toml).expect("tables.toml is written");
}

/// The fields of each line that has any, without comments.
fn lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter_map(|line| {
        let line = line.split('#').next().unwrap_or("").trim();
        (!line.is_empty()).then(|| line.split(';').map(str::trim).collect())
    })
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap_or_else(|_| panic!("{text:?} is not a code point"))
}

fn hexes(text: &str) -> Vec<u32> {
    text.split_whitespace().map(hex).collect()
}

/// `XXXX` or `XXXX..YYYY`.
fn range(text: &str) -> (u32, u32) {
    match text.split_once("..") {
        Some((first, last)) => (hex(first), hex(last)),
        None => (hex(text), hex(text)),
    }
}

/// Sorted ranges with none touching another.
fn merged(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (first, last) in ranges {
        match out.last_mut() {
            Some(previous) if first <= previous.1 + 1 => previous.1 = previous.1.max(last),
            _ => out.push((first, last)),
        }
    }
    out
}

/// A number in groups of seven bits, the lowest first, each but the last with its top bit
/// set.
fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value & 0x7F) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The lengths of the runs of code points outside and inside a set, in turn, from U+0000 and
/// starting with a run outside.
fn set_runs(ranges: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut next = 0;
    for &(first, last) in ranges {
        varint(&mut out, first - next);
        varint(&mut out, last - first + 1);
        next = last + 1;
    }
    out
}

/// The runs of code points with one value, from U+0000 to U+10FFFF: each a length and what
/// `value` writes for it.
fn value_runs<T: PartialEq>(values: &[T], mut value: impl FnMut(&mut Vec<u8>, &T)) -> Vec<u8> {
    let mut out = Vec::new();
    let mut start = 0;
    for index in 1..=values.len() {
        if index == values.len() || values[index] != values[start] {
            varint(&mut out, (index - start) as u32);
            value(&mut out, &values[start]);
            start = index;
        }
    }
    out
}

/// A case mapping as runs of code points that map by one difference, every code point of a
/// run or every second one. Two words a run: the first code point in bits 0 to 20, how many
/// code points map in bits 21 to 30 and bit 31 set when they are two apart; then the
/// difference.
fn case_runs(map: &BTreeMap<u32, u32>) -> Vec<[u32; 2]> {
    let mut runs: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (&code, &mapped) in map {
        let delta = mapped.wrapping_sub(code);
        if let Some((start, count, step, run_delta)) = runs.last_mut() {
            let gap = code - (*start + (*count - 1) * *step);
            let fits = if *count == 1 { gap <= 2 } else { gap == *step };
            if *run_delta == delta && *count < 0x3FF && fits {
                *step = gap;
                *count += 1;
                continue;
            }
        }
        runs.push((code, 1, 1, delta));
    }
    let word = |(start, count, step, delta): &(u32, u32, u32, u32)| {
        [start | count << 21 | (step - 1) << 31, *delta]
    };
    runs.iter().map(word).collect()
}

/// A static array, its items wrapped at a hundred columns.
fn array<T: Display>(out: &mut String, doc: &str, name: &str, ty: &str, items: &[T]) {
    for line in doc.lines() {
        writeln!(out, "/// {line}").unwrap();
    }
    writeln!(out, "pub static {name}: [{ty}; {}] = [", items.len()).unwrap();
    let mut line = String::new();
    for item in items {
        let item = format!("{item},");
        if line.len() + item.len() + 1 > 96 {
            writeln!(out, "    {line}").unwrap();
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&item);
    }
    if !line.is_empty() {
        writeln!(out, "    {line}").unwrap();
    }
    out.push_str("];\n\n");
}

fn tables(texts: &BTreeMap<&str, String>) -> String {
    // UnicodeData.txt: category, combining class, decomposition, mirroring, simple case.
    let category_number = |name: &str| {
        let found = CATEGORIES.iter().position(|category| *category == name);
        found.unwrap_or_else(|| panic!("{name} is not a general category")) as u8
    };
    let mut category = vec![0u8; COUNT];
    let mut combining = vec![0u8; COUNT];
    let mut decompositions: BTreeMap<u32, (bool, Vec<u32>)> = BTreeMap::new();
    let mut mirrored = Vec::new();
    let mut upper = BTreeMap::new();
    let mut lower = BTreeMap::new();
    let mut first_of_range = None;
    for fields in lines(&texts["UnicodeData.txt"]) {
        let code = hex(fields[0]);
        let start = first_of_range.take().unwrap_or(code);
        if fields[1].ends_with(", First>") {
            first_of_range = Some(code);
            continue;
        }
        for code in start..=code {
            category[code as usize] = category_number(fields[2]);
            combining[code as usize] = fields[3].parse().expect("a combining class");
        }
        if fields[9] == "Y" {
            mirrored.push((start, code));
        }
        if !fields[5].is_empty() {
            let compat = fields[5].starts_with('<');
            let mapping = fields[5].rsplit('>').next().unwrap_or("");
            decompositions.insert(code, (compat, hexes(mapping)));
        }
        if !fields[12].is_empty() {
            upper.insert(code, hex(fields[12]));
        }
        if !fields[13].is_empty() {
            lower.insert(code, hex(fields[13]));
        }
    }

    // The files of binary properties.
    let mut sets: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
    for file in [
        "PropList.txt",
        "DerivedCoreProperties.txt",
        "DerivedNormalizationProps.txt",
        "emoji-data.txt",
    ] {
        for fields in lines(&texts[file]) {
            if fields.len() == 2 {
                sets.entry(fields[1]).or_default().push(range(fields[0]));
            }
        }
    }
    sets.insert("Bidi_Mirrored", mirrored);
    let sets: BTreeMap<&str, Vec<(u32, u32)>> = sets
        .into_iter()
        .map(|(name, ranges)| (name, merged(ranges)))
        .collect();
    let in_set = |name: &str, code: u32| {
        sets[name]
            .iter()
            .any(|&(first, last)| first <= code && code <= last)
    };

    // Case: the simple mappings, the unconditional special ones, and simple case folding.
    let mut fold = BTreeMap::new();
    for fields in lines(&texts["CaseFolding.txt"]) {
        if fields[1] == "C" || fields[1] == "S" {
            fold.insert(hex(fields[0]), hex(fields[2]));
        }
    }
    let mut special_lower = Vec::new();
    let mut special_upper = Vec::new();
    for fields in lines(&texts["SpecialCasing.txt"]) {
        // A fifth field with text is a condition: a language or a context, which the
        // conversions of a string handle themselves or leave out.
        if fields.get(4).is_some_and(|condition| !condition.is_empty()) {
            continue;
        }
        let code = hex(fields[0]);
        for (mapping, special) in [
            (fields[1], &mut special_lower),
            (fields[3], &mut special_upper),
        ] {
            let mapping = hexes(mapping);
            if mapping.len() > 1 {
                assert!(
                    code <= 0xFFFF && mapping.len() <= 3 && mapping.iter().all(|c| *c <= 0xFFFF)
                );
                let mut row = [code, 0, 0, 0];
                row[1..=mapping.len()].copy_from_slice(&mapping);
                special.push(row);
            }
        }
    }
    let rows = |mut special: Vec<[u32; 4]>| -> Vec<String> {
        special.sort_unstable();
        special
            .iter()
            .map(|row| format!("[{}, {}, {}, {}]", row[0], row[1], row[2], row[3]))
            .collect()
    };
    let (special_lower, special_upper) = (rows(special_lower), rows(special_upper));

    // Normalization: decompositions in a pool of UTF-16 code units, and the pairs that
    // compose as positions in the list of decompositions, in the order of the pairs.
    for fields in lines(&texts["CompositionExclusions.txt"]) {
        let code = hex(fields[0]);
        assert!(
            in_set("Full_Composition_Exclusion", code),
            "U+{code:04X} is not excluded"
        );
    }
    let mut codes = Vec::new();
    let mut offsets = vec![0u16];
    let mut pool: Vec<u16> = Vec::new();
    let mut pairs = Vec::new();
    for (index, (&code, (compat, mapping))) in decompositions.iter().enumerate() {
        codes.push(code | u32::from(*compat) << 31);
        for &mapped in mapping {
            let mapped = char::from_u32(mapped).expect("a decomposition has no surrogate");
            pool.extend(mapped.encode_utf16(&mut [0; 2]).iter());
        }
        offsets.push(u16::try_from(pool.len()).expect("the pool's offsets fit 16 bits"));
        if !compat && mapping.len() == 2 && !in_set("Full_Composition_Exclusion", code) {
            pairs.push((mapping[0], mapping[1], index as u16));
        }
    }
    pairs.sort_unstable();
    let compose: Vec<u16> = pairs.iter().map(|pair| pair.2).collect();
    let mut combining_runs = Vec::new();
    let mut start = 0;
    for index in 1..=COUNT {
        if index == COUNT || combining[index] != combining[start] {
            if combining[start] != 0 {
                combining_runs.push(format!(
                    "({start}, {}, {})",
                    index - start,
                    combining[start]
                ));
            }
            start = index;
        }
    }

    // Categories, scripts and script extensions, with every name a pattern can give them.
    let mut category_names = BTreeMap::new();
    let mut script_names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for line in texts["PropertyValueAliases.txt"].lines() {
        let (names, comment) = line.split_once('#').unwrap_or((line, ""));
        let fields: Vec<&str> = names.split(';').map(str::trim).collect();
        match fields[0] {
            "gc" => {
                let members = if comment.contains('|') {
                    comment
                } else {
                    fields[1]
                };
                let mask: u32 = members
                    .split('|')
                    .map(|name| 1 << category_number(name.trim()))
                    .sum();
                for name in &fields[1..] {
                    category_names.insert(*name, mask);
                }
            }
            "sc" => {
                script_names.insert(fields[2], fields[1..].to_vec());
            }
            _ => {}
        }
    }
    assert!(script_names.len() <= 255, "a script's number fits a byte");
    // A script's number is its place among the scripts' long names in order.
    let script_number = |name: &str| {
        let found = script_names
            .iter()
            .position(|(_, names)| names.contains(&name));
        found.unwrap_or_else(|| panic!("{name} is not a script")) as u8
    };
    let mut script = vec![script_number("Unknown"); COUNT];
    for fields in lines(&texts["Scripts.txt"]) {
        let (first, last) = range(fields[0]);
        script[first as usize..=last as usize].fill(script_number(fields[1]));
    }
    let mut extensions: Vec<Vec<u8>> = vec![Vec::new(); COUNT];
    for fields in lines(&texts["ScriptExtensions.txt"]) {
        let (first, last) = range(fields[0]);
        let mut scripts: Vec<u8> = fields[1].split_whitespace().map(script_number).collect();
        scripts.sort_unstable();
        extensions[first as usize..=last as usize].fill(scripts);
    }
    let mut script_aliases = Vec::new();
    for (number, names) in script_names.values().enumerate() {
        script_aliases.extend(names.iter().map(|name| (*name, number)));
    }
    script_aliases.sort_unstable();
    script_aliases.dedup();

    // The properties' tables and names.
    let mut property_names = Vec::new();
    let mut property_runs = String::new();
    for (index, (name, alias)) in PROPERTIES.iter().enumerate() {
        let ranges = sets
            .get(name)
            .unwrap_or_else(|| panic!("no file lists {name}"));
        let runs: Vec<String> = set_runs(ranges).iter().map(u8::to_string).collect();
        writeln!(property_runs, "    // {name}\n    &[{}],", runs.join(", ")).unwrap();
        property_names.push((*name, index));
        if !alias.is_empty() {
            property_names.push((*alias, index));
        }
    }
    property_names.sort_unstable();

    let mut out = format!(
        "//! Tables of Unicode {VERSION}, written by `cargo run -p luna-js --example unicode_gen`\n\
         //! from the Unicode Character Database. Not edited by hand: `tables.toml` records the\n\
         //! files they were generated from.\n\n\
         /// The version of Unicode the tables hold.\n\
         pub const UNICODE_VERSION: &str = \"{VERSION}\";\n\n"
    );
    let pair = |(name, value): &(&str, usize)| format!("(\"{name}\", {value})");
    let words = |[first, second]: &[u32; 2]| format!("[{first}, {second}]");

    let names: Vec<String> = category_names
        .iter()
        .map(|(name, mask)| format!("(\"{name}\", {mask:#x})"))
        .collect();
    array(
        &mut out,
        "Every name of a general category or of a group of them, in order, with a bit set for\n\
         each category's number.",
        "CATEGORY_NAMES",
        "(&str, u32)",
        &names,
    );
    array(
        &mut out,
        "Every code point's general category: runs from U+0000, each a length (seven bits a\n\
         byte, the lowest first, the top bit set on all but the last) and a category's number.",
        "CATEGORY_RUNS",
        "u8",
        &value_runs(&category, |out, value| out.push(*value)),
    );
    let names: Vec<String> = script_aliases.iter().map(pair).collect();
    array(
        &mut out,
        "Every name of a script, in order, with the script's number.",
        "SCRIPT_NAMES",
        "(&str, u8)",
        &names,
    );
    array(
        &mut out,
        "Every code point's script: runs as for the categories, each a length and a script's\n\
         number.",
        "SCRIPT_RUNS",
        "u8",
        &value_runs(&script, |out, value| out.push(*value)),
    );
    array(
        &mut out,
        "Every code point's script extensions: runs, each a length, a count and that many\n\
         scripts' numbers. A count of zero is a code point whose only extension is its script.",
        "SCRIPT_EXTENSION_RUNS",
        "u8",
        &value_runs(&extensions, |out, value| {
            out.push(value.len() as u8);
            out.extend(value);
        }),
    );
    let names: Vec<String> = property_names.iter().map(pair).collect();
    array(
        &mut out,
        "Every name of a binary property that has a table, in order, with the table's place in\n\
         `PROPERTY_RUNS`.",
        "PROPERTY_NAMES",
        "(&str, u8)",
        &names,
    );
    for name in NAMED {
        let index = PROPERTIES
            .iter()
            .position(|(property, _)| *property == name);
        let constant = name.to_uppercase();
        writeln!(out, "/// The place of `{name}` in `PROPERTY_RUNS`.").unwrap();
        writeln!(
            out,
            "pub const {constant}: usize = {};\n",
            index.expect("a property")
        )
        .unwrap();
    }
    write!(
        out,
        "/// The code points of each binary property: the lengths of the runs outside and inside\n\
         /// the property in turn, from U+0000 and starting outside, written as the categories'\n\
         /// lengths are.\n\
         pub static PROPERTY_RUNS: [&[u8]; {}] = [\n{property_runs}];\n\n",
        PROPERTIES.len()
    )
    .unwrap();

    // The properties of strings: the code points and the sequences of each.
    // Each property's ranges of code points and its sequences.
    type Sequences = (Vec<(u32, u32)>, Vec<Vec<u32>>);
    let mut string_properties: BTreeMap<&str, Sequences> = BTreeMap::new();
    for file in ["emoji-sequences.txt", "emoji-zwj-sequences.txt"] {
        for fields in lines(&texts[file]) {
            let (ranges, strings) = string_properties.entry(fields[1]).or_default();
            match fields[0].contains(' ') {
                true => strings.push(hexes(fields[0])),
                false => ranges.push(range(fields[0])),
            }
        }
    }
    assert!(
        string_properties.keys().eq(STRING_PROPERTIES.iter()),
        "the emoji sequence files list {:?}",
        string_properties.keys()
    );
    let mut string_tables = String::new();
    for (name, (ranges, strings)) in &mut string_properties {
        strings.sort_unstable();
        let runs: Vec<String> = set_runs(&merged(ranges.clone()))
            .iter()
            .map(u8::to_string)
            .collect();
        // The sequences wrapped at a hundred columns, each line but the last ending in a
        // space and a `\` that leaves out the next line's indent.
        let mut text = String::new();
        let mut line = String::new();
        for string in strings.iter() {
            let mut sequence = String::new();
            for code in string {
                write!(sequence, "\\u{{{code:X}}}").unwrap();
            }
            if !line.is_empty() && line.len() + sequence.len() > 90 {
                writeln!(text, "{line} \\").unwrap();
                line = String::from("        ");
            } else if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&sequence);
        }
        text.push_str(&line);
        writeln!(
            string_tables,
            "    // {name}\n    (\"{name}\", &[{}], \"{text}\"),",
            runs.join(", ")
        )
        .unwrap();
    }
    write!(
        out,
        "/// The properties of strings but `RGI_Emoji`, all of them together: each a name, its\n\
         /// code points as runs written as `PROPERTY_RUNS`' are, and its sequences of several\n\
         /// code points in order, a space between each two.\n\
         pub static STRING_PROPERTIES: [(&str, &[u8], &str); {}] = [\n{string_tables}];\n\n",
        STRING_PROPERTIES.len()
    )
    .unwrap();

    let case_doc = |what: &str| {
        format!(
            "{what}: runs of code points that map by one difference, in order. A run is its\n\
             first code point in bits 0 to 20 of the first word, how many code points it maps in\n\
             bits 21 to 30, bit 31 set when they are two apart, and the difference to add in the\n\
             second word."
        )
    };
    let runs: Vec<String> = case_runs(&lower).iter().map(words).collect();
    array(
        &mut out,
        &case_doc("The simple lower case mapping"),
        "LOWER",
        "[u32; 2]",
        &runs,
    );
    let runs: Vec<String> = case_runs(&upper).iter().map(words).collect();
    array(
        &mut out,
        &case_doc("The simple upper case mapping"),
        "UPPER",
        "[u32; 2]",
        &runs,
    );
    let runs: Vec<String> = case_runs(&fold).iter().map(words).collect();
    array(
        &mut out,
        &case_doc("Simple case folding"),
        "FOLD",
        "[u32; 2]",
        &runs,
    );
    array(
        &mut out,
        "The code units whose lower case is several, in order: the unit, then its mapping, then\n\
         zeros.",
        "LOWER_SPECIAL",
        "[u16; 4]",
        &special_lower,
    );
    array(
        &mut out,
        "The code units whose upper case is several, as for the lower case.",
        "UPPER_SPECIAL",
        "[u16; 4]",
        &special_upper,
    );
    array(
        &mut out,
        "The runs of code points with a canonical combining class other than zero: the first\n\
         code point, the length and the class.",
        "COMBINING_RUNS",
        "(u32, u16, u8)",
        &combining_runs,
    );
    array(
        &mut out,
        "The code points that have a decomposition mapping, in order; bit 31 is set when the\n\
         mapping is a compatibility one. Hangul syllables are not listed.",
        "DECOMPOSITION_CODES",
        "u32",
        &codes,
    );
    array(
        &mut out,
        "Where each mapping starts in `DECOMPOSITION_POOL`; one more entry ends the last.",
        "DECOMPOSITION_OFFSETS",
        "u16",
        &offsets,
    );
    array(
        &mut out,
        "The decomposition mappings as UTF-16 code units, one level deep.",
        "DECOMPOSITION_POOL",
        "u16",
        &pool,
    );
    array(
        &mut out,
        "The canonical mappings to a pair that compose again, as places in\n\
         `DECOMPOSITION_CODES`, in the order of their pairs.",
        "COMPOSITIONS",
        "u16",
        &compose,
    );
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// The SHA-256 of `bytes` in hexadecimal.
fn sha256(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend((bytes.len() as u64 * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}
