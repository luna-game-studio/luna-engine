//! A loadable ICU4X segmentation pack: dictionary word and line breaking for builds without the
//! compiled dictionaries.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use icu_provider_blob::BlobDataProvider;
use icu_segmenter::options::{LineBreakOptions, WordBreakOptions};
use icu_segmenter::{LineSegmenter, WordSegmenter};

pub(crate) struct Pack {
    pub(crate) line: LineSegmenter,
    pub(crate) word: WordSegmenter,
}

static PACK: RwLock<Option<Arc<Pack>>> = RwLock::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Why a segmentation pack could not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryPackError(pub String);

impl fmt::Display for DictionaryPackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "malformed dictionary pack: {}", self.0)
    }
}

impl std::error::Error for DictionaryPackError {}

/// Loads an ICU4X data blob (`icu4x-datagen --format blob`) with the segmenter rule and
/// dictionary markers (`SegmenterBreak*`, `SegmenterDictionary*`). Word and line breaking then
/// use its dictionaries (Thai, Lao, Khmer, Burmese, Chinese, Japanese) on every thread, and
/// paragraphs shaped before go stale. A malformed pack changes nothing.
pub fn load_dictionary_pack(blob: Vec<u8>) -> Result<(), DictionaryPackError> {
    let error = |e: icu_provider::DataError| DictionaryPackError(e.to_string());
    let provider = BlobDataProvider::try_new_from_blob(blob.into()).map_err(error)?;
    let pack = Pack {
        line: LineSegmenter::try_new_dictionary_with_buffer_provider(
            &provider,
            LineBreakOptions::default(),
        )
        .map_err(error)?,
        word: WordSegmenter::try_new_dictionary_with_buffer_provider(
            &provider,
            WordBreakOptions::default(),
        )
        .map_err(error)?,
    };
    *PACK.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(pack));
    REVISION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub(crate) fn pack() -> Option<Arc<Pack>> {
    PACK.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Counts loaded packs; shaped text records it to go stale.
pub(crate) fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}
