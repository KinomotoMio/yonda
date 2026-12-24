//! A window provider with no windows behind it, for checking the channel end to end on any
//! machine: made-up windows whose "pictures" are lines of text that say what the
//! provider has been asked to do. The codec is `test`, which no real client tries to decode.
//!
//! It mends as an encoder that can would: asked to, its next frame says it mends once the
//! client has decoded the last keyframe or a frame since, and is a keyframe until then.
//!
//! Some of the windows close when asked to, and others each do something else instead.
//!
//! Its sound is lines of text too, one for each packet, as loud as anything.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use yonda_protocol::attach::{ActCame, CLOSE, CaptureOptions, InputEvent, QUIT, VideoFrame, WindowInfo};
use yonda_protocol::sound::{PACKET_US, SoundPacket};

use crate::share::{FrameSink, Picture, Refusal, WindowProvider};

fn now_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_micros() as u64)
}

const APP: &str = "Yonda demo";

/// Their numbers, titles and sizes. An agent is at work in the second.
const WINDOWS: [(u32, &str, (u32, u32)); 7] = [
    (1, "terminal", (800, 600)),
    (2, "agent", (1200, 800)),
    (3, "closes", (800, 600)),
    (4, "asks first", (800, 600)),
    (5, "stays", (800, 600)),
    (6, "on another desktop", (800, 600)),
    (7, "quits", (800, 600)),
];

#[derive(Default)]
struct Capture {
    window: u32,
    stopped: AtomicBool,
    keyframe_wanted: AtomicBool,
    mend_wanted: AtomicBool,
    /// The timestamp of the last keyframe, and whether the client decoded it or one since.
    last_keyframe_us: AtomicU64,
    can_build: AtomicBool,
    inputs: AtomicU64,
    typed: Mutex<String>,
    sink: Mutex<Option<Arc<dyn FrameSink>>>,
    /// Goes up when sound begins or stops, which ends the thread that made it before.
    sounding: AtomicU64,
}

#[derive(Default)]
pub struct DemoProvider {
    captures: Mutex<HashMap<u64, Arc<Capture>>>,
    closed: Mutex<HashSet<u32>>,
}

impl WindowProvider for DemoProvider {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Refusal> {
        let closed = self.closed.lock().unwrap();
        let there = WINDOWS.iter().filter(|(id, ..)| !closed.contains(id));
        let windows = there.map(|&(id, title, (width, height))| WindowInfo {
            id,
            title: format!("Demo — {title}"),
            app: APP.into(),
            bundle: None,
            width,
            height,
            kind: Default::default(),
            deeds: vec![CLOSE.to_string(), QUIT.to_string()],
        });
        Ok(windows.collect())
    }

    /// Quitting is closing here: each window is as good as an application of its own.
    fn act(&self, window: u32, app: &str, what: &str, sure: bool) -> Result<(ActCame, Option<String>), String> {
        if app != APP
            || !self
                .list_windows()
                .map_err(|refusal| refusal.message)?
                .iter()
                .any(|there| there.id == window)
        {
            return Ok((ActCame::Gone, None));
        }
        if ![CLOSE, QUIT].contains(&what) {
            return Err(format!("this host cannot {what} a window"));
        }
        let came = match window {
            2 if !sure => return Ok((ActCame::Agent, Some("Codex".to_string()))),
            4 => ActCame::Asks,
            5 => ActCame::Stays,
            6 => ActCame::Elsewhere,
            _ => ActCame::Done,
        };
        if came == ActCame::Done {
            self.closed.lock().unwrap().insert(window);
            for state in self.captures.lock().unwrap().values() {
                let sink = state.sink.lock().unwrap().clone();
                if let Some(sink) = sink.filter(|_| state.window == window) {
                    sink.ended("the window was closed".to_string());
                }
            }
        }
        Ok((came, None))
    }

