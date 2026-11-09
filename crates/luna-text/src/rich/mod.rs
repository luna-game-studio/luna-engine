//! Rich text (Godot's RichTextLabel model): a document of items built by the push / pop API or
//! BBCode, laid out into paragraphs with lists, indents, tab stops and alignment.

mod bbcode;
mod doc;
mod layout;
mod names;

pub use bbcode::{
    BbcodeEnv, FontResolver, ImageResolver, color_from_string, godot_to_float, godot_to_int,
};
pub use doc::*;
pub use layout::*;
