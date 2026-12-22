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
    /// Adds little-endian signed 16-bit samples, any channel count. A trailing odd byte is ignored.
    pub fn add_s16le(&mut self, bytes: &[u8]) {
        for pair in bytes.as_chunks::<2>().0 {
            let size = i16::from_le_bytes(*pair).unsigned_abs() as u32;
            self.peak = self.peak.max(size);
            self.sum_sq += f64::from(size) * f64::from(size);
            self.n += 1;
        }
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

/// Bar colour for a 0..=1 level: green, through amber at 0.65, to red at full scale.
/// A bar at the floor is dim instead, so silence does not read as "quiet but green".
pub fn colour(level: f64) -> String {
    const DIM: (u8, u8, u8) = (0x4a, 0x62, 0x75);
    const STOPS: [(f64, (u8, u8, u8)); 3] = [
        (0.0, (0x4f, 0xd1, 0x8b)),
        (0.65, (0xff, 0xc0, 0x40)),
        (1.0, (0xff, 0x55, 0x55)),
    ];
    let l = level.clamp(0.0, 1.0);
    let (r, g, b) = if l < 0.02 {
        DIM
    } else {
        let hi = STOPS
            .iter()
            .position(|(at, _)| l <= *at)
            .unwrap_or(STOPS.len() - 1)
            .max(1);
        let ((a0, c0), (a1, c1)) = (STOPS[hi - 1], STOPS[hi]);
        let t = (l - a0) / (a1 - a0);
        let mix = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
        (mix(c0.0, c1.0), mix(c0.1, c1.1), mix(c0.2, c1.2))
    };
    format!("#{r:02x}{g:02x}{b:02x}")
}

const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// One bar glyph for a 0..=1 level.
pub fn glyph(level: f64) -> char {
    let at = (level.clamp(0.0, 1.0) * (GLYPHS.len() - 1) as f64).round() as usize;
    GLYPHS[at]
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
        w.add_s16le(&s16(&[16384, -16384, 16384, -16384]));
        assert_eq!(w.peak(), 16384);
        assert!((w.rms() - 16384.0).abs() < 1e-9);
        assert!((dbfs(w.rms()) + 6.0206).abs() < 1e-3);
    }

    #[test]
    fn the_most_negative_sample_does_not_overflow() {
        let mut w = Window::default();
        w.add_s16le(&s16(&[i16::MIN]));
        assert_eq!(w.peak(), 32768);
    }

    #[test]
    fn an_odd_trailing_byte_is_ignored_not_misread() {
        let mut w = Window::default();
        let mut bytes = s16(&[100, 100]);
        bytes.push(0xff);
        w.add_s16le(&bytes);
        assert_eq!(w.peak(), 100);
        assert!(!w.is_empty());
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
    fn colour_runs_green_amber_red_and_floor_is_dim() {
        assert_eq!(colour(0.0), "#4a6275");
        assert_ne!(colour(0.02), colour(0.0));
        assert_eq!(colour(0.65), "#ffc040");
        assert_eq!(colour(1.0), "#ff5555");
        assert_eq!(colour(3.0), "#ff5555");
        // Just above the floor is still essentially the green stop.
        assert!(colour(0.03).starts_with("#5"));
    }

    #[test]
    fn glyph_covers_both_ends() {
        assert_eq!(glyph(0.0), '▁');
        assert_eq!(glyph(1.0), '█');
        assert_eq!(glyph(7.0), '█');
        assert_eq!(glyph(-1.0), '▁');
    }
}
