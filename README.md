# Simple Amp

A simple, low-latency guitar amp simulator for Linux, written in Rust.
Plug in your guitar, open the app, play.

![Simple Amp screenshot](docs/screenshot.png)

- **Five knobs:** Gain, Bass, Middle, Treble, Volume. Also **Clean / Distortion channels**, reverb,
  a noise gate, a cab-sim switch, bypass, a **built-in tuner**, a **metronome** and a **recorder**.
- **Low latency:** talks to PipeWire directly. Uses a 32-frame buffer by default, about 2 ms
  inside the app.
- **Sounds smooth when driven hard:** two asymmetric soft-clip stages, 4× oversampled to avoid
  aliasing fizz.
- **Remembers your sound:** settings are saved and restored on the next launch.
- **Works without a guitar:** an offline mode runs a recorded DI track through the amp.

Built and tested with a **Focusrite Scarlett 2i2 (3rd gen)**, which it detects automatically.
Any audio interface PipeWire can see will work (see [Other interfaces](#other-interfaces)).

## Requirements

- **Linux with PipeWire** (the default on most current distros).
- **Rust 1.95+** ([rustup.rs](https://rustup.rs)).
- **Build dependencies:** PipeWire and ALSA development headers, plus `clang` (the PipeWire
  bindings are generated with bindgen).

| Distro | Command |
|---|---|
| Arch / CachyOS / Manjaro | `sudo pacman -S --needed pipewire alsa-lib clang pkgconf` |
| Debian / Ubuntu | `sudo apt install libpipewire-0.3-dev libspa-0.2-dev libasound2-dev clang pkg-config` |
| Fedora | `sudo dnf install pipewire-devel alsa-lib-devel clang pkgconf-pkg-config` |

## Tested on

| | |
|---|---|
| OS | CachyOS (Arch-based), kernel 7.3 (`PREEMPT_DYNAMIC`, not a dedicated RT kernel) |
| Desktop | KDE Plasma 6.8, Wayland |
| Audio | PipeWire 1.6.12 + WirePlumber 0.5.19 (no JACK server, no `pipewire-jack` needed) |
| Interface | Focusrite Scarlett 2i2 3rd gen (USB `1235:8210`), card profile **HiFi**, 48 kHz |
| CPU | AMD Ryzen 7 7700 (the amp uses ~1% of one core at a 32-frame buffer) |
| Rust | 1.100 |

At a 32-frame buffer this setup runs without dropouts, with about 1.8 ms of latency inside the
app (plus the interface's own converter and USB delay).

Other distros with PipeWire should work the same. If your setup differs, a bigger buffer
(`--buffer 64` or `128`) is the first thing to try.

### Scarlett card profile

The app looks for a device named "… Input 1 …". PipeWire only creates that device when the
Scarlett uses the **HiFi** profile, which is the default on recent PipeWire/WirePlumber. Check
yours:

```sh
pactl list cards | grep -A40 Scarlett | grep "Active Profile"
```

If it says `pro-audio` or `analog-stereo`, either switch it to HiFi (KDE: *System Settings →
Sound → Profile*; GNOME: *pavucontrol → Configuration*), or keep the profile and pick the input
by hand. In that case both inputs come in as one 2-channel device, and Input 1 is channel 0:

```sh
simple-amp --list-devices
simple-amp -i "Scarlett" --channel 0
```

## Build and run

```sh
git clone https://github.com/groma19/simple-amp.git
cd simple-amp
cargo run --release
```

## Install (app-menu launcher)

```sh
cargo install --path crates/amp-app
sed "s|^Exec=simple-amp|Exec=$HOME/.cargo/bin/simple-amp|" packaging/simple-amp.desktop \
  > ~/.local/share/applications/simple-amp.desktop
kbuildsycoca6 2>/dev/null || update-desktop-database ~/.local/share/applications
```

"Simple Amp" now appears in your application menu. You can also run `simple-amp` from a terminal
if `~/.cargo/bin` is on your `PATH`.

## First-time setup

1. Plug the guitar into **Input 1** and press the **INST** button.
2. Turn **Direct Monitor OFF** on the interface. Otherwise you also hear the dry guitar.
3. Plug headphones or monitors into the interface's outputs.
4. Start with the app's **Volume** low. Play hard and set the interface's input **gain** so
   the app's **IN** meter peaks around −12 to −6 dB. If the clip light turns red, turn the
   input gain down.

## Controls

| Control | What it does |
|---|---|
| **CLEAN / DISTORTION** | Channel select (also the **C** key). Each channel remembers its own GAIN setting. |
| **GAIN** | On DISTORTION: amount of distortion, 0 is clean, 5 is crunch, 10 is high gain. On CLEAN: input level, clean throughout and just starting to break up at 10. Loudness is compensated so it doesn't jump in level. |
| **BASS / MIDDLE / TREBLE** | ±12 dB at 120 Hz / 700 Hz / 3.2 kHz. 5 is flat. |
| **VOLUME** | Master output. 0 is silent. |
| **GATE** | Noise gate threshold. 0 is off; turn it up until hum disappears between notes. |
| **CAB SIM** | Speaker-cabinet simulation. Turn it off when you feed a real guitar amp or cabinet. |
| **REVERB** | Room reverb on/off (also the **R** key). Switching off lets the tail ring out. |
| **TUNER** | Tuner on/off (saved). When on, it shows the note, how many cents sharp/flat (green within ±3 ¢) and the frequency. A4 = 440 Hz. |
| **MUTE** | Silences the output for quiet tuning (also the **T** key). Not saved, so the amp never starts muted. |
| **METRONOME** | Click track on/off (also the **M** key). Set the tempo (30–300 BPM) with **−** / **+**, by dragging the number, or by clicking it and typing. The tempo is saved. The click isn't recorded, and VOLUME, MUTE and BYPASS don't affect it. |
| **RECORDER** | **● REC** (also the **Enter** key) counts in one bar, then records until **■ STOP** (Enter again). The menu next to it sets the time signature, which the metronome also follows: pick a common one or type your own, like `11/8` (1–32 beats over 1, 2, 4, 8, 16 or 32); the count-in uses the metronome's BPM, one click per beat (so in 6/8 or 7/8, per eighth note). **■ CANCEL** stops the count-in without saving anything. Each take is saved as two 24-bit WAVs in `~/Music/Simple Amp/`: `take-NNN.wav` (the amp sound) and `take-NNN-di.wav` (the clean guitar, for re-amping with `--offline`). **OPEN FOLDER** shows them, and **CHANGE** picks a different folder. |
| **BYPASS** | Clean, unprocessed guitar (also the **Space** key). |

**Knobs:** drag up/down or scroll to turn. Hold **Shift** for fine control and
**double-click** to reset.

Settings are saved to `~/.config/simple-amp/settings.toml`.

## Command-line options

```
simple-amp --list-devices            # show audio devices
simple-amp --buffer 64               # buffer size in frames (default 32); raise it if you hear crackles
simple-amp -i "Input 2" -o "Speakers"  # choose devices by part of their name
simple-amp --channel 1               # use channel 2 of a multi-channel input device
simple-amp --headless                # no window, prints levels every 2 s (Ctrl+C to quit)
simple-amp --offline di.wav out.wav  # process a recorded DI track with the saved settings
```

Options given on the command line (devices, channel, buffer) are remembered the next time you
close the window normally.

## Other interfaces

Without options, the app picks the Scarlett's "Input 1" and its outputs. If no Scarlett is
connected, it uses the system default input and output. For any other interface, run
`simple-amp --list-devices`, then pass part of the device names:

```sh
simple-amp -i "Komplete Audio" -o "Komplete Audio"
```

## Troubleshooting

| Problem | Fix |
|---|---|
| Crackles or dropouts (the counter in the status line rises) | Use a bigger buffer: `--buffer 64` or `--buffer 128`. |
| No sound, IN meter is flat | Check the cable, Input 1, the INST button and the input gain. Run `--list-devices` and pick the input with `-i`. |
| Signal on IN but no sound out | Check that Volume isn't 0 and the interface's headphone/monitor knob is up. Check the output with `-o`. |
| Hearing a dry signal too | Turn Direct Monitor off on the interface. |
| Menu launcher does nothing | Make sure the `.desktop` file's `Exec=` line has the full path, then run `kbuildsycoca6` on KDE. |
| Audio thread isn't real-time | Add your user to the `realtime` (or `audio`) group, or install `rtkit`. |

## Development

```sh
cargo test       # DSP unit tests (filters, oversampling, gain staging, gate)
cargo clippy --all-targets
```

```
crates/
├── amp-dsp/   # pure DSP library: no audio or GUI dependencies, real-time safe
└── amp-app/   # the `simple-amp` binary: PipeWire audio (cpal), egui GUI, settings
```

[ARCHITECTURE.md](ARCHITECTURE.md) describes the signal chain and design decisions.

## License

[MIT](LICENSE)
