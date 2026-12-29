//! A channel's FILTER knob: one control that is a low-pass to the left of
//! centre, a high-pass to the right, and nothing at all in the middle.
//!
//! Fork addition (`docs/fork.md`); upstream's strip has no filter. It sits
//! after the EQ and before the headphone tap, so a DJ can hear a filtered
//! deck in the headphones first.
//!
//! Both filters run all the time, whichever side the knob is on, and the knob
//! only fades one of them in. A filter switched on cold, or one swapped from
//! low-pass to high-pass, starts from a state that is not the music's and
//! thumps; one that has been following the music all along does not.
//!
//! **[ASSUME]** Every corner, the resonance and the size of the detent are
//! chosen, not measured: what rekordbox or a DJM does is not known here.

use super::flush;
use crate::smooth::Smoothed;

/// How far the knob moves off centre, as a share of its half turn, before it
/// does anything: a detent rarely rests on the exact middle value.
const DETENT: f32 = 0.02;
/// The share of the half turn, after the detent, over which a filter fades
/// in. Its corner is still at the edge of hearing there.
const FADE_IN: f32 = 0.05;

/// The low-pass corner, just off centre and fully left.
const LOW_PASS_HZ: (f32, f32) = (20_000.0, 80.0);
/// The high-pass corner, just off centre and fully right.
const HIGH_PASS_HZ: (f32, f32) = (20.0, 8_000.0);

/// The damping, 1/Q. A Butterworth's is √2; this has a slight peak, about
/// 1 dB, so a sweep can be heard moving without ringing.
const DAMPING: f32 = 1.0;

/// The corner `along` the way from the first to the second, 0 to 1, in equal
/// steps of pitch.
fn corner((from, to): (f32, f32), along: f32) -> f32 {
    from * (to / from).powf(along)
}

/// A state-variable filter's coefficients, by the trapezoidal rule: unlike a
/// biquad's, they can change every frame without the state blowing up.
#[derive(Debug, Clone, Copy)]
struct Corner {
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Corner {
    fn at(hz: f32, rate: f32) -> Self {
        // Kept under Nyquist, where the tangent runs away.
        let g = (std::f32::consts::PI * (hz / rate).clamp(1e-5, 0.47)).tan();
        let a1 = 1.0 / (1.0 + g * (g + DAMPING));
        let a2 = g * a1;
        Self { a1, a2, a3: g * a2 }
    }
}

/// One filter's memory, for one side of the stereo.
#[derive(Debug, Clone, Copy, Default)]
struct State {
    band: f32,
    low: f32,
}

impl State {
    /// The low-pass and the high-pass of `x`.
    fn run(&mut self, x: f32, corner: Corner) -> (f32, f32) {
        let ahead = x - self.low;
        let band = corner.a1 * self.band + corner.a2 * ahead;
        let low = self.low + corner.a2 * self.band + corner.a3 * ahead;
        self.band = flush(2.0 * band - self.band);
        self.low = flush(2.0 * low - self.low);
        (low, x - DAMPING * band - low)
    }
}

/// The filter as the callback owns it.
#[derive(Debug)]
pub(super) struct Filter {
    rate: f32,
    /// The knob, −1 fully left to 1 fully right.
    knob: Smoothed,
    /// The knob the coefficients below were worked out for.
    tuned: f32,
    low_pass: Corner,
    high_pass: Corner,
    /// How much of each filter is heard. Smoothed on their own, because a
    /// thrown knob crosses the whole of `FADE_IN` in half a millisecond. Both
    /// move alike, so while one hands over to the other they add up to at
    /// most 1.
    low_wet: Smoothed,
    high_wet: Smoothed,
    /// Those two, for the frame `step` was last called for.
    wet: (f32, f32),
    low_state: [State; 2],
    high_state: [State; 2],
}

impl Filter {
    pub(super) fn new(rate: u32) -> Self {
        let hz = rate as f32;
        Self {
            rate: hz,
            knob: Smoothed::new(0.0, rate),
            tuned: 0.0,
            low_pass: Corner::at(LOW_PASS_HZ.0, hz),
            high_pass: Corner::at(HIGH_PASS_HZ.0, hz),
            low_wet: Smoothed::new(0.0, rate),
            high_wet: Smoothed::new(0.0, rate),
            wet: (0.0, 0.0),
            low_state: [State::default(); 2],
            high_state: [State::default(); 2],
        }
    }

    /// Moves the knob towards `position`, 0 to 1, by one frame. Once a frame,
    /// before either side is run.
    pub(super) fn step(&mut self, position: f32) {
        let knob = self.knob.step(position * 2.0 - 1.0);
        let turned = ((knob.abs() - DETENT) / (1.0 - DETENT)).clamp(0.0, 1.0);
        // The side the knob is not on stays parked at its harmless end.
        let (left, right) = if knob < 0.0 { (turned, 0.0) } else { (0.0, turned) };
        let fade = |along: f32| (along / FADE_IN).min(1.0);
        self.wet = (self.low_wet.step(fade(left)), self.high_wet.step(fade(right)));
        // Exact: a knob that has arrived stops moving, and skips the tangents.
        if knob.to_bits() != self.tuned.to_bits() {
            self.tuned = knob;
            self.low_pass = Corner::at(corner(LOW_PASS_HZ, left), self.rate);
            self.high_pass = Corner::at(corner(HIGH_PASS_HZ, right), self.rate);
        }
    }

