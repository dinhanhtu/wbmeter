// wbmeter: a level meter for waybar without cava.
//
// One `pw-cat` records the default sink's monitor, passive, so it never keeps an
// idle sink awake. It is asked for the graph's own 48 kHz stereo: no resampling,
// and its 4 KiB pipe writes then arrive every ~21 ms (8 kHz mono would batch them
// into 256 ms). Each window gets a peak and an RMS per channel (no FFT) and
// a line of waybar JSON, a left and a right VU bar, is printed only when it changed.
// Silent ticks print an empty text, so the applet hides the meter.
// While nothing plays the process blocks on the pipe and wakes no timer.

mod level;

extern "C" {
    fn prctl(option: i32, arg2: u64, ...) -> i32;
}
const PR_SET_PDEATHSIG: i32 = 1;
const SIGTERM: u64 = 15;

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use level::{cells, Cell, Channel, Reading, Stereo, Window, FILL, LABEL, PEAK};

const USAGE: &str = "\
wbmeter [options]   waybar custom module: left and right VU bars, centre-out (exec, return-type json)

  --target NAME|ID   sink or node to meter (default: the default sink)
  --bars N           cells per channel bar, 1-64 (default 8)
  --interval MS      one reading per MS, 20-1000 (default 25)
  --floor DB         dBFS shown as an empty bar, -90 to -20 (default -60)
  --fall MS          time for the bars to fall from full scale (default 600)
  --plain            no colours: bars are plain text, not Pango markup
  -h, --help         this text";

struct Opts {
    target: Option<String>,
    bars: usize,
    interval: Duration,
    floor_db: f64,
    fall_ms: f64,
    colour: bool,
}

fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        target: None,
        bars: 8,
        interval: Duration::from_millis(25),
        floor_db: -60.0,
        fall_ms: 600.0,
        colour: true,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--target" => o.target = Some(value("--target")?),
            "--bars" => o.bars = number(&value("--bars")?, "--bars", 1.0, 64.0)? as usize,
            "--interval" => {
                o.interval =
                    Duration::from_millis(
                        number(&value("--interval")?, "--interval", 20.0, 1000.0)? as u64,
                    )
            }
            "--floor" => o.floor_db = number(&value("--floor")?, "--floor", -90.0, -20.0)?,
            "--plain" => o.colour = false,
            "--fall" => o.fall_ms = number(&value("--fall")?, "--fall", 50.0, 10_000.0)?,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

