# Guitar Amp

A simple, low-latency guitar amp in Rust: **Gain, Bass, Middle, Treble, Volume**, plus a noise
gate, cab-sim switch and bypass. Built for a Focusrite Scarlett 2i2 on Linux/PipeWire.
See [ARCHITECTURE.md](ARCHITECTURE.md) for the design.

## Play

1. Guitar into **Input 1**, press **INST**. **Direct Monitor OFF**. Headphones into the Scarlett.
2. Run it:

   ```sh
   cargo run --release            # or, after installing: guitar-amp / "Guitar Amp" in the app menu
   ```
3. Set the Scarlett's input gain so the app's **IN** meter peaks around −12…−6 dB when you dig in
   (the clip light / red hint means turn it down).

Controls: drag knobs up/down (or scroll), **Shift** for fine, **double-click** to reset,
**Space** toggles bypass. Settings are saved to `~/.config/guitar-amp/settings.toml`.

## Install

```sh
cargo install --path crates/amp-app
kbuildsycoca6   # KDE: refresh the app menu cache
sed "s|^Exec=guitar-amp|Exec=$HOME/.cargo/bin/guitar-amp|" packaging/guitar-amp.desktop \
  > ~/.local/share/applications/guitar-amp.desktop
```

## Options

```
guitar-amp --list-devices            # show audio devices
guitar-amp --buffer 64               # safer latency (default 32 ≈ 0.7 ms; raise if it crackles)
guitar-amp -i "Input 2" -o "Speakers"
guitar-amp --headless                # no window, prints levels
guitar-amp --offline di.wav out.wav  # process a recorded DI track with the saved settings
```
