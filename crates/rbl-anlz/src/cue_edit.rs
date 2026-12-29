//! One cue edit to a stick track's analysis files.
//!
//! A stick keeps a cue in up to three lists: the legacy `PCOB` list of the
//! `.DAT` (memory cues, hot cues A-C), the legacy list of the `.EXT` (D-P)
//! and the `.EXT`'s extended `PCO2` lists (all of them, with colour and
//! comment). An edit changes every list the cue is in. Entries it does not
//! name keep their bytes, unknown fields included, so this never re-encodes
//! a list from what the parser understood of it.
//!
//! The extended lists are the ones a deck shows, and the ones an edit
//! addresses; a track with no `.EXT` is addressed by its `.DAT`.
//!
//! Used by: `src-tauri/src/grid/stick_cues.rs`. [`RowChange`] is what
//! `rbl_onelibrary::cues` repeats in `exportLibrary.db`.

use rbl_core::FourCc;

use crate::cues::{self, ExportCue, HotCueColourType};
use crate::{be32, Anlz, Section};

/// Memory cues and loops a track can have, as the collection's writer has it.
const MEMORY_LIMIT: usize = 10;
/// Two memory cues this close are one, as in `src-tauri/src/cues.rs`.
const SAME_POINT_MS: u32 = 20;
/// The last hot cue slot a `.DAT` has: C.
const LAST_DAT_SLOT: u32 = 3;
const LAST_SLOT: u32 = 16;

/// A cue as the deck shows it: its slot (0 memory, 1-16 A-P) and its points.
/// Cues on a stick have no id, so this is what names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CueRef {
    pub slot: u32,
    pub in_ms: u32,
    /// `None` for a cue that is not a loop.
    pub out_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CueEdit {
    Add { slot: u32, in_ms: u32, out_ms: Option<u32>, beat_loop: Option<(u16, u16)> },
    /// More than one only for a hot cue slot that holds duplicates.
    Delete { cues: Vec<CueRef> },
    /// To another pad; the cues between the two shift by one.
    Slot { cue: CueRef, to: u32 },
    /// 0-7 on a memory cue, 1-64 on a hot cue, `None` for no colour.
    Colour { cue: CueRef, colour: Option<u8> },
    Comment { cue: CueRef, comment: String },
}

/// The same edit as `exportLibrary.db`'s `cue` rows see it. Every
/// [`CueRef`] is the cue as it was before the edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowChange {
    Insert(ExportCue),
    /// For a hot cue, the whole slot is empty now.
    Delete(CueRef),
    Slot { from: u32, to: u32 },
    Colour { cue: CueRef, code: u8 },
    Comment { cue: CueRef, comment: String },
}

/// The new bytes of each file the edit changed, `None` for one it did not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edited {
    pub dat: Option<Vec<u8>>,
    pub ext: Option<Vec<u8>>,
    pub rows: Vec<RowChange>,
}

/// Why an edit was refused, worded for the person who made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CueEditError {
    #[error("This track's cue lists on the USB are damaged. Nothing was changed.")]
    Damaged,
    #[error("That cue has changed on the USB since it was loaded. Nothing was changed; reload the track.")]
    Stale,
    #[error("That hot cue has been set since.")]
    Occupied,
    #[error("A track can have at most 10 memory cues or loops.")]
    Full,
    #[error("This track's cues on the USB are in an older format that cannot be edited. Export the track to the USB again first.")]
    OldFormat,
    #[error("This track has no extended analysis on the USB, so it can only have hot cues A to C, without colors or comments.")]
    NeedsExt,
    #[error("That is not a cue rekordbox can store.")]
    Invalid,
}

type Result<T> = std::result::Result<T, CueEditError>;

/// Which of the two record formats a list is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `PCOB`/`PCPT`.
    Legacy,
    /// `PCO2`/`PCP2`.
    Extended,
}

impl Form {
    fn tag(self) -> FourCc {
        FourCc::new(match self {
            Self::Legacy => b"PCOB",
            Self::Extended => b"PCO2",
        })
    }