    /// One sample of one side, 0 or 1. At centre it is returned untouched.
    pub(super) fn run(&mut self, side: usize, x: f32) -> f32 {
        let (Some(low), Some(high)) = (self.low_state.get_mut(side), self.high_state.get_mut(side)) else { return x };
        let (lows, _) = low.run(x, self.low_pass);
        let (_, highs) = high.run(x, self.high_pass);
        // Exactly `x` when neither is heard, which is where the knob lives.
        x + self.wet.0 * (lows - x) + self.wet.1 * (highs - x)
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "untouched and silent are exact, and that is the assertion")]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn tone(hz: f32, rate: u32) -> impl Iterator<Item = f32> {
        (0..rate).map(move |i| (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin())
    }

    /// The peak of the second half of a second of `hz`, in dB, knob still.
    fn level(hz: f32, position: f32, rate: u32) -> f32 {
        let mut filter = Filter::new(rate);
        let mut peak = 0.0_f32;
        for (i, x) in tone(hz, rate).enumerate() {
            filter.step(position);
            let y = filter.run(0, x);
            if i as u32 > rate / 2 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * peak.log10()
    }

    #[test]
    fn the_middle_is_the_track_to_the_bit() {
        // The FLX4's centre, 0x2000 of 0x3FFF, is not exactly a half.
        for position in [0.5, 8_192.0 / 16_383.0, 0.495, 0.505] {
            let mut filter = Filter::new(RATE);
            for x in tone(440.0, RATE) {
                filter.step(position);
                assert_eq!(filter.run(0, x), x, "at {position}");
            }
        }
    }

    #[test]
    fn left_takes_the_highs_away_and_right_the_lows() {
        assert!(level(5_000.0, 0.0, RATE) < -60.0, "fully left let the highs through");
        assert!(level(40.0, 0.0, RATE) > -3.0, "fully left took the sub too");
        assert!(level(60.0, 1.0, RATE) < -60.0, "fully right let the lows through");
        assert!(level(15_000.0, 1.0, RATE) > -3.0, "fully right took the top too");
    }

    #[test]
    fn turning_further_only_ever_takes_more() {
        for (hz, side) in [(5_000.0, -0.5), (100.0, 0.5)] {
            let mut last = f32::INFINITY;
            // From where the corner has passed the tone, so its peak is behind.
            for turn in [0.6, 0.7, 0.8, 0.9, 1.0] {
                let now = level(hz, 0.5 + side * turn, RATE);
                assert!(now < last, "{hz} Hz rose to {now} dB from {last} at {turn}");
                last = now;
            }
        }
    }

    #[test]
    fn no_place_on_the_knob_boosts_more_than_the_resonance() {
        for step in 0..=20 {
            for hz in [50.0, 200.0, 1_000.0, 4_000.0, 12_000.0] {
                let position = step as f32 / 20.0;
                let db = level(hz, position, RATE);
                assert!(db < 1.5, "{hz} Hz at {position} came out at {db} dB");
            }
        }
    }

    #[test]
    fn throwing_the_knob_across_does_not_click() {
        // 0.02 a frame is as steep as a 140 Hz tone at full level: a bass
        // moving, not a click. The tone is 0.0071 of it; the rest is the fade
        // and the corner sweeping. Without the fade's own smoothing: 0.048.
        let mut filter = Filter::new(RATE);
        let mut last = 0.0;
        let mut worst = 0.0_f32;
        for (i, x) in tone(50.0, RATE).enumerate() {
            // End to end, thirty times in the second.
            filter.step(if (i / 1_470).is_multiple_of(2) { 0.0 } else { 1.0 });
            let y = filter.run(0, x);
            worst = worst.max((y - last).abs());
            last = y;
        }
        assert!(worst < 0.02, "a throw stepped the output by {worst}");
    }

    #[test]
    fn it_stays_finite_at_every_rate_and_goes_silent_after_the_music() {
        for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
            let mut filter = Filter::new(rate);
            let mut noise = 0x2545_F491_u32;
            for i in 0..rate {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                filter.step((i / 700 % 11) as f32 / 10.0);
                let y = filter.run(1, noise as f32 / u32::MAX as f32 * 2.0 - 1.0);
                assert!(y.abs() < 8.0, "{y} at {rate} Hz");
            }
            let mut y = 1.0;
            for _ in 0..rate * 2 {
                filter.step(0.0);
                y = filter.run(1, 0.0);
            }
            assert_eq!(y, 0.0, "a stopped deck still hums at {rate} Hz");
        }
    }
}
