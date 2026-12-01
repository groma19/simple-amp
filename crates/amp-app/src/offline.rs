//! Offline mode: run a WAV file (e.g. a recorded DI guitar track) through the amp.

use std::path::Path;
use std::sync::Arc;

use amp_dsp::Amp;
use amp_dsp::params::Params;
use anyhow::{Context, Result};

pub fn process_file(input: &Path, output: &Path, params: Arc<Params>) -> Result<()> {
    let mut reader = hound::WavReader::open(input).with_context(|| format!("opening {}", input.display()))?;
    let spec = reader.spec();
    let ch = spec.channels as usize;

    // Read everything as f32 and take the first channel as the guitar.
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let mut mono: Vec<f32> = samples.chunks_exact(ch).map(|f| f[0]).collect();

    let mut amp = Amp::new(spec.sample_rate as f32, params);
    for chunk in mono.chunks_mut(256) {
        amp.process(chunk);
    }

    let out_spec = hound::WavSpec {
        channels: 1,
        sample_rate: spec.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(output, out_spec)?;
    for s in mono {
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(())
}
