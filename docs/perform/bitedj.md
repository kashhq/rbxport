# What BiteDJ does with the FLX4

[Fork](../fork.md) · [Design](design.md) · [FLX4 MIDI reference](flx4-midi.md)

[BiteDJ](https://github.com/TeamDeckshark/bitedj) is the software on the
DeckShark, a standalone box for the FLX4: a fork of Mixxx 2.5.6 (C++/Qt, Linux
only, "distributed under the GNU General Public License v2.0"). Read
2026-12-28 at `main`, its FLX4 script last changed in `4fa62192`. Everything
below is from its source and README, [OBS BiteDJ mapping], not from hardware.

We borrow behaviour and protocol facts, not code: it is a script against
Mixxx's engine, and the parts that differ from Mixxx's mapping (our map's
source) are what is worth reading. If code is ever copied, check its licence
first: GPL v2 as stated there, against rbxport's GPL-2.0-or-later.

## Taken

- The position query (flx4-midi §5.1). We had Mixxx's mistake: the keep-alive
  does not make the controller report its knobs and faders.

## Worth taking, cheapest first

| BiteDJ | Ours today | What it needs |
| --- | --- | --- |
| CALL ◀ ▶ step through memory cues when no loop is on; with SHIFT they delete and store one | CALL halves and doubles only; SHIFT jumps 8 bars | Bridge only: upstream has `previousMemoryCue`, `nextMemoryCue`, `memoryCue`, `deleteMemoryCue`. The bridge must know whether a loop is on |
| RELOOP/EXIT with no loop yet starts a 4 beat loop | Runs `reloop` alone | Bridge only: `beatLoop4`; needs whether a loop is stored |
| Tempo range cycles 8, 10, 25, 50, 100 % on SHIFT + SYNC | Fixed ±6 % | Host only: `TEMPO_RANGE` becomes state, with soft takeover re-armed on a change |
| LOOP IN blinks while it waits for OUT | Steady | The LED model and a pending-loop flag |
| FILTER knobs, with soft takeover | Knob decoded, does nothing | A filter per channel in the mixer strip |
| Beat FX, LEFT/RIGHT stepping ⅛ to 4 beats | Not built | An effects engine, which rbxport has none of |

Beat FX CH SELECT, when we get there: the middle position has no message of
its own. The switch reports CH1 (0x94/0x10) and CH2 (0x95/0x11) separately and
the position comes from both together. This answers the open item in
flx4-midi §5.11.

## Different on purpose

- BiteDJ puts trims, EQs and faders under soft takeover, because its on-screen
  controls and four decks can disagree with the hardware. Ours follow the
  hardware at once: two decks, one physical mixer.
- It skips the position query while a deck plays, since the report would move
  the tempo. Our tempo sliders keep their soft takeover, so we always ask.
