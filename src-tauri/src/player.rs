//! The audio thread: owns the output device and the [`rodio::Player`], and plays whatever the
//! frontend tells it to.
//!
//! The frontend talks to it through the [`Sender<Cmd>`] that [`spawn`] returns, and hears back
//! through Tauri events:
//!
//! | Event           | Payload                    | Sent when                                         |
//! |-----------------|----------------------------|---------------------------------------------------|
//! | `track_changed` | path (`String`)            | a track starts, by [`Cmd::Play`] or a gapless hand-over |
//! | `state_changed` | `"playing"` / `"paused"`   | playback starts, pauses or resumes                |
//! | `position`      | `(secs, duration)`         | every tick (about 100 ms) while a track is loaded |
//! | `track_ended`   | `()`                       | the player ran dry after playing                  |
//! | `play_failed`   | path (`String`)            | a file to play is missing or not decodable        |
//!
//! The queue itself lives in the frontend. Gapless playback works by staging the next track with
//! [`Cmd::Preload`]: it is decoded and appended behind the current one, so rodio runs straight
//! from one into the other with no silence. A staged track is wrapped in [`Staged`] so it can be
//! cancelled before it plays, and so the thread can tell when the hand-over happened.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// A request to the audio thread, sent over the channel [`spawn`] returns.
pub enum Cmd {
    /// Stop whatever is playing (and drop any staged track), then play the file at this path,
    /// starting this many seconds in (clamped to its length). Emits `track_changed` and
    /// `state_changed`, or `play_failed` if the file cannot be decoded.
    Play(String, f64),
    /// Stage this file to start the moment the current track ends, replacing any earlier staged
    /// one. `None` only cancels the staged track. Ignored when nothing is playing.
    Preload(Option<String>),
    /// Pause playback, keeping the position.
    Pause,
    /// Resume after [`Cmd::Pause`].
    Resume,
    /// Jump to this many seconds into the current track, clamped to its length.
    Seek(f64),
    /// Set the output volume, clamped to `0.0..=1.0`.
    Volume(f32),
}

/// A file decoded by rodio, read through a buffer.
type Decoded = rodio::Decoder<std::io::BufReader<std::fs::File>>;

/// Opens and decodes the file at `path`, returning the decoder and the track length in seconds
/// (`0.0` when the format does not say).
///
/// Returns `None` when the file is missing or is not audio rodio can read.
fn decode(path: &str) -> Option<(Decoded, f64)> {
    let src = Decoded::try_from(std::fs::File::open(path).ok()?).ok()?;
    let secs = rodio::Source::total_duration(&src).map_or(0.0, |d| d.as_secs_f64());
    Some((src, secs))
}

/// A source queued behind the current track that the audio thread can still drop before it plays.
///
/// rodio offers no way to remove a source once it is appended, so cancelling works from the
/// inside: when `cancel` is set and no sample has come out yet, the source reports itself empty
/// and the player moves past it at once. The first sample it yields sets `started`, which is how
/// the thread learns that playback has handed over to this track.
struct Staged<S> {
    /// The decoded track itself.
    inner: S,
    /// Set by the thread to drop this source before it plays. Ignored once it has started.
    cancel: Arc<AtomicBool>,
    /// Set by this source when its first sample is played.
    started: Arc<AtomicBool>,
}

/// Yields the inner source's samples, unless it was cancelled before it started.
impl<S: Iterator<Item = rodio::Sample>> Iterator for Staged<S> {
    type Item = S::Item;

    fn next(&mut self) -> Option<S::Item> {
        // once a sample is out it is the track on now, so a late cancel must not cut it short
        if !self.started.load(Ordering::SeqCst) && self.cancel.load(Ordering::SeqCst) {
            return None;
        }
        let sample = self.inner.next();
        if sample.is_some() {
            self.started.store(true, Ordering::SeqCst);
        }
        sample
    }
}

/// Passes everything through to the inner source, so a staged track keeps its format, length and
/// seeking.
impl<S: rodio::Source> rodio::Source for Staged<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(pos)
    }
}

/// The audio thread's record of the track staged behind the current one: the [`Staged`] source
/// itself is owned by the player, so this keeps the other end of its flags.
struct Preloaded {
    /// The staged file, sent with `track_changed` when it starts.
    path: String,
    /// Its length in seconds, which becomes the reported duration once it starts.
    secs: f64,
    /// Shared with the [`Staged`] source; set to cancel it.
    cancel: Arc<AtomicBool>,
    /// Shared with the [`Staged`] source; set once it starts playing.
    started: Arc<AtomicBool>,
}