    fn start(
        &self,
        capture: u64,
        window: u32,
        options: CaptureOptions,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Picture, Refusal> {
        let windows = self.list_windows()?;
        let shown = windows.iter().find(|there| there.id == window);
        let shown = shown.ok_or_else(|| format!("there is no window {window}"))?;
        let (width, height) = (shown.width * 2, shown.height * 2);
        let state = Arc::new(Capture {
            window,
            ..Default::default()
        });
        *state.sink.lock().unwrap() = Some(Arc::clone(&sink));
        self.captures.lock().unwrap().insert(capture, Arc::clone(&state));
        let interval = Duration::from_millis(1000 / u64::from(options.frames_per_second.unwrap_or(30).clamp(1, 120)));
        std::thread::spawn(move || {
            let mut number = 0u64;
            while !state.stopped.load(Ordering::SeqCst) {
                number += 1;
                let mend = state.mend_wanted.swap(false, Ordering::SeqCst);
                let mends = mend && state.can_build.load(Ordering::SeqCst);
                let keyframe =
                    state.keyframe_wanted.swap(false, Ordering::SeqCst) || number % 30 == 1 || (mend && !mends);
                let mends = mends && !keyframe;
                let text = format!(
                    "demo window {window} frame {number} inputs {} typed [{}]",
                    state.inputs.load(Ordering::SeqCst),
                    state.typed.lock().unwrap()
                );
                let timestamp_us = now_us();
                if keyframe {
                    state.last_keyframe_us.store(timestamp_us, Ordering::SeqCst);
                    state.can_build.store(false, Ordering::SeqCst);
                }
                sink.frame(VideoFrame {
                    keyframe,
                    mends,
                    timestamp_us,
                    data: text.into_bytes(),
                });
                std::thread::sleep(interval);
            }
        });
        Ok(Picture {
            width,
            height,
            codec: "test".to_string(),
        })
    }

    fn stop(&self, capture: u64) {
        if let Some(state) = self.captures.lock().unwrap().remove(&capture) {
            state.stopped.store(true, Ordering::SeqCst);
            state.sink.lock().unwrap().take();
        }
    }

    fn input(&self, capture: u64, event: InputEvent) -> Result<(), Refusal> {
        let captures = self.captures.lock().unwrap();
        let state = captures
            .get(&capture)
            .ok_or_else(|| "that window is not open".to_string())?;
        state.inputs.fetch_add(1, Ordering::SeqCst);
        if let InputEvent::Text { text } = event {
            state.typed.lock().unwrap().push_str(&text);
        }
        Ok(())
    }

    fn request_keyframe(&self, capture: u64) {
        if let Some(state) = self.captures.lock().unwrap().get(&capture) {
            state.keyframe_wanted.store(true, Ordering::SeqCst);
        }
    }

    fn decoded(&self, capture: u64, timestamp_us: u64) {
        if let Some(state) = self.captures.lock().unwrap().get(&capture)
            && timestamp_us >= state.last_keyframe_us.load(Ordering::SeqCst)
        {
            state.can_build.store(true, Ordering::SeqCst);
        }
    }

    fn hear(&self, capture: u64, bitrate: Option<u32>) -> Result<(), String> {
        let captures = self.captures.lock().unwrap();
        let state = Arc::clone(captures.get(&capture).ok_or("that window is not open")?);
        let mine = state.sounding.fetch_add(1, Ordering::SeqCst) + 1;
        let sink = state.sink.lock().unwrap().clone();
        let (Some(sink), Some(bitrate)) = (sink, bitrate) else {
            return Ok(());
        };
        std::thread::spawn(move || {
            let began = Instant::now();
            for number in 0u32.. {
                if state.stopped.load(Ordering::SeqCst) || state.sounding.load(Ordering::SeqCst) != mine {
                    return;
                }
                let packet = SoundPacket {
                    number,
                    timestamp_us: now_us(),
                    data: format!("demo sound {number} at {bitrate}").into_bytes(),
                };
                sink.sound(packet, 1.0);
                let due = began + Duration::from_micros(PACKET_US) * (number + 1);
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
        });
        Ok(())
    }

    fn request_mend(&self, capture: u64) {
        if let Some(state) = self.captures.lock().unwrap().get(&capture) {
            state.mend_wanted.store(true, Ordering::SeqCst);
        }
    }
}
