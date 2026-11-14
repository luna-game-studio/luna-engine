//! References: strings that keep their sigils.

use std::fmt;

use crate::AssetId;

/// What a reference names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    /// `""`: no entity.
    None,
    /// `&name` or `&a/b`: an entity of this file, or inside one of its instances.
    Name(String),
    /// `@path#id:part`: an asset, and the entity at a name path below it. The path-only form
    /// has no id until the next save writes it.
    Asset {
        path: String,
        id: Option<AssetId>,
        part: Option<String>,
    },
}

impl Reference {
    /// Reads `@path#id:part`, `@path#id`, `@path:part`, `@path`, `&name` or `""`.
    pub fn parse(text: &str) -> Result<Reference, String> {
        if text.is_empty() {
            return Ok(Reference::None);
        }
        if let Some(name) = text.strip_prefix('&') {
            return match name {
                "" => Err("`&` takes the name of an entity of this file: `&lid`".into()),
                _ => Ok(Reference::Name(name.into())),
            };
        }
        let Some(rest) = text.strip_prefix('@') else {
            return Err(format!(
                "`{text}` is no reference: write `@path#id`, `&name`, or \"\" for none"
            ));
        };
        let (path, rest) = rest.split_at(rest.find(['#', ':']).unwrap_or(rest.len()));
        let (id, part) = match rest.strip_prefix('#') {
            Some(id) => {
                let (id, part) = id.split_at(id.find(':').unwrap_or(id.len()));
                (Some(AssetId::parse(id).map_err(|e| e.message)?), part)
            }
            None => (None, rest),
        };
        Reference::asset(path, id, part.strip_prefix(':'))
    }

    /// The reference to an asset, refused when its path could not be read back.
    pub fn asset(path: &str, id: Option<AssetId>, part: Option<&str>) -> Result<Reference, String> {
        if path.is_empty() {
            return Err("`@` takes the path of an asset: `@cube.lvgm#14xjzccnr6`".into());
        }
        if path.contains(['#', ':']) {
            return Err(format!(
                "`{path}` cannot be referenced: an asset path may not hold # or :"
            ));
        }
        if part.is_some_and(|p| p.is_empty() || p.contains(['#', ':'])) {
            return Err(format!(
                "`{}` names no part: a part is a name path after `:`",
                part.unwrap_or_default()
            ));
        }
        Ok(Reference::Asset {
            path: path.into(),
            id,
            part: part.map(Into::into),
        })
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Reference::None => Ok(()),
            Reference::Name(n) => write!(f, "&{n}"),
            Reference::Asset { path, id, part } => {
                write!(f, "@{path}")?;
                if let Some(id) = id {
                    write!(f, "#{id}")?;
                }
                if let Some(part) = part {
                    write!(f, ":{part}")?;
                }
                Ok(())
            }
        }
    }
}
