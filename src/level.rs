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

/// One channel's displayed state: its needle.
#[derive(Default)]
pub struct Channel {
    needle: Ballistics,
    shown: f64,
}

/// What one window measured for a channel, and the level now shown for it.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub shown: f64,
    pub db: f64,
    pub peak_db: f64,
}

impl Reading {
    pub const SILENT: Reading = Reading {
        shown: 0.0,
        db: f64::NEG_INFINITY,
        peak_db: f64::NEG_INFINITY,
    };
}

impl Channel {
    /// Reads `window` and moves the needle (falling by `fall` per call).
    pub fn step(&mut self, window: &Window, floor_db: f64, fall: f64) -> Reading {
        let (db, peak_db) = if window.is_empty() {
            (f64::NEG_INFINITY, f64::NEG_INFINITY)
        } else {
            (dbfs(window.rms()), dbfs(f64::from(window.peak())))
        };
        let shown = self.needle.step(normalise(db, floor_db), fall);
        self.shown = shown;
        Reading { shown, db, peak_db }
    }

    /// Fully decayed to the floor.
    pub fn is_idle(&self) -> bool {
        self.shown == 0.0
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

/// Colour of a bar cell at `position` 0..=1 along the bar from the centre out:
/// green, through amber at 0.65, to red at the far end.
pub fn ramp(position: f64) -> String {
    const STOPS: [(f64, (u8, u8, u8)); 3] = [
        (0.0, (0x4f, 0xd1, 0x8b)),
        (0.65, (0xff, 0xc0, 0x40)),
        (1.0, (0xff, 0x55, 0x55)),
    ];
    let l = position.clamp(0.0, 1.0);
    let hi = STOPS
        .iter()
        .position(|(at, _)| l <= *at)
        .unwrap_or(STOPS.len() - 1)
        .max(1);
    let ((a0, c0), (a1, c1)) = (STOPS[hi - 1], STOPS[hi]);
    let t = (l - a0) / (a1 - a0);
    let mix = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
    let (r, g, b) = (mix(c0.0, c1.0), mix(c0.1, c1.1), mix(c0.2, c1.2));
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The unlit part of a bar, and the dim `L`, `R` and `|` around it.
pub const TRACK: &str = "#143049";
pub const LABEL: &str = "#4a6275";

/// Left-aligned blocks, one to eight eighths of a cell wide.
pub const FILL: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

/// One cell of a bar: how many eighths of it are lit, counted from its inner edge, and
/// its centre position 0..=1 along the bar from the centre out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub eighths: usize,
    pub position: f64,
}

/// `n` cells for a 0..=1 level, innermost first.
pub fn cells(level: f64, n: usize) -> Vec<Cell> {
    let filled = level.clamp(0.0, 1.0) * n as f64;
    (0..n)
        .map(|i| Cell {
            eighths: ((filled - i as f64).clamp(0.0, 1.0) * 8.0).round() as usize,
            position: (i as f64 + 0.5) / n as f64,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let eighths = |l: f64| -> Vec<usize> { cells(l, 4).iter().map(|c| c.eighths).collect() };
        assert_eq!(eighths(0.0), [0, 0, 0, 0]);
        assert_eq!(eighths(0.5), [8, 8, 0, 0]);
        assert_eq!(eighths(0.375), [8, 4, 0, 0]);
        assert_eq!(eighths(1.0), [8, 8, 8, 8]);
        assert_eq!(eighths(9.0), [8, 8, 8, 8]);
        assert_eq!(eighths(0.03125), [1, 0, 0, 0]);
    }

    #[test]
    fn cell_positions_run_outward_from_the_centre() {
        let p: Vec<f64> = cells(0.0, 4).iter().map(|c| c.position).collect();
        assert_eq!(p, [0.125, 0.375, 0.625, 0.875]);
    }

    #[test]
    fn a_channel_reads_a_window_and_decays_to_idle() {
        let mut c = Channel::default();
        let mut w = Window::default();
        w.add_sample(i16::MAX);
        let r = c.step(&w, -60.0, 0.5);
        assert!(r.shown > 0.99 && !c.is_idle());
        let quiet = Window::default();
        assert!(c.step(&quiet, -60.0, 0.5).shown > 0.4);
        assert_eq!(c.step(&quiet, -60.0, 0.5).shown, 0.0);
        c.step(&quiet, -60.0, 0.5);
        c.step(&quiet, -60.0, 0.5);
        assert!(c.is_idle());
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
    fn ramp_runs_green_amber_red() {
        assert_eq!(ramp(0.0), "#4fd18b");
        assert_eq!(ramp(0.65), "#ffc040");
        assert_eq!(ramp(1.0), "#ff5555");
        assert_eq!(ramp(3.0), "#ff5555");
        assert_eq!(ramp(-1.0), "#4fd18b");
    }
}