    fn entry_magic(self) -> &'static [u8; 4] {
        match self {
            Self::Legacy => b"PCPT",
            Self::Extended => b"PCP2",
        }
    }

    fn entry_min(self) -> usize {
        match self {
            Self::Legacy => 56,
            Self::Extended => 40,
        }
    }

    /// Where the count is in a section's header fields.
    fn count_at(self) -> usize {
        match self {
            Self::Legacy => 6,
            Self::Extended => 4,
        }
    }

    /// Where an entry's kind byte is; its times follow at +4 and +8.
    fn kind_at(self) -> usize {
        match self {
            Self::Legacy => 28,
            Self::Extended => 16,
        }
    }

    fn cue(self, entry: &[u8]) -> CueRef {
        let at = self.kind_at();
        CueRef {
            slot: slot_of(entry),
            in_ms: be32(entry, at + 4),
            out_ms: (entry.get(at) == Some(&2)).then(|| be32(entry, at + 8)),
        }
    }
}

fn slot_of(entry: &[u8]) -> u32 {
    be32(entry, 12)
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    if let Some(field) = bytes.get_mut(at..at + value.len()) {
        field.copy_from_slice(value);
    }
}

type Entries = Vec<Vec<u8>>;

/// The one list of this form and kind, or `None` when the file has none.
/// Two of a kind is not a file anything here can edit safely.
fn list_at(file: &Anlz, form: Form, hot: bool) -> Result<Option<usize>> {
    let mut found = None;
    for (at, section) in file.sections.iter().enumerate() {
        if section.tag != form.tag() {
            continue;
        }
        if section.header.len() < form.count_at() + 2 {
            return Err(CueEditError::Damaged);
        }
        if (be32(&section.header, 0) != 0) == hot && found.replace(at).is_some() {
            return Err(CueEditError::Damaged);
        }
    }
    Ok(found)
}

/// A list's entries, each as it is on disk. Strict: a frame that does not
/// add up is refused, or rewriting the list would drop what follows it.
fn entries(file: &Anlz, form: Form, hot: bool) -> Result<Entries> {
    let Some(section) = list_at(file, form, hot)?.and_then(|at| file.sections.get(at)) else {
        return Ok(Vec::new());
    };
    let mut rest = section.payload.as_slice();
    let mut found = Vec::new();
    while !rest.is_empty() {
        let length = be32(rest, 8) as usize;
        if rest.get(..4) != Some(form.entry_magic()) || length < form.entry_min() || length > rest.len() {
            return Err(CueEditError::Damaged);
        }
        let (entry, after) = rest.split_at(length);
        found.push(entry.to_vec());
        rest = after;
    }
    let declared = be32(&section.header, form.count_at()) >> 16;
    if usize::try_from(declared) != Ok(found.len()) || found.iter().any(|entry| (slot_of(entry) != 0) != hot) {
        return Err(CueEditError::Damaged);
    }
    Ok(found)
}

/// Writes a list back, adding it where the exporter puts one when the file
/// has none. A list that did not change keeps its bytes, header and links.
fn set_entries(file: &mut Anlz, form: Form, hot: bool, next: &Entries) -> Result<()> {
    if entries(file, form, hot)? == *next {
        return Ok(());
    }
    let at = if let Some(at) = list_at(file, form, hot)? { at } else {
        let empty = cues::sections(&[], true).into_iter()
            .find(|section| section.tag == form.tag() && (be32(&section.header, 0) != 0) == hot)
            .ok_or(CueEditError::Damaged)?;
        let at = file.sections.iter().rposition(Section::is_cue_list).map_or(file.sections.len(), |last| last + 1);
        file.sections.insert(at, empty);
        at
    };
    let count = u16::try_from(next.len()).map_err(|_| CueEditError::Full)?;
    let mut next = next.clone();
    let section = file.sections.get_mut(at).ok_or(CueEditError::Damaged)?;
    put(&mut section.header, form.count_at(), &count.to_be_bytes());
    if form == Form::Legacy && !hot {
        // Legacy memory entries link to their neighbours by index, and the
        // header names the last. [ASSUME] The links follow the stored order,
        // as in every rekordbox export the encoder was checked against.
        put(&mut section.header, 8, &count.checked_sub(1).map_or(u32::MAX, u32::from).to_be_bytes());
        for (index, entry) in (0_u16..).zip(&mut next) {
            put(entry, 24, &index.checked_sub(1).unwrap_or(u16::MAX).to_be_bytes());
            let following = if index + 1 == count { u16::MAX } else { index + 1 };
            put(entry, 26, &following.to_be_bytes());
        }
    }
    section.payload = next.concat();
    Ok(())
}

/// An extended entry in the parts an edit replaces: everything up to the
/// comment, the comment, the colour code with its RGB, and what follows.
struct Extended {
    head: Vec<u8>,
    comment: Vec<u8>,
    colour: [u8; 4],
    rest: Vec<u8>,
}

impl Extended {
    const HEAD: usize = 44;
    const REST: usize = 40;

