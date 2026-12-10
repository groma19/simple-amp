//! Real-time audio: PipeWire capture (guitar) → Amp → PipeWire playback.
//!
//! cpal's PipeWire host puts both streams in one `node.group`, so they run in the same graph
//! cycle on the same clock. The ring buffer between them only absorbs callback ordering; its
//! fill level is trimmed to the minimum that never underruns.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use amp_dsp::Amp;
use amp_dsp::metronome::Metronome;
use amp_dsp::params::Params;
use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, Host, StreamConfig};
use ringbuf::{HeapCons, HeapRb};
use ringbuf::traits::{Consumer, Observer, Producer, Split};

use crate::recorder::Recorder;

#[derive(Clone, Debug)]
pub struct AudioOptions {
    /// Substring of the input device name (case-insensitive). `None` → auto (Scarlett input 1).
    pub input: Option<String>,
    /// Substring of the output device name. `None` → auto (Scarlett outputs).
    pub output: Option<String>,
    /// Which channel of the input device carries the guitar (0-based).
    pub channel: usize,
    /// Requested period size in frames (PipeWire quantum).
    pub buffer: u32,
    /// Where recorded takes go.
    pub record_dir: PathBuf,
}

/// Health counters shown in the GUI.
#[derive(Debug, Default)]
pub struct Stats {
    /// Output callback found too little input (crackle).
    pub underruns: AtomicU32,
    /// Error callback reported an xrun.
    pub xruns: AtomicU32,
    /// Frames per output callback (actual PipeWire quantum).
    pub quantum: AtomicU32,
    /// Samples waiting in the ring buffer when output ran (extra latency).
    pub queued: AtomicU32,
}

pub struct AudioEngine {
    _input: cpal::Stream,
    _output: cpal::Stream,
    pub input_name: String,
    pub output_name: String,
    pub sample_rate: u32,
    pub amp_latency_samples: usize,
    pub stats: Arc<Stats>,
    /// Raw guitar input for the tuner, read on the GUI thread (drops samples when full).
    pub tuner_rx: HeapCons<f32>,
    /// Declared after the streams so it drops (and finalizes any take) after they stop.
    pub recorder: Recorder,
}

impl AudioEngine {
    /// Estimated input-to-output latency inside this app (excludes converter/USB latency).
    pub fn latency_ms(&self) -> f32 {
        let q = self.stats.quantum.load(Ordering::Relaxed) as f32;
        let queued = self.stats.queued.load(Ordering::Relaxed) as f32;
        // One period to capture, the queue, one period to play back, plus filter delay.
        (2.0 * q + queued + self.amp_latency_samples as f32) / self.sample_rate as f32 * 1000.0
    }
}

pub fn host() -> Host {
    cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|e| {
        eprintln!("PipeWire host unavailable ({e}); falling back to the default host");
        cpal::default_host()
    })
}

pub fn device_name(d: &Device) -> String {
    d.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| "<unknown>".into())
}

pub fn list_devices() -> Result<()> {
    let host = host();
    println!("Host: {:?}", host.id());
    for d in host.devices()? {
        let ins = d.default_input_config().map(|c| c.channels()).ok();
        let outs = d.default_output_config().map(|c| c.channels()).ok();
        let kind = match (ins, outs) {
            (Some(i), Some(o)) => format!("in {i}ch / out {o}ch"),
            (Some(i), None) => format!("in {i}ch"),
            (None, Some(o)) => format!("out {o}ch"),
            _ => "-".into(),
        };
        println!("  [{kind:>16}]  {}", device_name(&d));
    }
    Ok(())
}

fn find_device(host: &Host, wanted: Option<&str>, input: bool) -> Result<Device> {
    let usable = |d: &Device| {
        if input { d.default_input_config().is_ok() } else { d.default_output_config().is_ok() }
    };
    let devices: Vec<Device> = host.devices()?.filter(usable).collect();
    let name_has = |d: &Device, s: &str| device_name(d).to_lowercase().contains(&s.to_lowercase());

    if let Some(w) = wanted {
        let mut matches: Vec<&Device> = devices.iter().filter(|d| name_has(d, w)).collect();
        if input {
            // Rank: real capture devices before output monitors, then "Input 1" (the guitar
            // input on most interfaces) before other inputs.
            matches.sort_by_key(|d| (d.default_output_config().is_ok(), !name_has(d, "input 1")));
        }
        return matches
            .first()
            .map(|d| (*d).clone())
            .ok_or_else(|| anyhow!("no {} device matching {w:?} (try --list-devices)", dir(input)));
    }

    // Auto: prefer the Scarlett. Input 1 is the instrument input; outputs feed the headphones.
    let auto = if input {
        devices.iter().find(|d| name_has(d, "scarlett") && name_has(d, "input 1"))
    } else {
        devices.iter().find(|d| name_has(d, "scarlett") && !name_has(d, "input"))
    };
    if let Some(d) = auto {
        return Ok(d.clone());
    }
    let fallback = if input { host.default_input_device() } else { host.default_output_device() };
    fallback.ok_or_else(|| anyhow!("no {} device found", dir(input)))
}