/// Checks whether the player has moved on to the staged track by itself, and if so emits
/// `track_changed` for it and makes its length the current `duration`.
///
/// The frontend then advances its queue just as it would after `track_ended`; no `track_ended`
/// is sent for a gapless hand-over. Returns `true` when a switch was announced, after which
/// `preloaded` is `None`.
fn announce_switch(app: &AppHandle, preloaded: &mut Option<Preloaded>, duration: &mut f64) -> bool {
    if !preloaded.as_ref().is_some_and(|p| p.started.load(Ordering::SeqCst)) {
        return false;
    }
    let p = preloaded.take().unwrap();
    *duration = p.secs;
    let _ = app.emit("track_changed", &p.path);
    true
}

/// Starts the audio thread and returns the channel for sending it [`Cmd`]s.
///
/// The thread opens the default output device and then loops: it waits up to 100 ms for a
/// command, handles it, and runs a tick that reports the position and notices a track ending or
/// a gapless hand-over (see the [module docs](self) for the events). It exits when every
/// [`Sender`] is dropped.
///
/// With no output device the thread logs and exits at once. The app still runs and the library
/// still works; commands sent after that are silently dropped.
pub fn spawn(app: AppHandle) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    std::thread::spawn(move || {
        // no output device: the library still opens, it just cannot play; a panic would abort the app
        let Ok(stream) = rodio::DeviceSinkBuilder::open_default_sink() else {
            eprintln!("No audio device");
            return;
        };
        let player = rodio::Player::connect_new(stream.mixer());
        let mut duration = 0.0;
        let mut was_playing = false;
        let mut preloaded: Option<Preloaded> = None;
        loop {
            let cmd = rx.recv_timeout(Duration::from_millis(100));
            // a staged track that already began is the one playing now, so report it before the
            // command changes anything: the frontend may be about to move the queue under it
            let switched = announce_switch(&app, &mut preloaded, &mut duration);
            match cmd {
                Ok(Cmd::Play(path, start)) => {
                    let Some((mut src, secs)) = decode(&path) else {
                        // missing or unreadable: the frontend skips on, instead of stalling in silence
                        let _ = app.emit("play_failed", &path);
                        continue;
                    };
                    duration = secs;
                    // seek the decoder before it is appended, so no sound from the start comes out first
                    if start > 0.0 {
                        let max = if secs > 0.0 { secs } else { f64::INFINITY };
                        let _ = rodio::Source::try_seek(&mut src, Duration::from_secs_f64(start.min(max)));
                    }
                    // also throws away a staged track
                    player.clear();
                    preloaded = None;
                    player.append(src);
                    player.play();
                    let _ = app.emit("track_changed", &path);
                    let _ = app.emit("state_changed", "playing");
                }
                // decode the next track and let it run straight into this one; no path just cancels
                Ok(Cmd::Preload(path)) => {
                    // the staged one may have begun since the tick: then it is the track on now, and
                    // the frontend needs to hear it before anything else. Its own next preload
                    // arrives once it has, so this one is stale and staging it would be wrong
                    if announce_switch(&app, &mut preloaded, &mut duration) {
                        continue;
                    }
                    if let Some(old) = preloaded.take() {
                        old.cancel.store(true, Ordering::SeqCst);
                    }
                    // nothing playing for it to follow, so there is nothing to stage
                    if let Some(path) = path.filter(|_| !player.empty()) {
                        if let Some((inner, secs)) = decode(&path) {
                            let cancel = Arc::new(AtomicBool::new(false));
                            let started = Arc::new(AtomicBool::new(false));
                            player.append(Staged {
                                inner,
                                cancel: Arc::clone(&cancel),
                                started: Arc::clone(&started),
                            });
                            preloaded = Some(Preloaded { path, secs, cancel, started });
                        }
                    }
                }
                Ok(Cmd::Pause) => {
                    player.pause();
                    let _ = app.emit("state_changed", "paused");
                }
                Ok(Cmd::Resume) => {
                    player.play();
                    let _ = app.emit("state_changed", "playing");
                }
                Ok(Cmd::Seek(s)) => {
                    let max = if duration > 0.0 {
                        duration
                    } else {
                        f64::INFINITY
                    };
                    // only the source on now moves; a staged one still starts from its beginning
                    let _ = player.try_seek(Duration::from_secs_f64(s.clamp(0.0, max)));
                }
                Ok(Cmd::Volume(v)) => player.set_volume(v.clamp(0.0, 1.0)),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            // tick
            let switched = switched || announce_switch(&app, &mut preloaded, &mut duration);
            let playing = !player.empty() && !player.is_paused();
            // the position still belongs to the track that just ended, so let the next tick report it
            if !player.empty() && !switched {
                let _ = app.emit("position", (player.get_pos().as_secs_f64(), duration));
            }
            if was_playing && player.empty() {
                let _ = app.emit("track_ended", ());
            }
            was_playing = playing;
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use rodio::math::nz;
    use rodio::Source;

    fn staged(cancel: bool) -> (Staged<SamplesBuffer>, Arc<AtomicBool>, Arc<AtomicBool>) {
        let cancel_flag = Arc::new(AtomicBool::new(cancel));
        let started = Arc::new(AtomicBool::new(false));
        (
            Staged {
                inner: SamplesBuffer::new(nz!(1), nz!(48000), vec![0.5; 8]),
                cancel: Arc::clone(&cancel_flag),
                started: Arc::clone(&started),
            },
            cancel_flag,
            started,
        )
    }

    #[test]
    fn staged_source_plays_and_reports_the_switch() {
        let (mut src, _, started) = staged(false);
        assert!(!started.load(Ordering::SeqCst));
        assert_eq!(src.next(), Some(0.5));
        // the tick takes this as "the next track is on"
        assert!(started.load(Ordering::SeqCst));
        assert_eq!(src.next(), Some(0.5));
    }

    #[test]
    fn cancelled_source_ends_at_once_without_being_announced() {
        let (mut src, _, started) = staged(true);
        // the player moves on, so the usual track_ended path runs
        assert_eq!(src.next(), None);
        // and it is never mistaken for a gapless switch
        assert!(!started.load(Ordering::SeqCst));
    }

    // a cancel that lands a moment after the hand-over must not cut the playing track short
    #[test]
    fn a_late_cancel_leaves_a_started_source_alone() {
        let (mut src, cancel, started) = staged(false);
        assert_eq!(src.next(), Some(0.5));
        // the queue moved on, but this one is already playing
        cancel.store(true, Ordering::SeqCst);
        assert!(started.load(Ordering::SeqCst));
        assert_eq!(src.next(), Some(0.5));
    }

    #[test]
    fn staged_source_keeps_the_track_length() {
        let (src, _, _) = staged(false);
        assert!(src.total_duration().is_some());
    }

    // the point of all this: two real files, decoded, and the player runs from one into the next
    // with no silence between. Plain 16-bit WAVs, so no audio device and no extra crate feature
    #[test]
    fn a_decoded_pair_hands_over_with_no_silence() {
        // a tone at around full scale, so a zero sample can only come from a gap in the output
        fn wav(path: &std::path::Path, hz: f64) {
            const RATE: u32 = 48_000;
            // 50 ms of samples
            let samples: Vec<i16> = (0..RATE / 20)
                .map(|i| ((i as f64 / RATE as f64 * hz * std::f64::consts::TAU).sin() * 30_000.0) as i16)
                .collect();
            let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            let mut out = Vec::new();
            out.extend(b"RIFF");
            out.extend((36 + data.len() as u32).to_le_bytes());
            out.extend(b"WAVEfmt ");
            // fmt chunk size
            out.extend(16u32.to_le_bytes());
            // PCM
            out.extend(1u16.to_le_bytes());
            // mono
            out.extend(1u16.to_le_bytes());
            out.extend(RATE.to_le_bytes());
            // bytes per second
            out.extend((RATE * 2).to_le_bytes());
            // block align
            out.extend(2u16.to_le_bytes());
            // bits per sample
            out.extend(16u16.to_le_bytes());
            out.extend(b"data");
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(data);
            std::fs::write(path, out).unwrap();
        }
        let dir = std::env::temp_dir().join("plinth_gapless_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        wav(&dir.join("a.wav"), 440.0);
        wav(&dir.join("b.wav"), 660.0);

        let (first, secs_a) = decode(dir.join("a.wav").to_str().unwrap()).unwrap();
        let (inner, secs_b) = decode(dir.join("b.wav").to_str().unwrap()).unwrap();
        assert!((secs_a - 0.05).abs() < 0.01 && (secs_b - 0.05).abs() < 0.01, "durations {secs_a} {secs_b}");

        // exactly what the thread does: the first file, then the next staged behind it
        let (tx, mut out) = rodio::queue::queue(false);
        tx.append(first);
        let started = Arc::new(AtomicBool::new(false));
        tx.append(Staged { inner, cancel: Arc::new(AtomicBool::new(false)), started: Arc::clone(&started) });

        let samples: Vec<f32> = out.by_ref().collect();
        assert!(started.load(Ordering::SeqCst), "the tick should see the hand-over");
        assert!(samples.len() > 4000, "both files should play: {} samples", samples.len());
        // a gap would show up as a run of silence where one file ends and the next begins
        let longest_silence = samples.split(|s| *s != 0.0).map(<[f32]>::len).max().unwrap_or(0);
        assert!(longest_silence < 100, "a gap of {longest_silence} silent samples at the join");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
