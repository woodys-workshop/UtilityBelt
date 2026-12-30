//! The known files: what a game can load from its folder that is a file of a release on
//! GitHub. `cargo xtask known` writes both lists.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A file in an asset of a release. The lists are sorted, and the order of the fields is
/// their order: of the files with one SHA-256, the first is the one that was uploaded first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KnownFile {
    /// When the asset was uploaded, as GitHub writes it: `2026-10-28T21:22:06Z`.
    pub uploaded: String,
    /// On GitHub, as `owner/name`.
    pub repository: String,
    /// The tag of the release.
    pub release: String,
    /// The name of the asset, a ZIP archive.
    pub asset: String,
    /// The number that GitHub gives the asset. An asset that takes the place of another one
    /// under its name has another number.
    pub id: u64,
    /// Of the file in the archive.
    pub path: String,
    /// SHA-256 of the file, in lowercase hexadecimal.
    pub sha256: String,
    /// Of `scripts/ToyStory2Fix.asi`: the settings of the INI beside it in the archive, each
    /// key with its value. They are the defaults of the release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defaults: Option<BTreeMap<String, String>>,
}

/// A release without assets, or an asset in which the task found no file. The task reads no
/// asset of this list again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Broken {
    pub repository: String,
    pub release: String,
    /// The name of the asset and its number. A release without assets has neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// In plain words.
    pub reason: String,
}