    fn split(entry: &[u8]) -> Result<Self> {
        let mut head = entry.get(..Self::HEAD).unwrap_or(entry).to_vec();
        if head.len() < Self::HEAD {
            // An old short entry, with no comment length and no colour.
            head.resize(Self::HEAD, 0);
            put(&mut head, 40, &[0; 4]);
            return Ok(Self { head, comment: Vec::new(), colour: [0; 4], rest: vec![0; Self::REST] });
        }
        let end = Self::HEAD.checked_add(be32(entry, 40) as usize).ok_or(CueEditError::Damaged)?;
        let comment = entry.get(Self::HEAD..end).ok_or(CueEditError::Damaged)?.to_vec();
        let (colour, rest) = match entry.get(end..end + 4) {
            Some(c) => ([c[0], c[1], c[2], c[3]], entry.get(end + 4..).unwrap_or_default().to_vec()),
            None => ([0; 4], vec![0; Self::REST]),
        };
        Ok(Self { head, comment, colour, rest })
    }

    fn join(mut self) -> Result<Vec<u8>> {
        let size = |n: usize| u32::try_from(n).map_err(|_| CueEditError::Invalid);
        let length = size(self.head.len() + self.comment.len() + self.colour.len() + self.rest.len())?;
        put(&mut self.head, 8, &length.to_be_bytes());
        put(&mut self.head, 40, &size(self.comment.len())?.to_be_bytes());
        Ok([self.head, self.comment, self.colour.to_vec(), self.rest].concat())
    }

    /// Gives a hot cue this colour code and the RGB a device draws for it,
    /// which for "no colour" depends on the slot and the HOT CUE color type.
    fn paint(&mut self, code: u8, default: HotCueColourType) {
        let cue = Form::Extended.cue(&self.head);
        let hot_loop = cue.out_ms.is_some_and(|out| out > cue.in_ms);
        let rgb = if code == 0 && !hot_loop && default != HotCueColourType::Colorful {
            default.default_index(cue.slot, false).map(|index| cues::export_colour(index, cue.slot))
        } else { None }.unwrap_or_else(|| cues::export_cue_colour(code, cue.slot, hot_loop));
        self.colour = [code, rgb[0], rgb[1], rgb[2]];
    }
}

/// The track's lists, taken out of its files for the length of an edit.
struct Lists {
    /// `.DAT`: memory cues, then hot cues A-C.
    dat_memory: Entries,
    dat_hot: Entries,
    ext: Option<ExtLists>,
}

struct ExtLists {
    /// Hot cues D-P in the legacy form.
    legacy_hot: Entries,
    memory: Entries,
    hot: Entries,
}

impl Lists {
    fn read(dat: &Anlz, ext: Option<&Anlz>) -> Result<Self> {
        let lists = Self {
            dat_memory: entries(dat, Form::Legacy, false)?,
            dat_hot: entries(dat, Form::Legacy, true)?,
            ext: ext.map(|ext| Ok(ExtLists {
                legacy_hot: entries(ext, Form::Legacy, true)?,
                memory: entries(ext, Form::Extended, false)?,
                hot: entries(ext, Form::Extended, true)?,
            })).transpose()?,
        };
        // A deck reads only the extended lists of an .EXT. Adding them with
        // one cue would hide every legacy cue the track has.
        if let (Some(file), Some(held)) = (ext, &lists.ext) {
            let has_extended = file.section(b"PCO2").is_some();
            let has_legacy = [&lists.dat_memory, &lists.dat_hot, &held.legacy_hot].iter().any(|list| !list.is_empty());
            if has_legacy && !has_extended {
                return Err(CueEditError::OldFormat);
            }
        }
        Ok(lists)
    }

    fn write(&self, dat: &mut Anlz, ext: Option<&mut Anlz>) -> Result<()> {
        set_entries(dat, Form::Legacy, true, &self.dat_hot)?;
        set_entries(dat, Form::Legacy, false, &self.dat_memory)?;
        if let (Some(file), Some(lists)) = (ext, &self.ext) {
            set_entries(file, Form::Legacy, true, &lists.legacy_hot)?;
            set_entries(file, Form::Extended, true, &lists.hot)?;
            set_entries(file, Form::Extended, false, &lists.memory)?;
        }
        Ok(())
    }

    /// The list the deck shows a slot's cues from, and its form.
    fn shown(&mut self, slot: u32) -> (Form, &mut Entries) {
        match &mut self.ext {
            Some(ext) => (Form::Extended, if slot == 0 { &mut ext.memory } else { &mut ext.hot }),
            None => (Form::Legacy, if slot == 0 { &mut self.dat_memory } else { &mut self.dat_hot }),
        }
    }

