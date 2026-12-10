# Simple Amp — Architecture

A simple, low-latency guitar amp simulator in Rust. Five controls: **Gain, Bass, Middle,
Treble, Volume** — plus Clean/Distortion channels, reverb, a noise gate, cabinet-sim toggle, bypass, a tuner, a metronome and a recorder.

Target hardware: Focusrite Scarlett 2i2 (3rd gen), electric guitar on input 1 (INST mode),
Linux + PipeWire.

## Overview

```
 Guitar ─► Scarlett 2i2 Input 1 (INST)              Scarlett Headphones / Line 1-2
              │                                                ▲
              ▼                                                │
   PipeWire capture stream (mono)          PipeWire playback stream (stereo)
              │  same node.group → same quantum, same clock    │
              ▼                                                │
         SPSC ring buffer (lock-free, self-trimming) ──────────┘
                                                   │
   ┌───────────────────────────────────────────────▼──────────────┐
   │ Amp::process  (runs inside the playback callback)            │
   │                                                              │
   │ DC block ─► gate ─► tight HPF ─► [4× oversampled:            │
   │   pre-gain ─► clip stage 1 ─► interstage LPF ─► clip stage 2]│
   │ ─► DC block ─► level comp ─► tone stack (B/M/T)              │
   │ ─► cab sim ─► reverb ─► volume ─► soft limiter ─► L+R        │
   └──────────────────────────────▲───────────────────────────────┘
                                  │ Arc<Params> (atomics, lock-free)
   ┌──────────────────────────────┴───────────────┐
   │ GUI thread (eframe/egui): knobs, meters,     │
   │ toggles; settings persisted on exit          │
   └──────────────────────────────────────────────┘
```

## Key decisions

| Concern | Choice | Why |
|---|---|---|
| Audio I/O | `cpal` 0.18 with the **native PipeWire host** | No JACK server or `pipewire-jack` needed. cpal puts both streams in one `node.group`, so they share a quantum and clock (no drift). `BufferSize::Fixed(n)` sets `node.latency` → low quantum (default 32 frames, PipeWire's minimum here; ~1.8 ms in-app). |
| In → out bridge | `ringbuf` SPSC + self-trimming fill level | Callbacks run in the same cycle; the ring only absorbs callback ordering. Underrun → pad, excess (>3 periods) → drop back to 2 periods. |
| DSP | Hand-written in `amp-dsp` crate | Small, testable, no audio/GUI deps. |
| Params | `Arc<Params>` of `AtomicU32` (f32 bits) | Real-time safe; GUI writes, audio reads. |
| GUI | `eframe`/`egui` with custom knob widget | Amp-like, simple. |
| Offline mode | `hound` WAV in → WAV out | Test DSP without a guitar; regression checks. |
| Settings | `serde` + `toml` in `~/.config/simple-amp/settings.toml` | Open amp → last sound is back. |

Real-time rules in callbacks: **no allocation, no locks, no I/O, no panics**.

## DSP chain (48 kHz)

1. **DC blocker**: 1st-order HPF ~10 Hz.
2. **Noise gate**: envelope follower on the input, threshold from the Gate control (off at 0),
   smooth attack/release with hold.
3. **Tight HPF**: 1st order, cutoff rises with gain (≈20 → 300 Hz) so high gain stays articulate.
4. **Drive (4× oversampled)**: Kaiser-windowed sinc polyphase interpolator/decimator.
   Gain knob → 0…+45 dB pre-gain split over two asymmetric soft-clip stages
   (`tanh(x + bias) − tanh(bias)` → even harmonics), with a one-pole interstage LPF.
   **Clean channel** reuses the same stage with its own gain knob mapped to −6…+12 dB and the
   tight HPF held at 20 Hz; switching channels just glides the smoothed gains (click-free).
5. **Level compensation**: `pregain^-0.3`, so turning up Gain doesn't explode loudness.
6. **Tone stack** (RBJ biquads, ±12 dB, knob 5 = flat):
   Bass low-shelf 120 Hz · Middle peak 700 Hz (Q 0.8) · Treble high-shelf 3.2 kHz.
7. **Cab sim** (toggle): HPF 80 Hz, resonance +3 dB @ 110 Hz, −3 dB @ 500 Hz,
   +2.5 dB presence @ 2.5 kHz, 4th-order Butterworth LPF @ 5 kHz.
   Future: impulse-response convolution.
8. **Reverb** (toggle): Freeverb topology, 8 damped combs → 4 allpasses, mono, ~1.5 s decay,
   tail ≈ −14 dB under the dry signal. The toggle gates only the reverb's *input*, so turning it
   off lets the tail decay naturally. Buffers are preallocated; tiny values are flushed to avoid
   denormal slowdowns.
9. **Volume**: knob 0 = mute, otherwise −40 … +6 dB.
10. **Soft limiter**: transparent below 0.8, soft-saturates to ±1.

**Tuner.** The input callback also copies the raw guitar channel into a second SPSC ring
(drops when full, never blocks). The GUI thread drains it each frame and runs YIN pitch detection
(`amp_dsp::tuner`, 60–1200 Hz, ~0.7 ms per call) over the newest ~67 ms, then median-of-3 +
glide smoothing for a steady needle. Heavy analysis therefore never touches the audio thread.
Tuner MUTE ramps the master volume to zero through its smoother.

**Recorder.** Pressing REC starts a one-bar count-in, clicked out by the metronome on the audio thread,
which arms the recorder on the exact downbeat sample. While armed, the output callback pushes (DI, amp) sample pairs into a third SPSC
ring (~5.5 s deep; overflow is counted and shown, never blocks). A `recorder` thread drains it
every 20 ms into two 24-bit WAVs and flushes every 0.5 s, so the headers stay valid even if the
app is killed mid-take. One ring keeps DI and amp sample-aligned. No disk I/O on the audio thread.

**Metronome.** The output callback mixes a short decaying 1.5 kHz tick into the buffer after the
amp and the recorder tap, so takes stay click-free and the amp's controls don't affect it. Beats are
counted in samples on the audio thread, so the tempo is exact.

All scalar gains are smoothed per sample (~20 ms); filter coefficients are recomputed per
block only when their control moved.

## Layout

```
simple-amp/
├── Cargo.toml               # workspace
├── crates/
│   ├── amp-dsp/             # pure DSP library + tests
│   │   └── src/{lib, params, biquad, onepole, smoother, oversample,
│   │            drive, gate, tonestack, cab}.rs
│   └── amp-app/             # binary `simple-amp`
│       └── src/{main, audio, gui, knob, settings, offline}.rs
```

## Milestones

1. ✅ Architecture, repo
2. DSP core + unit tests + offline WAV mode
3. Real-time audio (Scarlett auto-detected) wired to DSP
4. GUI: knobs, meters, toggles, persisted settings
5. Polish: cab IR loading, presets, tuner (optional)

## Hardware setup

- Input 1 **INST** button on. Set the Scarlett gain so the halo is green, amber only on hard hits
  (the app's IN meter also shows this).
- **Direct Monitor OFF**, or you'll hear the dry guitar too.
- Headphones / monitors on the Scarlett outputs (the app picks them by default).
