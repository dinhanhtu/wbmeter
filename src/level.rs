// The maths of one meter reading: what a window of samples measures, how that
// maps to 0..=1, and how the displayed value falls back after a loud moment.
// No FFT: peak and RMS are one pass over the samples.

/// Loudness of one window: the mean square and the peak, in sample units (0..=32768).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    sum_sq: f64,
    peak: u32,
    n: u64,
}

impl Window {
    pub fn add_sample(&mut self, sample: i16) {
        let size = sample.unsigned_abs() as u32;
        self.peak = self.peak.max(size);
        self.sum_sq += f64::from(size) * f64::from(size);
        self.n += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Both windows as one: what a reading sees when it spans two ticks.
    pub fn merged(self, other: Window) -> Window {
        Window {
            sum_sq: self.sum_sq + other.sum_sq,
            peak: self.peak.max(other.peak),
            n: self.n + other.n,
        }
    }

    pub fn rms(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            (self.sum_sq / self.n as f64).sqrt()
        }
    }

    pub fn peak(&self) -> u32 {
        self.peak
    }
}

/// Splits an interleaved stereo s16le stream into a left and a right `Window`.
/// Chunk boundaries may fall anywhere, even inside a sample: the half sample and
/// the channel phase carry over, so left never leaks into right.
#[derive(Debug, Default)]
pub struct Stereo {
    left: Window,
    right: Window,
    low_byte: Option<u8>,
    next_is_right: bool,
}

impl Stereo {
    pub fn add_s16le(&mut self, bytes: &[u8]) {
        for &b in bytes {
            let Some(low) = self.low_byte.take() else {
                self.low_byte = Some(b);
                continue;
            };
            let sample = i16::from_le_bytes([low, b]);
            if self.next_is_right {
                self.right.add_sample(sample);
            } else {
                self.left.add_sample(sample);
            }
            self.next_is_right = !self.next_is_right;
        }
    }

    /// The windows collected so far, left then right; starts the next ones empty.
    pub fn take(&mut self) -> [Window; 2] {
        [
            std::mem::take(&mut self.left),
            std::mem::take(&mut self.right),
        ]
    }
}

/// How long the peak marker stays put after a new peak, then how fast it sinks (dB per second).
/// The same ballistics as centuryplay's VU view.
pub const PEAK_HOLD_MS: f64 = 1200.0;
pub const PEAK_FALL_DB_S: f64 = 18.0;

/// Time for the needle to climb from the floor to full scale. Without it a window that happens
/// to hold three of pw-cat's ~21 ms chunks instead of two jumps the bar.
pub const RISE_MS: f64 = 80.0;

/// One channel's displayed state: its needle and its held peak.
#[derive(Default)]
pub struct Channel {
    needle: Ballistics,
    shown: f64,
    peak: f64,
    hold_ms: f64,
}

/// What one window measured for a channel, and the level now shown for it.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub shown: f64,
    /// The held peak, 0..=1 like `shown` and never below it.
    pub peak: f64,
    pub db: f64,
    pub peak_db: f64,
}

impl Reading {
    pub const SILENT: Reading = Reading {
        shown: 0.0,
        peak: 0.0,
        db: f64::NEG_INFINITY,
        peak_db: f64::NEG_INFINITY,
    };
}

impl Channel {
    /// Reads `window` and moves the needle (falling by `fall` per call) and the peak marker
    /// (`dt_ms` is the time since the last call).
    pub fn step(&mut self, window: &Window, floor_db: f64, fall: f64, dt_ms: f64) -> Reading {
        let (db, peak_db) = if window.is_empty() {
            (f64::NEG_INFINITY, f64::NEG_INFINITY)
        } else {
            (dbfs(window.rms()), dbfs(f64::from(window.peak())))
        };
        let target = normalise(db, floor_db).min(self.shown + dt_ms / RISE_MS);
        let shown = self.needle.step(target, fall);
        self.shown = shown;

        let seen = normalise(peak_db, floor_db);
        if seen >= self.peak {
            self.peak = seen;
            self.hold_ms = PEAK_HOLD_MS;
        } else if self.hold_ms > 0.0 {
            self.hold_ms = (self.hold_ms - dt_ms).max(0.0);
        } else {
            self.peak = (self.peak - PEAK_FALL_DB_S / -floor_db * dt_ms / 1000.0).max(0.0);
        }
        self.peak = self.peak.max(shown);

        Reading {
            shown,
            peak: self.peak,
            db,
            peak_db,
        }
    }

