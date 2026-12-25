# wbmeter

A stereo level meter for [waybar](https://github.com/Alexays/Waybar) without cava: two VU bars around a centre divider (`xxxx L | R xxxx`), both growing outward, each coloured green to red along its length.

Same idea as the Raspberry Pi dashboard's meter: measure peak and RMS of audio
that is already flowing, instead of running a second analyser. No FFT, no
spectrum, no extra node in your filter chain.

- One passive `pw-cat` monitor stream on the default sink. It never wakes an
  idle sink, and delivers nothing while nothing plays.
- Silent and fully decayed: the process blocks on the pipe, no timer wakeups.
- Prints one line of waybar JSON only when the value changes (default 25 ms
  steps, bars fall over 600 ms). Each channel is measured separately.
- Silent: prints an empty text, so waybar hides the meter until audio plays.
- Each bar is a row of LED-like segments: teal through green and amber to rose, unlit ones faintly tinted with their zone, and the segment at the level fading in smoothly. A near-white segment marks the loudest recent peak: held 1.2 s,
  then sinks at 18 dB/s, like the meter in centuryplay.

Needs `pw-cat` (PipeWire) on `PATH`.

## Waybar

```jsonc
"custom/meter": {
    "exec": "wbmeter --bars 8",
    "return-type": "json",
    "format": "{}",
    "tooltip": true
}
```

Classes: `low`, `mid`, `high`, and `off` (pw-cat ended; wbmeter exits 1,
waybar restarts it if `restart-interval` is set). When silent the text is empty,
so the module hides; the class is still reported as `silent`.

```css
#custom-meter.high { color: #ff5555; }
```

## Options

```
--target NAME|ID   sink or node to meter (default: the default sink)
--bars N           cells per channel bar, 1-64 (default 8)
--interval MS      one reading per MS, 20-1000 (default 25)
--floor DB         dBFS shown as an empty bar, -90 to -20 (default -60)
--fall MS          time for the bars to fall from full scale (default 600)
--plain            no colours: plain text, not Pango markup
```

`cargo build --release`, then copy `target/release/wbmeter` onto `PATH`.