    fn shown_cues(&mut self, slot: u32) -> Vec<CueRef> {
        let (form, list) = self.shown(slot);
        list.iter().map(|entry| form.cue(entry)).collect()
    }

    fn slot_is_set(&mut self, slot: u32) -> bool {
        self.shown_cues(slot).iter().any(|cue| cue.slot == slot)
    }

    /// Whether the track's files have a place for a hot cue in `slot`.
    fn check_slot(&self, slot: u32) -> Result<()> {
        if !(1..=LAST_SLOT).contains(&slot) { return Err(CueEditError::Invalid); }
        if slot > LAST_DAT_SLOT && self.ext.is_none() { return Err(CueEditError::NeedsExt); }
        Ok(())
    }

    /// Drops a hot cue slot from the legacy lists, whatever they hold there.
    fn clear_legacy_slot(&mut self, slot: u32) {
        self.dat_hot.retain(|entry| slot_of(entry) != slot);
        if let Some(ext) = &mut self.ext { ext.legacy_hot.retain(|entry| slot_of(entry) != slot); }
    }

    fn add(&mut self, cue: &ExportCue) -> Result<()> {
        let encoded = |form: Form, extended: bool| -> Result<Vec<u8>> {
            cues::sections(std::slice::from_ref(cue), extended).into_iter()
                .find(|section| section.tag == form.tag() && !section.payload.is_empty())
                .map(|section| section.payload).ok_or(CueEditError::Invalid)
        };
        let slot = cue.slot();
        // First, because rekordbox's exports list the newest cue first.
        if slot == 0 {
            self.dat_memory.insert(0, encoded(Form::Legacy, false)?);
        } else {
            self.clear_legacy_slot(slot);
            if slot <= LAST_DAT_SLOT { self.dat_hot.insert(0, encoded(Form::Legacy, false)?); }
        }
        if let Some(ext) = &mut self.ext {
            if slot > LAST_DAT_SLOT { ext.legacy_hot.insert(0, encoded(Form::Legacy, true)?); }
            let list = if slot == 0 { &mut ext.memory } else { &mut ext.hot };
            list.insert(0, encoded(Form::Extended, true)?);
        }
        Ok(())
    }

    fn delete(&mut self, cue: CueRef) -> Result<()> {
        let (form, list) = self.shown(cue.slot);
        let at = list.iter().position(|entry| form.cue(entry) == cue).ok_or(CueEditError::Stale)?;
        list.remove(at);
        if cue.slot != 0 {
            if !self.slot_is_set(cue.slot) { self.clear_legacy_slot(cue.slot); }
        } else if self.ext.is_some() {
            if let Some(at) = self.dat_memory.iter().position(|entry| Form::Legacy.cue(entry) == cue) {
                self.dat_memory.remove(at);
            }
        }
        Ok(())
    }

    /// The extended entry a colour or comment goes in.
    fn extended(&mut self, cue: CueRef) -> Result<&mut Vec<u8>> {
        let (form, list) = self.shown(cue.slot);
        if form == Form::Legacy { return Err(CueEditError::NeedsExt); }
        list.iter_mut().find(|entry| form.cue(entry) == cue).ok_or(CueEditError::Stale)
    }

    /// Moves every hot cue to the slot `target` names for its own.
    fn renumber(&mut self, target: impl Fn(u32) -> u32, default: HotCueColourType) -> Result<()> {
        let moved = |entry: &mut Vec<u8>| -> bool {
            let to = target(slot_of(entry));
            let changed = to != slot_of(entry);
            put(entry, 12, &to.to_be_bytes());
            changed
        };
        let in_dat = |entry: &Vec<u8>| slot_of(entry) <= LAST_DAT_SLOT;
        let mut legacy = std::mem::take(&mut self.dat_hot);
        if let Some(ext) = &mut self.ext {
            legacy.append(&mut ext.legacy_hot);
            for entry in &mut ext.hot {
                if moved(entry) {
                    let mut parts = Extended::split(entry)?;
                    if parts.colour[0] == 0 {
                        parts.paint(0, default);
                        *entry = parts.join()?;
                    }
                }
            }
        }
        // C and D are in different files, so a shift can cross between them. A
        // cue that does takes the place the whole list, in the .EXT, gives it.
        let mut crossed = false;
        for entry in &mut legacy {
            let was = in_dat(entry);
            moved(entry);
            crossed |= in_dat(entry) != was;
        }
        if let Some(ext) = self.ext.as_ref().filter(|_| crossed) {
            legacy.sort_by_key(|entry| ext.hot.iter().position(|held| slot_of(held) == slot_of(entry)).unwrap_or(usize::MAX));
        }
        let (low, high) = legacy.into_iter().partition(in_dat);
        self.dat_hot = low;
        if let Some(ext) = &mut self.ext { ext.legacy_hot = high; }
        Ok(())
    }
}

