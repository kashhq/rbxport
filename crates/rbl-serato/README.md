# rbl-serato

Reads a Serato library: `_Serato_/database V2` and `Subcrates/*.crate`
(`library`), and the cues, loops and beat grid in an audio file's own tags
(`tags`). Read-only: nothing here opens a file for writing.

Formats and where each fact came from: `docs/perform/serato-format.md`.

`SERATO_FILES=<list> cargo test -p rbl-serato --test real_files -- --ignored --nocapture`
checks the tag reader against real files, one path a line. It reads them only
and prints counts, never names.
