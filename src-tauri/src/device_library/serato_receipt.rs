//! What an import receipt means for a track of a Serato stick. A child of
//! `device_import_retry.rs`, to read its records.

use std::path::Path;

use rbl_export::device_import::VerifiedAudio;

use super::super::serato::FORMAT;
use super::{Receipt, Source};

impl Source {
    /// The same file of a Serato stick. Its number is only its place in
    /// Serato's database, which moves; the audio holds the tags we import.
    pub(super) fn same_serato(&self, other: &Self) -> bool {
        self.format == FORMAT && self.format == other.format && self.audio == other.audio
    }
}

impl Receipt {
    /// For the untouched copy of a Serato track whose analysis is still owed,
    /// the BPM and key the stick listed. The rest is in the copy itself.
    pub(in super::super) fn owed_by_serato_copy(&self, copy: &Path, audio: &VerifiedAudio) -> Option<(u32, &str)> {
        let source = &self.source;
        (source.format == FORMAT && self.copy == copy && source.audio == audio.digest()).then_some((source.bpm, source.key.as_str()))
    }
}