/// The `djmdCue.Kind` of a slot: 4 is the Active Loop, so D onward skip it.
pub fn kind_of_slot(slot: u32) -> Option<u8> {
    match slot {
        0..=LAST_DAT_SLOT => u8::try_from(slot).ok(),
        4..=LAST_SLOT => u8::try_from(slot + 1).ok(),
        _ => None,
    }
}

/// Whether `new` is a memory cue the track already has: the collection's
/// rule, so MEMORY pressed twice stores one cue on a stick too.
fn same_memory_cue(held: CueRef, new: CueRef) -> bool {
    held.in_ms.abs_diff(new.in_ms) <= SAME_POINT_MS && match (held.out_ms, new.out_ms) {
        (Some(a), Some(b)) => a.abs_diff(b) <= SAME_POINT_MS,
        (None, None) => true,
        _ => false,
    }
}

/// Applies one edit to a track's analysis. `default` is the HOT CUE color
/// type an uncoloured hot cue is drawn in.
pub fn apply(dat: &Anlz, ext: Option<&Anlz>, edit: &CueEdit, default: HotCueColourType) -> Result<Edited> {
    let mut lists = Lists::read(dat, ext)?;
    let mut rows = Vec::new();
    match edit {
        CueEdit::Add { slot, in_ms, out_ms, beat_loop } => {
            let new = CueRef { slot: *slot, in_ms: *in_ms, out_ms: *out_ms };
            if out_ms.is_some_and(|out| out <= *in_ms || out == u32::MAX)
                || beat_loop.is_some_and(|(n, d)| n == 0 || d == 0 || out_ms.is_none()) {
                return Err(CueEditError::Invalid);
            }
            if *slot == 0 {
                let held = lists.shown_cues(0);
                if held.iter().any(|&cue| same_memory_cue(cue, new)) { return Ok(Edited::default()); }
                if held.len() >= MEMORY_LIMIT { return Err(CueEditError::Full); }
            } else {
                lists.check_slot(*slot)?;
                if lists.slot_is_set(*slot) { return Err(CueEditError::Occupied); }
            }
            let (loop_numerator, loop_denominator) = beat_loop.unwrap_or_default();
            let mut cue = ExportCue {
                kind: kind_of_slot(*slot).ok_or(CueEditError::Invalid)?,
                time_ms: *in_ms, loop_time_ms: *out_ms, loop_numerator, loop_denominator,
                ..Default::default()
            };
            cue.default_colour = default.export_default(&cue);
            lists.add(&cue)?;
            rows.push(RowChange::Insert(cue));
        }
        CueEdit::Delete { cues } => {
            if cues.is_empty() { return Err(CueEditError::Stale); }
            for &cue in cues {
                lists.delete(cue)?;
                if cue.slot == 0 || !lists.slot_is_set(cue.slot) { rows.push(RowChange::Delete(cue)); }
            }
        }
        CueEdit::Slot { cue, to } => {
            if cue.slot == 0 { return Err(CueEditError::Invalid); }
            lists.check_slot(*to)?;
            if !lists.shown_cues(cue.slot).contains(cue) { return Err(CueEditError::Stale); }
            let (from, to) = (cue.slot, *to);
            let target = |slot: u32| match slot {
                s if s == from => to,
                s if from < to && s > from && s <= to => s - 1,
                s if from > to && s >= to && s < from => s + 1,
                s => s,
            };
            for slot in 1..=LAST_SLOT {
                if target(slot) != slot && lists.slot_is_set(slot) {
                    rows.push(RowChange::Slot { from: slot, to: target(slot) });
                }
            }
            lists.renumber(target, default)?;
        }
        CueEdit::Colour { cue, colour } => {
            if colour.is_some_and(|c| c > if cue.slot == 0 { 7 } else { 64 }) { return Err(CueEditError::Invalid); }
            let entry = lists.extended(*cue)?;
            let mut parts = Extended::split(entry)?;
            if cue.slot == 0 {
                // A memory cue's colour is only in the .EXT; OneLibrary has
                // no column for it.
                put(&mut parts.head, 28, &[colour.map_or(0, |c| c + 1)]);
            } else {
                let code = colour.unwrap_or(0);
                parts.paint(code, default);
                rows.push(RowChange::Colour { cue: *cue, code });
            }
            *entry = parts.join()?;
        }
        CueEdit::Comment { cue, comment } => {
            let entry = lists.extended(*cue)?;
            let mut parts = Extended::split(entry)?;
            parts.comment = if comment.is_empty() { Vec::new() } else {
                comment.encode_utf16().chain([0]).flat_map(u16::to_be_bytes).collect()
            };
            *entry = parts.join()?;
            rows.push(RowChange::Comment { cue: *cue, comment: comment.clone() });
        }
    }
    let (mut next_dat, mut next_ext) = (dat.clone(), ext.cloned());
    lists.write(&mut next_dat, next_ext.as_mut())?;
    let changed = |before: &Anlz, after: &Anlz| {
        let after = after.to_bytes();
        (after != before.to_bytes()).then_some(after)
    };
    Ok(Edited {
        dat: changed(dat, &next_dat),
        ext: ext.zip(next_ext.as_ref()).and_then(|(before, after)| changed(before, after)),
        rows,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const COLORFUL: HotCueColourType = HotCueColourType::Colorful;

    fn file(cues: &[ExportCue], extended: bool) -> Anlz {
        let mut file = crate::parse(&crate::AnlzBuilder::new().path("/Contents/a.mp3").finish()).unwrap();
        file.sections.extend(cues::sections(cues, extended));
        // Something after the lists, which has to stay after them.
        file.sections.push(Section::new(b"PWV5", vec![0; 12], vec![7; 9]));
        file
    }

    fn hot(kind: u8, time_ms: u32) -> ExportCue {
        ExportCue { kind, time_ms, ..Default::default() }
    }

    /// Newest first, as the exporter orders them.
    fn track() -> Vec<ExportCue> {
        vec![
            ExportCue { kind: 5, time_ms: 9000, color_code: 46, comment: "Drop".into(), ..Default::default() },
            ExportCue { kind: 4, time_ms: 7000, loop_time_ms: Some(8000), active_loop: true, ..Default::default() },
            hot(3, 5000),
            hot(0, 3000),
            hot(1, 1000),
        ]
    }

    /// Applies an edit and answers the files after it.
    fn edited(cues: &[ExportCue], edit: &CueEdit) -> (Anlz, Anlz, Vec<RowChange>) {
        let (dat, ext) = (file(cues, false), file(cues, true));
        let done = apply(&dat, Some(&ext), edit, COLORFUL).unwrap();
        let read = |bytes: Option<Vec<u8>>, was: Anlz| bytes.map_or(was, |b| crate::parse(&b).unwrap());
        (read(done.dat, dat), read(done.ext, ext), done.rows)
    }

    /// The strongest check there is: the files are, byte for byte, what the
    /// exporter writes for the cues the track should now have.
    fn assert_is_export_of(dat: &Anlz, ext: &Anlz, cues: &[ExportCue]) {
        assert_eq!(dat.to_bytes(), file(cues, false).to_bytes(), "DAT");
        assert_eq!(ext.to_bytes(), file(cues, true).to_bytes(), "EXT");
    }

    fn at(slot: u32, in_ms: u32) -> CueRef {
        CueRef { slot, in_ms, out_ms: None }
    }

    #[test]
    fn an_added_cue_is_what_the_exporter_would_have_written() {
        for (slot, kind) in [(0, 0), (2, 2), (5, 6), (16, 17)] {
            let (dat, ext, rows) = edited(&track(), &CueEdit::Add { slot, in_ms: 4000, out_ms: None, beat_loop: None });
            let mut want = track();
            want.insert(0, hot(kind, 4000));
            assert_is_export_of(&dat, &ext, &want);
            assert_eq!(rows, [RowChange::Insert(hot(kind, 4000))]);
        }
    }

    #[test]
    fn an_added_loop_keeps_its_length_in_beats() {
        let edit = CueEdit::Add { slot: 2, in_ms: 4000, out_ms: Some(4250), beat_loop: Some((1, 2)) };
        let (dat, ext, _) = edited(&track(), &edit);
        let mut want = track();
        want.insert(0, ExportCue { kind: 2, time_ms: 4000, loop_time_ms: Some(4250), loop_numerator: 1, loop_denominator: 2, ..Default::default() });
        assert_is_export_of(&dat, &ext, &want);
    }

    #[test]
    fn the_first_cue_goes_into_empty_or_missing_lists() {
        let edit = CueEdit::Add { slot: 1, in_ms: 4000, out_ms: None, beat_loop: None };
        let (dat, ext, _) = edited(&[], &edit);
        assert_is_export_of(&dat, &ext, &[hot(1, 4000)]);

        let bare = crate::parse(&crate::AnlzBuilder::new().path("/Contents/a.mp3").finish()).unwrap();
        let done = apply(&bare, Some(&bare), &edit, COLORFUL).unwrap();
        assert_eq!(crate::parse(&done.dat.unwrap()).unwrap().legacy_cue_entries().len(), 1);
        assert_eq!(crate::parse(&done.ext.unwrap()).unwrap().strict_cue_entries().unwrap().len(), 1);
    }

    #[test]
    fn deleting_takes_a_cue_out_of_every_list_and_relinks_the_rest() {
        let cues = track();
        for (gone, cue) in [(0, at(4, 9000)), (1, CueRef { slot: 0, in_ms: 7000, out_ms: Some(8000) }), (2, at(3, 5000)), (3, at(0, 3000)), (4, at(1, 1000))] {
            let (dat, ext, rows) = edited(&cues, &CueEdit::Delete { cues: vec![cue] });
            let mut want = cues.clone();
            want.remove(gone);
            assert_is_export_of(&dat, &ext, &want);
            assert_eq!(rows, [RowChange::Delete(cue)]);
        }
    }

    #[test]
    fn a_move_shifts_the_cues_between_and_crosses_from_the_dat_to_the_ext() {
        let cues = [hot(5, 4000), hot(3, 3000), hot(2, 2000), hot(1, 1000)];
        let (dat, ext, rows) = edited(&cues, &CueEdit::Slot { cue: at(1, 1000), to: 4 });
        assert_is_export_of(&dat, &ext, &[hot(3, 4000), hot(2, 3000), hot(1, 2000), hot(5, 1000)]);
        assert_eq!(rows.len(), 4);
        let (dat, ext, _) = edited(&cues, &CueEdit::Slot { cue: at(4, 4000), to: 2 });
        let times = |file: &Anlz| {
            let mut found: Vec<_> = file.legacy_cue_entries().iter().map(|c| (c.hot_cue, c.time_ms)).collect();
            found.sort_unstable();
            found
        };
        assert_eq!(times(&dat), [(1, 1000), (2, 4000), (3, 2000)]);
        assert_eq!(times(&ext), [(4, 3000)]);
    }

    #[test]
    fn a_colour_or_comment_changes_that_cue_alone_and_never_the_dat() {
        let edits = [
            (0, CueEdit::Colour { cue: at(4, 9000), colour: Some(22) }, ExportCue { color_code: 22, ..track()[0].clone() }),
            (0, CueEdit::Colour { cue: at(4, 9000), colour: None }, ExportCue { color_code: 0, ..track()[0].clone() }),
            (0, CueEdit::Comment { cue: at(4, 9000), comment: "Größe 🎧".into() }, ExportCue { comment: "Größe 🎧".into(), ..track()[0].clone() }),
            (0, CueEdit::Comment { cue: at(4, 9000), comment: String::new() }, ExportCue { comment: String::new(), ..track()[0].clone() }),
            (3, CueEdit::Colour { cue: at(0, 3000), colour: Some(7) }, ExportCue { color_id: 8, ..track()[3].clone() }),
            // The Active Loop's mark is in the DAT, which must keep it.
            (1, CueEdit::Comment { cue: CueRef { slot: 0, in_ms: 7000, out_ms: Some(8000) }, comment: "Loop".into() },
                ExportCue { comment: "Loop".into(), ..track()[1].clone() }),
        ];
        for (index, edit, cue) in edits {
            let (dat, ext, _) = edited(&track(), &edit);
            let mut want = track();
            want[index] = cue;
            assert_is_export_of(&dat, &ext, &want);
        }
    }

    #[test]
    fn an_uncoloured_cue_takes_the_chosen_hot_cue_color() {
        let (dat, ext) = (file(&[], false), file(&[], true));
        let edit = CueEdit::Add { slot: 1, in_ms: 4000, out_ms: None, beat_loop: None };
        let done = apply(&dat, Some(&ext), &edit, HotCueColourType::Cdj).unwrap();
        let ext = crate::parse(&done.ext.unwrap()).unwrap();
        assert_eq!(ext.cue_entries()[0].rgb, Some([0x1A, 0xFF, 0x00]));
        let dat = crate::parse(&done.dat.unwrap()).unwrap();
        let moved = apply(&dat, Some(&ext), &CueEdit::Slot { cue: at(1, 4000), to: 2 }, HotCueColourType::Cdj).unwrap();
        assert_eq!(crate::parse(&moved.ext.unwrap()).unwrap().cue_entries()[0].rgb, Some([0x1A, 0xFF, 0x00]));
    }

    #[test]
    fn bytes_nobody_here_understands_survive_an_edit_to_another_cue() {
        let (dat, mut ext) = (file(&track(), false), file(&track(), true));
        let list = ext.sections.iter_mut().find(|s| s.tag == Form::Extended.tag() && s.header[3] == 1).unwrap();
        // Fields of the first hot cue that the encoder always writes as zero.
        list.payload[31] = 0xAB;
        let tail = 88 + 10 - 1;
        list.payload[tail] = 0xCD;
        let edit = CueEdit::Add { slot: 2, in_ms: 4000, out_ms: None, beat_loop: None };
        let done = crate::parse(&apply(&dat, Some(&ext), &edit, COLORFUL).unwrap().ext.unwrap()).unwrap();
        let kept = entries(&done, Form::Extended, true).unwrap();
        assert_eq!((kept[1][31], kept[1][tail]), (0xAB, 0xCD));
    }

    #[test]
    fn refusals_name_the_reason() {
        let (dat, ext) = (file(&track(), false), file(&track(), true));
        let try_with = |ext: Option<&Anlz>, edit: CueEdit| apply(&dat, ext, &edit, COLORFUL).unwrap_err();
        let add = |slot| CueEdit::Add { slot, in_ms: 4000, out_ms: None, beat_loop: None };
        assert_eq!(try_with(Some(&ext), add(1)), CueEditError::Occupied);
        assert_eq!(try_with(Some(&ext), add(17)), CueEditError::Invalid);
        assert_eq!(try_with(None, add(4)), CueEditError::NeedsExt);
        assert_eq!(try_with(None, CueEdit::Comment { cue: at(1, 1000), comment: "x".into() }), CueEditError::NeedsExt);
        assert_eq!(try_with(Some(&ext), CueEdit::Delete { cues: vec![at(1, 1001)] }), CueEditError::Stale);
        assert_eq!(try_with(Some(&ext), CueEdit::Add { slot: 2, in_ms: 5, out_ms: Some(5), beat_loop: None }), CueEditError::Invalid);

        let mut old = ext.clone();
        old.sections.retain(|s| s.tag != Form::Extended.tag());
        assert_eq!(try_with(Some(&old), add(2)), CueEditError::OldFormat);
        let mut damaged = ext.clone();
        let list = damaged.sections.iter_mut().find(|s| s.tag == Form::Extended.tag() && !s.payload.is_empty()).unwrap();
        list.payload.truncate(list.payload.len() - 1);
        assert_eq!(try_with(Some(&damaged), add(2)), CueEditError::Damaged);
    }

    #[test]
    fn memory_cues_stop_at_ten_and_the_same_point_stores_nothing() {
        let ten: Vec<_> = (1..=10).map(|n| hot(0, n * 1000)).collect();
        let (dat, ext) = (file(&ten, false), file(&ten, true));
        let add = |in_ms| apply(&dat, Some(&ext), &CueEdit::Add { slot: 0, in_ms, out_ms: None, beat_loop: None }, COLORFUL);
        assert_eq!(add(500), Err(CueEditError::Full));
        assert_eq!(add(3020), Ok(Edited::default()));
    }

    #[test]
    fn a_dat_alone_keeps_hot_cues_a_to_c() {
        let dat = file(&[hot(1, 1000)], false);
        let done = apply(&dat, None, &CueEdit::Add { slot: 3, in_ms: 4000, out_ms: None, beat_loop: None }, COLORFUL).unwrap();
        assert_eq!(done.dat.unwrap(), file(&[hot(3, 4000), hot(1, 1000)], false).to_bytes());
        assert_eq!(done.ext, None);
    }

    #[test]
    fn clearing_a_doubled_slot_clears_both() {
        let cues = [hot(1, 2000), hot(1, 1000)];
        let (dat, ext, rows) = edited(&cues, &CueEdit::Delete { cues: vec![at(1, 1000), at(1, 2000)] });
        assert_is_export_of(&dat, &ext, &[]);
        assert_eq!(rows.len(), 1);
    }
}