    /// Needle and peak marker both decayed to the floor.
    pub fn is_idle(&self) -> bool {
        self.shown == 0.0 && self.peak == 0.0
    }
}

/// dB relative to full scale; digital silence is `f64::NEG_INFINITY`.
pub fn dbfs(sample_units: f64) -> f64 {
    20.0 * (sample_units / 32768.0).log10()
}

/// Maps dBFS onto 0..=1 between `floor_db` (negative) and 0 dBFS.
pub fn normalise(db: f64, floor_db: f64) -> f64 {
    if db.is_nan() {
        return 0.0;
    }
    ((db - floor_db) / -floor_db).clamp(0.0, 1.0)
}

/// A meter needle: rises at once, falls at a fixed rate so a short peak stays readable.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ballistics {
    level: f64,
}

impl Ballistics {
    /// `fall` is how much the needle drops this tick (1.0 = full scale).
    pub fn step(&mut self, target: f64, fall: f64) -> f64 {
        self.level = target.max(self.level - fall);
        self.level
    }
}

type Rgb = (u8, u8, u8);

/// Teal, through green and amber, to rose at the far end of a bar.
const STOPS: [(f64, Rgb); 5] = [
    (0.0, (0x2d, 0xd4, 0xbf)),
    (0.45, (0x4a, 0xde, 0x80)),
    (0.72, (0xfa, 0xcc, 0x15)),
    (0.88, (0xfb, 0x92, 0x3c)),
    (1.0, (0xfb, 0x71, 0x85)),
];

/// The dark base of an unlit segment, and how much of its own ramp colour an unlit segment
/// keeps, so the dark end of the scale still reads as amber and rose.
const TRACK_RGB: Rgb = (0x14, 0x30, 0x49);
const GHOST: f64 = 0.16;

fn ramp_rgb(position: f64) -> Rgb {
    let l = position.clamp(0.0, 1.0);
    let hi = STOPS
        .iter()
        .position(|(at, _)| l <= *at)
        .unwrap_or(STOPS.len() - 1)
        .max(1);
    let ((a0, c0), (a1, c1)) = (STOPS[hi - 1], STOPS[hi]);
    blend(c0, c1, (l - a0) / (a1 - a0))
}

fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let mix = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn hex((r, g, b): Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Colour of a segment that is `amount` (0..=1) lit: its ghost when dark, its ramp colour when
/// full, and a fade in between, so the end of a bar glides instead of stepping a cell at a time.
pub fn segment(position: f64, amount: f64) -> String {
    let on = ramp_rgb(position);
    let ghost = blend(TRACK_RGB, on, GHOST);
    hex(blend(ghost, on, amount.clamp(0.0, 1.0)))
}

/// The dim `L`, `R` and `|` around the bars.
pub const LABEL: &str = "#4a6275";
/// The peak marker: a whole segment in this near-white.
pub const PEAK: &str = "#f0f9ff";

/// Left-aligned blocks, one to eight eighths of a cell wide.
pub const FILL: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

/// One cell of a bar: how many eighths of it are lit, counted from its inner edge, its
/// centre position 0..=1 along the bar from the centre out, and, in the one cell that holds
/// the peak, where in it the peak is (0 at the inner edge, 1 at the outer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub eighths: usize,
    pub position: f64,
    pub marker: Option<f64>,
}

