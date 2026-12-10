//! simple-amp: plug in, open, play.

mod audio;
mod gui;
mod knob;
mod offline;
mod recorder;
mod settings;
mod tuner;

use std::path::PathBuf;
use std::sync::Arc;

use amp_dsp::params::Params;
use anyhow::Result;
use clap::Parser;

use settings::Settings;

#[derive(Parser, Debug)]
#[command(version, about = "Simple Amp: a guitar amp simulator. Plug into the Scarlett's input 1 (INST on) and play.")]
struct Cli {
    /// List audio devices and exit.
    #[arg(long)]
    list_devices: bool,

    /// Input device (name substring). Default: Scarlett input 1, else system default.
    #[arg(short, long)]
    input: Option<String>,

    /// Output device (name substring). Default: Scarlett outputs, else system default.
    #[arg(short, long)]
    output: Option<String>,

    /// Input channel carrying the guitar (0-based), for multi-channel inputs.
    #[arg(long)]
    channel: Option<usize>,

    /// Buffer size in frames. Lower = less latency, more risk of crackles. 64, 128, 256…
    #[arg(short, long)]
    buffer: Option<u32>,

    /// Run without the window (Ctrl+C to quit). Uses saved settings.
    #[arg(long)]
    headless: bool,

    /// Process a WAV file instead of live audio: --offline IN.wav OUT.wav (uses saved settings).
    #[arg(long, num_args = 2, value_names = ["IN", "OUT"])]
    offline: Option<Vec<PathBuf>>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.list_devices {
        return audio::list_devices();
    }

    let mut settings = Settings::load();
    if cli.input.is_some() {
        settings.input_device = cli.input.clone();
    }
    if cli.output.is_some() {
        settings.output_device = cli.output.clone();
    }
    if let Some(c) = cli.channel {
        settings.input_channel = c;
    }
    if let Some(b) = cli.buffer {
        settings.buffer = b;
    }

    let params = Arc::new(Params::default());
    settings.apply_to(&params);

    if let Some(files) = &cli.offline {
        offline::process_file(&files[0], &files[1], params)?;
        println!("wrote {}", files[1].display());
        return Ok(());
    }

    let opts = audio::AudioOptions {
        input: settings.input_device.clone(),
        output: settings.output_device.clone(),
        channel: settings.input_channel,
        buffer: settings.buffer,
        record_dir: settings.record_dir.clone().unwrap_or_else(recorder::default_dir),
    };
    let engine = audio::start(params.clone(), &opts);
    match &engine {
        Ok(e) => println!(
            "{} → {} @ {} Hz, buffer {} frames",
            e.input_name, e.output_name, e.sample_rate, settings.buffer
        ),
        Err(e) => eprintln!("audio failed to start: {e:#}"),
    }

    if cli.headless {
        let engine = engine?;
        println!("Playing headless with saved settings. Ctrl+C to quit.");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let s = &engine.stats;
            use std::sync::atomic::Ordering::Relaxed;
            println!(
                "in {:6.1} dB | out {:6.1} dB | quantum {} | ~{:.1} ms | underruns {} xruns {}",
                amp_dsp::params::map::lin_to_db(params.in_peak.take()),
                amp_dsp::params::map::lin_to_db(params.out_peak.take()),
                s.quantum.load(Relaxed),
                engine.latency_ms(),
                s.underruns.load(Relaxed),
                s.xruns.load(Relaxed),
            );
        }
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Simple Amp")
            .with_inner_size([780.0, 572.0])
            .with_min_inner_size([780.0, 572.0]),
        ..Default::default()
    };
    let engine = engine.map_err(|e| format!("{e:#}"));
    eframe::run_native(
        "simple-amp",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            Ok(Box::new(gui::AmpApp::new(params, engine, settings)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}
