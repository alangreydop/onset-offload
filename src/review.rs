//! Per-roll clip review: circle takes, star ratings, short notes.
//! Stored as `review.json` alongside the report output, entirely independent
//! of the report's own probed `data.json` — a roll can be reviewed before a
//! report even exists, and re-probing the media never touches this file.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// One clip's review state, keyed by filename in [`Review::clips`].
/// `rating` is 0-5 (0 = unset, never rated).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipReview {
    pub circle: bool,
    pub rating: u8,
    pub note: String,
}

/// A roll's full review state: `{"clips": {"<filename>": {...}}}`, matching
/// exactly.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    pub clips: BTreeMap<String, ClipReview>,
}

impl Review {
    /// Load `review.json`; a missing or unparseable file loads as empty
    /// (never an error) — a roll with no review yet is a normal state.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Persist as pretty JSON, creating the parent dir if needed.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| std::io::Error::other(e.to_string()))?;
        std::fs::write(path, json)
    }

    /// Merge `other` into `self`: each of `other`'s entries overwrites the
    /// matching filename in `self`; filenames only in `self` are kept
    /// untouched (a partial edit must never drop clips it didn't mention).
    pub fn merge(&mut self, other: &Review) {
        for (filename, clip) in &other.clips {
            self.clips.insert(filename.clone(), clip.clone());
        }
    }
}
