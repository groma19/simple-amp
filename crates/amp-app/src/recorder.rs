//! Recording: the audio callback copies (DI, amp) sample pairs into a lock-free ring while
//! armed; a writer thread drains it into two 24-bit WAV files. No disk I/O on the audio thread.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// ~5.5 s at 48 kHz: survives long disk stalls; the writer drains every 20 ms.
const RING: usize = 1 << 18;
const I24_MAX: f32 = 8_388_607.0;

/// State shared by the audio callback, the writer thread and the GUI.
#[derive(Default)]
pub struct Shared {
    /// Audio thread pushes samples only while this is set.
    armed: AtomicBool,
    /// Frames written in the current/last take.
    pub frames: AtomicU64,
    /// Frames lost because the ring was full (disk too slow).
    pub dropped: AtomicU32,
    pub error: Mutex<Option<String>>,
}

/// Audio-thread end. Real-time safe.
pub struct Tap {
    shared: Arc<Shared>,
    tx: HeapProd<(f32, f32)>,
}

impl Tap {
    #[inline]
    pub fn push(&mut self, di: &[f32], out: &[f32]) {
        if !self.shared.armed.load(Ordering::Relaxed) {
            return;
        }
        for (&d, &o) in di.iter().zip(out) {
            if self.tx.try_push((d, o)).is_err() {
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

enum Cmd {
    Start { amp: PathBuf, di: PathBuf },
    Stop,
    Quit,
}

/// GUI end.
pub struct Recorder {
    pub shared: Arc<Shared>,
    cmd: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
    sample_rate: u32,
    dir: PathBuf,
    /// Amp-sound file of the current or most recent take.
    pub last_take: Option<PathBuf>,
}

impl Recorder {
    pub fn new(sample_rate: u32, dir: PathBuf) -> (Self, Tap) {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = HeapRb::<(f32, f32)>::new(RING).split();
        let (cmd, cmd_rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || writer_thread(rx, cmd_rx, thread_shared, sample_rate))
            .expect("spawn recorder thread");
        let rec = Self { shared: shared.clone(), cmd, thread: Some(thread), sample_rate, dir, last_take: None };
        (rec, Tap { shared, tx })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn is_recording(&self) -> bool {
        self.shared.armed.load(Ordering::Relaxed)
    }

    pub fn seconds(&self) -> f64 {
        self.shared.frames.load(Ordering::Relaxed) as f64 / self.sample_rate as f64
    }

    pub fn start(&mut self) -> Result<()> {
        std::fs::create_dir_all(&self.dir).with_context(|| format!("creating {}", self.dir.display()))?;
        let n = next_take_number(&self.dir);
        let amp = self.dir.join(format!("take-{n:03}.wav"));
        let di = self.dir.join(format!("take-{n:03}-di.wav"));
        *self.shared.error.lock().unwrap() = None;
        self.shared.frames.store(0, Ordering::Relaxed);
        self.shared.dropped.store(0, Ordering::Relaxed);
        let _ = self.cmd.send(Cmd::Start { amp: amp.clone(), di });
        self.shared.armed.store(true, Ordering::Relaxed);
        self.last_take = Some(amp);
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.shared.armed.swap(false, Ordering::Relaxed) {
            let _ = self.cmd.send(Cmd::Stop);
        }
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().clone()
    }
}

impl Drop for Recorder {
    /// Finalize any take in progress so the WAV headers are valid.
    fn drop(&mut self) {
        self.stop();
        let _ = self.cmd.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

type Wav = hound::WavWriter<BufWriter<File>>;

fn writer_thread(mut rx: HeapCons<(f32, f32)>, cmds: Receiver<Cmd>, shared: Arc<Shared>, rate: u32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut files: Option<(Wav, Wav)> = None;
    let mut buf = vec![(0f32, 0f32); 4096];
    let mut last_flush = std::time::Instant::now();

    let fail = |shared: &Shared, e: String| {
        shared.armed.store(false, Ordering::Relaxed);
        *shared.error.lock().unwrap() = Some(e);
    };

    loop {
        let cmd = match cmds.recv_timeout(Duration::from_millis(20)) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Cmd::Quit),
        };

        // Open before draining (a take's first samples may already be queued)...
        if let Some(Cmd::Start { amp, di }) = &cmd {
            finish(files.take(), &shared);
            match hound::WavWriter::create(amp, spec).and_then(|a| Ok((a, hound::WavWriter::create(di, spec)?))) {
                Ok(f) => files = Some(f),
                Err(e) => fail(&shared, format!("can't create {}: {e}", amp.display())),
            }
        }

        loop {
            let n = rx.pop_slice(&mut buf);
            if n == 0 {
                break;
            }
            if let Some((amp, di)) = files.as_mut() {
                let res = buf[..n].iter().try_for_each(|&(d, o)| {
                    amp.write_sample(to_i24(o))?;
                    di.write_sample(to_i24(d))
                });
                match res {
                    Ok(()) => {
                        shared.frames.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    Err(e) => {
                        fail(&shared, format!("write failed: {e}"));
                        files = None;
                    }
                }
            }
        }

        // Keep the files valid on disk (header included) in case the app is killed mid-take.
        if last_flush.elapsed() >= Duration::from_millis(500) {
            last_flush = std::time::Instant::now();
            if let Some((amp, di)) = files.as_mut()
                && let Err(e) = amp.flush().and(di.flush())
            {
                fail(&shared, format!("write failed: {e}"));
                files = None;
            }
        }

        // ...and close after draining, so everything queued before Stop lands in the take.
        match cmd {
            Some(Cmd::Stop) => finish(files.take(), &shared),
            Some(Cmd::Quit) => {
                finish(files.take(), &shared);
                return;
            }
            _ => {}
        }
    }
}

fn finish(files: Option<(Wav, Wav)>, shared: &Shared) {
    if let Some((a, d)) = files
        && let Err(e) = a.finalize().and(d.finalize())
    {
        *shared.error.lock().unwrap() = Some(format!("finishing file failed: {e}"));
    }
}

#[inline]
fn to_i24(x: f32) -> i32 {
    (x.clamp(-1.0, 1.0) * I24_MAX).round() as i32
}

/// One past the highest existing `take-NNN.wav` in `dir`.
fn next_take_number(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_prefix("take-")?.strip_suffix(".wav")?.parse::<u32>().ok()
        })
        .max()
        .map_or(1, |n| n + 1)
}

/// `~/Music/Simple Amp`, falling back to the home directory.
pub fn default_dir() -> PathBuf {
    dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("Simple Amp")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("simple-amp-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn records_two_aligned_files() {
        let dir = tmp_dir("rec");
        let (mut rec, mut tap) = Recorder::new(48_000, dir.clone());
        tap.push(&[0.9; 10], &[0.9; 10]); // not armed: ignored
        rec.start().unwrap();
        let di: Vec<f32> = (0..1000).map(|n| n as f32 / 2000.0).collect();
        let out: Vec<f32> = di.iter().map(|v| -v).collect();
        tap.push(&di, &out);
        rec.stop();
        drop(rec); // joins the writer, finalizing headers

        let read = |p: &Path| -> Vec<i32> { hound::WavReader::open(p).unwrap().samples::<i32>().map(Result::unwrap).collect() };
        let a = read(&dir.join("take-001.wav"));
        let d = read(&dir.join("take-001-di.wav"));
        assert_eq!((a.len(), d.len()), (1000, 1000));
        assert_eq!(d[500], to_i24(0.25));
        assert_eq!(a[500], -d[500]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn take_numbers_increase() {
        let dir = tmp_dir("num");
        assert_eq!(next_take_number(&dir), 1);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["take-001.wav", "take-001-di.wav", "take-007.wav", "notes.txt"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        assert_eq!(next_take_number(&dir), 8);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