fn number(text: &str, name: &str, min: f64, max: f64) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(v) if (min..=max).contains(&v) => Ok(v),
        _ => Err(format!(
            "{name} must be a number from {min} to {max}, got {text:?}"
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let opts = match parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("wbmeter: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Leave the bar empty rather than frozen on the last reading.
            emit(&Line::off(&e));
            eprintln!("wbmeter: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(o: &Opts) -> Result<(), String> {
    let mut cmd = Command::new("pw-cat");
    cmd.args([
        "--record",
        "--raw",
        "--format",
        "s16",
        "--rate",
        "48000",
        "--channels",
        "2",
        "--latency",
        "20ms",
    ])
    .args(["-P", "stream.capture.sink=true", "-P", "node.passive=true"])
    .args(["-P", "node.name=wbmeter", "-P", "media.name=wbmeter"]);
    if let Some(t) = &o.target {
        cmd.args(["--target", t]);
    }
    // pw-cat is passive: while nothing plays it writes nothing, so it would never see a
    // closed pipe. Have the kernel stop it when wbmeter dies (waybar reload, SIGKILL).
    // SAFETY: prctl is async-signal-safe and runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            prctl(PR_SET_PDEATHSIG, SIGTERM);
            Ok(())
        });
    }
    let mut child = cmd
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start pw-cat: {e}"))?;
    let mut pipe = child.stdout.take().ok_or("pw-cat has no stdout")?;

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let tick_ms = o.interval.as_secs_f64() * 1000.0;
    let fall = tick_ms / o.fall_ms;
    let mut channels = [Channel::default(), Channel::default()];
    let mut stereo = Stereo::default();
    let mut last_windows = [Window::default(); 2];
    // Start hidden: the first line reports silence, so the meter shows only with audio.
    let mut last = Line::level(&[Reading::SILENT; 2], o.bars, o.colour).json();
    emit_json(&last);
    let mut idle = true;
    let mut deadline = Instant::now() + o.interval;

    loop {
        // Fully decayed and nothing arriving: block until audio shows up again, so an
        // idle desktop costs no timer wakeups.
        let got = if idle {
            match rx.recv() {
                Ok(c) => {
                    deadline = Instant::now() + o.interval;
                    Some(c)
                }
                Err(_) => return Err(gone(&mut child)),
            }
        } else {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(gone(&mut child)),
            }
        };
        if let Some(chunk) = got {
            stereo.add_s16le(&chunk);
            idle = false;
        }
        if Instant::now() < deadline {
            continue;
        }
        deadline += o.interval;
        if deadline < Instant::now() {
            deadline = Instant::now() + o.interval;
        }

        // Each reading spans this tick and the last: two or three of pw-cat's chunks every time.
        let now = stereo.take();
        let [left, right] = [
            last_windows[0].merged(now[0]),
            last_windows[1].merged(now[1]),
        ];
        last_windows = now;
        let readings = [
            channels[0].step(&left, o.floor_db, fall, tick_ms),
            channels[1].step(&right, o.floor_db, fall, tick_ms),
        ];
        idle = channels.iter().all(Channel::is_idle);

        let line = Line::level(&readings, o.bars, o.colour);
        let json = line.json();
        if json != last {
            emit_json(&json);
            last = json;
        }
    }
}

fn gone(child: &mut std::process::Child) -> String {
    let _ = child.kill();
    let status = child.wait().map(|s| s.to_string()).unwrap_or_default();
    format!("pw-cat ended ({status})")
}

struct Line {
    text: String,
    class: &'static str,
    percentage: u32,
    tooltip: String,
}

impl Line {
    /// `bars` is the cell count of each channel's bar; the class and percentage follow the louder one.
    fn level(readings: &[Reading; 2], bars: usize, colour: bool) -> Line {
        let loudest = readings[0].shown.max(readings[1].shown);
        // Silent emits no text so waybar and quickshell hide the meter; the fixed line
        // also keeps quiet-but-audible ticks from reprinting a changing tooltip.
        if loudest < 0.02 {
            return Line {
                text: String::new(),
                class: "silent",
                percentage: 0,
                tooltip: String::new(),
            };
        }
        let class = match loudest {
            l if l < 0.5 => "low",
            l if l < 0.8 => "mid",
            _ => "high",
        };
        let side = |name: &str, r: &Reading| {
            if r.db.is_finite() {
                format!("{name} {:.0} dBFS RMS, peak {:.0} dBFS", r.db, r.peak_db)
            } else {
                format!("{name} silence")
            }
        };
        let tooltip = format!(
            "{}\n{}",
            side("Left", &readings[0]),
            side("Right", &readings[1])
        );
        let label = |s: &str| {
            if colour {
                format!("<span foreground=\"{LABEL}\">{s}</span>")
            } else {
                s.to_string()
            }
        };
        // Both bars grow away from the centre: the right one reads left to right, the
        // left one is built innermost-first and then reversed.
        let left: String = cells(readings[0].shown, readings[0].peak, bars)
            .iter()
            .rev()
            .map(|c| cell_markup(c, true, colour))
            .collect();
        let right: String = cells(readings[1].shown, readings[1].peak, bars)
            .iter()
            .map(|c| cell_markup(c, false, colour))
            .collect();
        Line {
            text: format!(
                "{left} {} {} {} {right}",
                label("L"),
                label("|"),
                label("R")
            ),
            class,
            percentage: (loudest * 100.0).round() as u32,
            tooltip,
        }
    }

    fn off(reason: &str) -> Line {
        Line {
            text: String::new(),
            class: "off",
            percentage: 0,
            tooltip: reason.to_string(),
        }
    }

