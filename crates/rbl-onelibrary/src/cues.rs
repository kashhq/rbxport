//! A stick cue edit, repeated in the `cue` rows of an existing
//! `exportLibrary.db`.
//!
//! The analysis files are what a deck shows; these rows sit beside them, and
//! a track may have none. rekordbox 7.3.0 exported two uncoloured hot cues
//! with no row for either, and a CDJ-3000 drew both from the `.EXT`
//! (`docs/reference/usb-export-db.md`, "Cue record tables"). So a track
//! without rows is left without: [ASSUME] a single row there could make a
//! player take the table as the whole list and hide the track's other cues.

use std::collections::BTreeSet;
use std::path::Path;

use rbl_anlz::cue_edit::{kind_of_slot, CueRef, RowChange};
use rusqlite::params;

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirrored {
    /// The table has nothing to say about these cues; the file is as it was.
    Untouched,
    Changed,
    /// A Hot Cue Bank on the stick uses one of the cues. Nothing was written.
    BankHeld,
}

struct Row {
    id: i64,
    kind: Option<i64>,
    in_usec: Option<i64>,
    out_usec: Option<i64>,
}

impl Row {
    /// A hot cue is its slot. A memory cue is its points, to the millisecond
    /// the analysis files have; Kind 4 is the Active Loop, also a memory cue.
    fn is(&self, cue: CueRef) -> bool {
        if cue.slot != 0 { return self.in_slot(cue.slot); }
        let near = |usec: Option<i64>, ms: u32| usec.is_some_and(|usec| (usec - i64::from(ms) * 1000).abs() <= 1000);
        matches!(self.kind, Some(0 | 4)) && near(self.in_usec, cue.in_ms) && match cue.out_ms {
            Some(out) => near(self.out_usec, out),
            None => self.out_usec.is_none_or(|out| out <= 0),
        }
    }

    fn in_slot(&self, slot: u32) -> bool {
        slot != 0 && kind_of_slot(slot).is_some_and(|kind| self.kind == Some(i64::from(kind)))
    }
}

/// Repeats `changes` in one track's rows. `path` must be a private copy: on
/// an error it may be left half written.
pub fn mirror(path: &Path, content_id: u32, changes: &[RowChange]) -> Result<Mirrored> {
    let mut conn = crate::playlists::open_read_write(path)?;
    let tx = conn.transaction()?;
    let rows: Vec<Row> = tx
        .prepare("SELECT cue_id, kind, inUsec, outUsec FROM cue WHERE content_id = ?1 ORDER BY cue_id")?
        .query_map([content_id], |r| Ok(Row { id: r.get(0)?, kind: r.get(1)?, in_usec: r.get(2)?, out_usec: r.get(3)? }))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() { return Ok(Mirrored::Untouched); }

    // Every row is found before any is written: a move renumbers A to B
    // while B goes to C, and the second must not find the first.
    let found: Vec<(&RowChange, Vec<i64>)> = changes.iter().map(|change| {
        let ids = |matches: &dyn Fn(&Row) -> bool| rows.iter().filter(|row| matches(row)).map(|row| row.id).collect::<Vec<_>>();
        let one_cue = |cue: CueRef| {
            let mut ids = ids(&|row| row.is(cue));
            if cue.slot == 0 { ids.truncate(1); }
            ids
        };
        (change, match change {
            RowChange::Insert(_) => Vec::new(),
            RowChange::Delete(cue) | RowChange::Colour { cue, .. } | RowChange::Comment { cue, .. } => one_cue(*cue),
            RowChange::Slot { from, .. } => ids(&|row| row.in_slot(*from)),
        })
    }).collect();

    let has_banks: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'hotCueBankList_cue')", [], |r| r.get(0))?;
    if has_banks {
        let banked: BTreeSet<i64> = tx.prepare("SELECT cue_id FROM hotCueBankList_cue WHERE cue_id IS NOT NULL")?
            .query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        if found.iter().flat_map(|(_, ids)| ids).any(|id| banked.contains(id)) { return Ok(Mirrored::BankHeld); }
    }

    let mut written = 0;
    for (change, ids) in found {
        if let RowChange::Insert(cue) = change {
            // The columns and values `build::ExportBuilder::replace_cues` writes.
            let frames = |ms: u32| i64::from(ms) * 150 / 1000;
            written += tx.execute(
                "INSERT INTO cue (content_id,kind,colorTableIndex,cueComment,isActiveLoop,beatLoopNumerator,beatLoopDenominator,inUsec,outUsec,in150FramePerSec,out150FramePerSec)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![content_id, cue.kind, cue.color_code, cue.comment, cue.active_loop, cue.loop_numerator, cue.loop_denominator,
                    i64::from(cue.time_ms) * 1000, cue.loop_time_ms.map_or(-1, |v| i64::from(v) * 1000),
                    frames(cue.time_ms), cue.loop_time_ms.map_or(-1, frames)],
            )?;
        }
        for id in ids {
            written += match change {
                RowChange::Insert(_) => 0,
                RowChange::Delete(_) => tx.execute("DELETE FROM cue WHERE cue_id = ?1", [id])?,
                RowChange::Slot { to, .. } => tx.execute("UPDATE cue SET kind = ?1 WHERE cue_id = ?2", params![kind_of_slot(*to), id])?,
                RowChange::Colour { code, .. } => tx.execute("UPDATE cue SET colorTableIndex = ?1 WHERE cue_id = ?2", params![code, id])?,
                RowChange::Comment { comment, .. } => tx.execute("UPDATE cue SET cueComment = ?1 WHERE cue_id = ?2", params![comment, id])?,
            };
        }
    }
    if written == 0 { return Ok(Mirrored::Untouched); }
    tx.commit()?;
    Ok(Mirrored::Changed)
}