fn dir(input: bool) -> &'static str {
    if input { "input" } else { "output" }
}

pub fn start(params: Arc<Params>, opts: &AudioOptions) -> Result<AudioEngine> {
    let host = host();
    let in_dev = find_device(&host, opts.input.as_deref(), true)?;
    let out_dev = find_device(&host, opts.output.as_deref(), false)?;

    let in_default = in_dev.default_input_config().context("input config")?;
    let out_default = out_dev.default_output_config().context("output config")?;
    let rate = in_default.sample_rate();
    let in_ch = in_default.channels() as usize;
    let out_ch = out_default.channels() as usize;
    let channel = opts.channel.min(in_ch - 1);

    let in_cfg = StreamConfig { channels: in_ch as u16, sample_rate: rate, buffer_size: BufferSize::Fixed(opts.buffer) };
    let out_cfg = StreamConfig { channels: out_ch as u16, sample_rate: rate, buffer_size: BufferSize::Fixed(opts.buffer) };

    let stats = Arc::new(Stats::default());
    stats.quantum.store(opts.buffer, Ordering::Relaxed);

    let (mut prod, mut cons) = HeapRb::<f32>::new(1 << 15).split();
    // ~0.3 s at 48 kHz: plenty between GUI frames; overflow (window hidden) just drops samples.
    let (mut tuner_tx, tuner_rx) = HeapRb::<f32>::new(1 << 14).split();

    // --- Input: pick the guitar channel and queue it (and copy it for the tuner). ---
    let input_cb = move |data: &[f32], _: &cpal::InputCallbackInfo| {
        for frame in data.chunks_exact(in_ch) {
            let _ = tuner_tx.try_push(frame[channel]);
            if prod.try_push(frame[channel]).is_err() {
                break; // Ring full: output stalled. It will be trimmed on the other side.
            }
        }
    };

    // --- Output: pull input, run the amp, write to every output channel. ---
    let mut metronome = Metronome::new(rate as f32, params.clone());
    let mut amp = Amp::new(rate as f32, params);
    let amp_latency_samples = amp.latency_samples();
    let mut scratch = vec![0f32; 4096];
    let mut di_scratch = vec![0f32; 4096];
    let mut amp_scratch = vec![0f32; 4096];
    let (recorder, mut rec_tap) = Recorder::new(rate, opts.record_dir.clone());
    let mut window_min = usize::MAX;
    let mut window_calls = 0u32;
    let out_stats = stats.clone();
    let output_cb = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
        let frames = data.len() / out_ch;
        out_stats.quantum.store(frames as u32, Ordering::Relaxed);

        // Latency trim: once a second, drop whatever was *always* queued beyond one period.
        let avail = cons.occupied_len();
        window_min = window_min.min(avail);
        window_calls += 1;
        if window_calls as usize * frames >= rate as usize {
            if window_min != usize::MAX && window_min > frames {
                cons.skip(window_min - frames);
            }
            window_min = usize::MAX;
            window_calls = 0;
        }
        let avail = cons.occupied_len();
        out_stats.queued.store(avail.saturating_sub(frames) as u32, Ordering::Relaxed);

        // Underrun: pad with silence at the front (this rebuffers by the missing amount).
        let missing = frames.saturating_sub(avail);
        if missing > 0 {
            out_stats.underruns.fetch_add(1, Ordering::Relaxed);
        }

        let mut written = 0;
        while written < frames {
            let n = (frames - written).min(scratch.len());
            let buf = &mut scratch[..n];
            let pad = missing.saturating_sub(written).min(n);
            buf[..pad].fill(0.0);
            let got = cons.pop_slice(&mut buf[pad..]);
            buf[pad + got..].fill(0.0);
            let di = &mut di_scratch[..n];
            di.copy_from_slice(buf);
            amp.process(buf);
            // Copied before the click is mixed in, so it is heard but never recorded.
            let amp_out = &mut amp_scratch[..n];
            amp_out.copy_from_slice(buf);
            let downbeat = metronome.mix_into(buf, rec_tap.counting_in());
            rec_tap.push(di, amp_out, downbeat);
            for (frame, &s) in data[written * out_ch..(written + n) * out_ch].chunks_exact_mut(out_ch).zip(buf.iter()) {
                frame.fill(s);
            }
            written += n;
        }
    };

    let err_stats = stats.clone();
    let err_cb = move |e: cpal::Error| match e.kind() {
        cpal::ErrorKind::Xrun => {
            err_stats.xruns.fetch_add(1, Ordering::Relaxed);
        }
        _ => eprintln!("audio: {e}"),
    };

    let output = out_dev
        .build_output_stream::<f32, _, _>(out_cfg, output_cb, err_cb.clone(), None)
        .context("building output stream")?;
    let input = in_dev
        .build_input_stream::<f32, _, _>(in_cfg, input_cb, err_cb, None)
        .context("building input stream")?;
    output.play()?;
    input.play()?;

    Ok(AudioEngine {
        _input: input,
        _output: output,
        input_name: device_name(&in_dev),
        output_name: device_name(&out_dev),
        sample_rate: rate,
        amp_latency_samples,
        stats,
        tuner_rx,
        recorder,
    })
}