    fn json(&self) -> String {
        format!(
            "{{\"text\":\"{}\",\"class\":\"{}\",\"percentage\":{},\"tooltip\":\"{}\"}}",
            escape(&self.text),
            self.class,
            self.percentage,
            escape(&self.tooltip)
        )
    }
}

/// One cell of a bar. Coloured, a cell is a half-block segment with a gap beside it (the
/// bar reads as separate LEDs): dark, lit, or fading in as the level reaches it, and the held
/// peak is one near-white segment. Plain text has no colour to fade with, so it fills the
/// cell in eighths and marks the peak with a thin line.
fn cell_markup(c: &Cell, mirrored: bool, colour: bool) -> String {
    let k = c.eighths.min(8);
    if colour {
        let glyph = if mirrored { '▐' } else { '▌' };
        let ink = if c.marker.is_some() {
            PEAK.to_string()
        } else {
            level::segment(c.position, k as f64 / 8.0)
        };
        return format!("<span foreground=\"{ink}\">{glyph}</span>");
    }
    if let Some(frac) = c.marker {
        // A line against the inner edge of the cell for the first half of it, against the outer
        // edge for the rest.
        let left_edge = (frac < 0.5) != mirrored;
        return if left_edge { '▌' } else { '▐' }.to_string();
    }
    match (k, mirrored) {
        (0, _) => '▁',
        (k, false) => FILL[k - 1],
        (7..=8, true) => '█',
        (3..=6, true) => '▐',
        (_, true) => '▕',
    }
    .to_string()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn emit(line: &Line) {
    emit_json(&line.json());
}

fn emit_json(json: &str) {
    let mut out = std::io::stdout().lock();
    // A closed pipe means waybar went away; stop quietly.
    if writeln!(out, "{json}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_follow_the_default_sink() {
        let o = parse_args(&[]).unwrap();
        assert!(o.target.is_none());
        assert_eq!(o.bars, 8);
        assert_eq!(o.interval, Duration::from_millis(25));
    }

    #[test]
    fn a_bad_or_missing_value_is_refused() {
        assert!(parse_args(&args(&["--bars", "0"])).is_err());
        assert!(parse_args(&args(&["--bars", "x"])).is_err());
        assert!(parse_args(&args(&["--interval", "5"])).is_err());
        assert!(parse_args(&args(&["--floor", "-10"])).is_err());
        assert!(parse_args(&args(&["--target"])).is_err());
        assert!(parse_args(&args(&["--nope"])).is_err());
    }

    #[test]
    fn json_escapes_what_would_break_it() {
        let l = Line {
            text: "a\"b\\c\n".into(),
            class: "low",
            percentage: 3,
            tooltip: "t".into(),
        };
        assert_eq!(
            l.json(),
            "{\"text\":\"a\\\"b\\\\c\\u000a\",\"class\":\"low\",\"percentage\":3,\"tooltip\":\"t\"}"
        );
    }

    #[test]
    fn silence_hides_the_meter() {
        let l = Line::level(&[Reading::SILENT; 2], 4, false);
        assert_eq!(
            (l.class, l.percentage, l.text.as_str(), l.tooltip.as_str()),
            ("silent", 0, "", "")
        );
        // A held peak does not keep the meter on screen once the needle is silent.
        let decaying = Reading {
            shown: 0.01,
            peak: 0.9,
            db: f64::NEG_INFINITY,
            peak_db: -6.0,
        };
        let l = Line::level(&[decaying; 2], 4, true);
        assert_eq!((l.class, l.text.as_str()), ("silent", ""));
    }

    #[test]
    fn each_channel_has_its_own_bar_and_the_louder_sets_the_class() {
        let loud = Reading {
            shown: 1.0,
            peak: 0.0,
            db: -1.0,
            peak_db: 0.0,
        };
        let quiet = Reading {
            shown: 0.25,
            peak: 0.0,
            db: -45.0,
            peak_db: -40.0,
        };
        let l = Line::level(&[quiet, loud], 4, false);
        assert_eq!(l.text, "▁▁▁█ L | R ████");
        assert_eq!((l.class, l.percentage), ("high", 100));
        assert!(l.tooltip.starts_with("Left -45 dBFS RMS"));
        assert!(l.tooltip.contains("\nRight -1 dBFS RMS"));
    }

    #[test]
    fn coloured_text_is_pango_spans_with_a_dim_track() {
        let quiet = Reading {
            shown: 0.05,
            peak: 0.0,
            db: -55.0,
            peak_db: -50.0,
        };
        let l = Line::level(&[quiet; 2], 2, true);
        assert!(l
            .text
            .contains(&format!("<span foreground=\"{LABEL}\">|</span>")));
        // 2 + 2 track cells, and the L, |, R labels.
        assert_eq!(l.text.matches("<span").count(), 2 + 2 + 3);
    }

    #[test]
    fn a_coloured_cell_is_a_segment_that_fades_in_and_faces_the_centre() {
        let full = Reading {
            shown: 1.0,
            peak: 0.0,
            db: -1.0,
            peak_db: -1.0,
        };
        let l = Line::level(&[full; 2], 1, true);
        let ink = level::segment(0.5, 1.0);
        // The left bar's segment hugs the right edge of its cell, the right bar's the left.
        assert!(
            l.text
                .starts_with(&format!("<span foreground=\"{ink}\">▐</span>")),
            "{}",
            l.text
        );
        assert!(
            l.text
                .ends_with(&format!("<span foreground=\"{ink}\">▌</span>")),
            "{}",
            l.text
        );
        let at = |amount: f64| {
            cell_markup(
                &Cell {
                    eighths: (amount * 8.0) as usize,
                    position: 0.5,
                    marker: None,
                },
                false,
                true,
            )
        };
        assert_ne!(at(0.0), at(0.5));
        assert_ne!(at(0.5), at(1.0));
    }

    #[test]
    fn plain_left_cells_use_right_aligned_blocks() {
        let c = |eighths| Cell {
            eighths,
            position: 0.5,
            marker: None,
        };
        assert_eq!(cell_markup(&c(8), true, false), "█");
        assert_eq!(cell_markup(&c(4), true, false), "▐");
        assert_eq!(cell_markup(&c(1), true, false), "▕");
        assert_eq!(cell_markup(&c(4), false, false), "▌");
    }

    #[test]
    fn the_peak_marker_is_a_thin_line_on_the_nearer_edge_of_its_cell() {
        let at = |frac: f64| Cell {
            eighths: 0,
            position: 0.5,
            marker: Some(frac),
        };
        // Right bar grows left to right: first half of the cell is its left edge.
        assert_eq!(cell_markup(&at(0.2), false, false), "▌");
        assert_eq!(cell_markup(&at(0.8), false, false), "▐");
        // Left bar is the mirror image.
        assert_eq!(cell_markup(&at(0.2), true, false), "▐");
        assert_eq!(cell_markup(&at(0.8), true, false), "▌");
        // Coloured: the whole segment, in the peak colour.
        for frac in [0.2, 0.8] {
            assert_eq!(
                cell_markup(&at(frac), false, true),
                format!("<span foreground=\"{PEAK}\">▌</span>")
            );
        }
    }

    #[test]
    fn a_held_peak_beyond_the_bar_is_drawn_in_the_peak_colour() {
        let r = Reading {
            shown: 0.25,
            peak: 0.9,
            db: -45.0,
            peak_db: -6.0,
        };
        let l = Line::level(&[r, r], 4, true);
        assert_eq!(l.text.matches(PEAK).count(), 2, "{}", l.text);
        // One span per cell, 4 on each side; plus the L, | and R labels.
        assert_eq!(l.text.matches("<span").count(), 2 * 4 + 3);
        let plain = Line::level(&[r, r], 4, false);
        assert_eq!(plain.text, "▌▁▁█ L | R █▁▁▐");
    }
}