/// `n` cells for a 0..=1 level and a 0..=1 held peak (0 = no marker), innermost first.
pub fn cells(level: f64, peak: f64, n: usize) -> Vec<Cell> {
    let filled = level.clamp(0.0, 1.0) * n as f64;
    let marked = (peak > 0.0).then(|| {
        let at = peak.min(1.0) * n as f64;
        let i = (at as usize).min(n - 1);
        (i, (at - i as f64).min(1.0))
    });
    (0..n)
        .map(|i| Cell {
            eighths: ((filled - i as f64).clamp(0.0, 1.0) * 8.0).round() as usize,
            position: (i as f64 + 0.5) / n as f64,
            marker: marked.and_then(|(at, frac)| (at == i).then_some(frac)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp_hex(position: f64) -> String {
        hex(ramp_rgb(position))
    }

    fn s16(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn rms_and_peak_of_a_square_wave_are_its_amplitude() {
        let mut w = Window::default();
        for s in [16384, -16384, 16384, -16384] {
            w.add_sample(s);
        }
        assert_eq!(w.peak(), 16384);
        assert!((w.rms() - 16384.0).abs() < 1e-9);
        assert!((dbfs(w.rms()) + 6.0206).abs() < 1e-3);
    }

    #[test]
    fn the_most_negative_sample_does_not_overflow() {
        let mut w = Window::default();
        w.add_sample(i16::MIN);
        assert_eq!(w.peak(), 32768);
    }

    #[test]
    fn left_and_right_are_measured_apart() {
        let mut s = Stereo::default();
        // L is loud, R is quiet, interleaved.
        s.add_s16le(&s16(&[16384, 100, -16384, -100]));
        let [l, r] = s.take();
        assert_eq!((l.peak(), r.peak()), (16384, 100));
        let [l, r] = s.take();
        assert!(l.is_empty() && r.is_empty());
    }

    #[test]
    fn a_chunk_split_inside_a_sample_keeps_channels_apart() {
        let bytes = s16(&[16384, 100, 16384, 100]);
        let mut s = Stereo::default();
        // Cuts mid left sample, then mid right sample.
        s.add_s16le(&bytes[..1]);
        s.add_s16le(&bytes[1..6]);
        s.add_s16le(&bytes[6..]);
        let [l, r] = s.take();
        assert_eq!((l.peak(), r.peak()), (16384, 100));
    }

    #[test]
    fn cells_fill_innermost_first_in_eighths() {
        let eighths =
            |l: f64| -> Vec<usize> { cells(l, 0.0, 4).iter().map(|c| c.eighths).collect() };
        assert_eq!(eighths(0.0), [0, 0, 0, 0]);
        assert_eq!(eighths(0.5), [8, 8, 0, 0]);
        assert_eq!(eighths(0.375), [8, 4, 0, 0]);
        assert_eq!(eighths(1.0), [8, 8, 8, 8]);
        assert_eq!(eighths(9.0), [8, 8, 8, 8]);
        assert_eq!(eighths(0.03125), [1, 0, 0, 0]);
    }

    #[test]
    fn cell_positions_run_outward_from_the_centre() {
        let p: Vec<f64> = cells(0.0, 0.0, 4).iter().map(|c| c.position).collect();
        assert_eq!(p, [0.125, 0.375, 0.625, 0.875]);
    }

    #[test]
    fn the_peak_marks_one_cell_at_its_place_in_it() {
        let at = |peak: f64| -> Vec<Option<f64>> {
            cells(0.0, peak, 4).iter().map(|c| c.marker).collect()
        };
        assert_eq!(at(0.0), [None; 4]);
        let mid = at(0.6);
        assert_eq!((mid[0], mid[1], mid[3]), (None, None, None));
        assert!((mid[2].unwrap() - 0.4).abs() < 1e-9);
        // Full scale is the outer edge of the last cell, and louder is clamped to it.
        assert_eq!(at(1.0), [None, None, None, Some(1.0)]);
        assert_eq!(at(3.0), [None, None, None, Some(1.0)]);
    }

    #[test]
    fn a_channel_reads_a_window_and_decays_to_idle() {
        let mut c = Channel::default();
        let mut w = Window::default();
        w.add_sample(i16::MAX);
        // The needle climbs at most dt / RISE_MS per call: 50 ms of an 80 ms climb, then the rest.
        let r = c.step(&w, -60.0, 0.5, 50.0);
        assert!((r.shown - 50.0 / RISE_MS).abs() < 1e-9 && !c.is_idle());
        assert!(c.step(&w, -60.0, 0.5, 50.0).shown > 0.99);
        let quiet = Window::default();
        assert!(c.step(&quiet, -60.0, 0.5, 50.0).shown > 0.4);
        assert_eq!(c.step(&quiet, -60.0, 0.5, 50.0).shown, 0.0);
        // The needle is down, the peak marker is still held, so the channel is not idle.
        assert!(!c.is_idle());
        // Hold (1200 ms) then 18 dB/s of 60 dB: 0.3 per second, so 4 s from full scale to the floor.
        for _ in 0..(24 + 80) {
            c.step(&quiet, -60.0, 0.5, 50.0);
        }
        assert!(c.is_idle());
    }

    #[test]
    fn the_peak_is_held_then_sinks_and_never_drops_below_the_needle() {
        let mut c = Channel::default();
        let mut loud = Window::default();
        loud.add_sample(i16::MAX);
        let quiet = Window::default();
        assert!(c.step(&loud, -60.0, 0.001, 50.0).peak > 0.99);
        // Held for the whole 1200 ms (24 ticks of 50 ms), then it starts to sink.
        for _ in 0..24 {
            assert!(c.step(&quiet, -60.0, 0.001, 50.0).peak > 0.99);
        }
        let falling = c.step(&quiet, -60.0, 0.001, 50.0).peak;
        assert!((falling - (1.0 - 0.3 * 0.05)).abs() < 0.001, "{falling}");
        // A needle slower than the marker keeps the marker above it.
        let mut slow = Channel::default();
        slow.step(&loud, -60.0, 0.0001, 50.0);
        for _ in 0..200 {
            let r = slow.step(&quiet, -60.0, 0.0001, 50.0);
            assert!(r.peak >= r.shown);
        }
    }

    #[test]
    fn an_empty_window_reads_as_silence() {
        let w = Window::default();
        assert!(w.is_empty());
        assert_eq!(normalise(dbfs(w.rms()), -60.0), 0.0);
    }

    #[test]
    fn normalise_spans_the_floor_to_full_scale() {
        assert_eq!(normalise(0.0, -60.0), 1.0);
        assert_eq!(normalise(-30.0, -60.0), 0.5);
        assert_eq!(normalise(-90.0, -60.0), 0.0);
        assert_eq!(normalise(6.0, -60.0), 1.0);
    }

    #[test]
    fn the_needle_jumps_up_and_falls_by_a_fixed_step() {
        let mut b = Ballistics::default();
        assert_eq!(b.step(0.9, 0.1), 0.9);
        assert!((b.step(0.0, 0.1) - 0.8).abs() < 1e-12);
        assert!((b.step(0.0, 0.1) - 0.7).abs() < 1e-12);
        assert_eq!(b.step(0.95, 0.1), 0.95);
    }

    #[test]
    fn the_needle_never_falls_below_zero() {
        let mut b = Ballistics::default();
        b.step(0.05, 0.1);
        assert_eq!(b.step(0.0, 0.1), 0.0);
    }

    #[test]
    fn ramp_runs_teal_green_amber_rose() {
        assert_eq!(ramp_hex(0.0), "#2dd4bf");
        assert_eq!(ramp_hex(0.45), "#4ade80");
        assert_eq!(ramp_hex(0.72), "#facc15");
        assert_eq!(ramp_hex(1.0), "#fb7185");
        assert_eq!(ramp_hex(3.0), "#fb7185");
        assert_eq!(ramp_hex(-1.0), "#2dd4bf");
    }

    #[test]
    fn a_segment_fades_from_a_tinted_ghost_to_its_ramp_colour() {
        assert_eq!(segment(0.72, 1.0), ramp_hex(0.72));
        assert_eq!(segment(0.72, 2.0), ramp_hex(0.72));
        let ghost = segment(0.72, 0.0);
        assert_ne!(ghost, ramp_hex(0.72));
        assert_ne!(segment(0.72, 0.5), ghost);
        // The dark end of the scale keeps a hint of its own colour: amber's ghost is not rose's.
        assert_ne!(segment(0.72, 0.0), segment(1.0, 0.0));
    }
}
