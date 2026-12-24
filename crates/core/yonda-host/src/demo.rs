//! A window provider with no windows behind it, for checking the channel end to end on any
//! machine: two made-up windows whose "pictures" are lines of text that say what the
//! provider has been asked to do. The codec is `test`, which no real client tries to decode.
//!
//! It mends as an encoder that can would: asked to, its next frame says it mends once the
//! client has decoded the last keyframe or a frame since, and is a keyframe until then.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use yonda_protocol::attach::{CaptureOptions, InputEvent, VideoFrame, WindowInfo};

use crate::share::{FrameSink, Picture, WindowProvider};

#[derive(Default)]
struct Capture {
    stopped: AtomicBool,
    keyframe_wanted: AtomicBool,
    mend_wanted: AtomicBool,
    /// The timestamp of the last keyframe, and whether the client decoded it or one since.
    last_keyframe_us: AtomicU64,
    can_build: AtomicBool,
    inputs: AtomicU64,
    typed: Mutex<String>,
}

#[derive(Default)]
pub struct DemoProvider {
    captures: Mutex<HashMap<u64, Arc<Capture>>>,
}

impl WindowProvider for DemoProvider {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, String> {
        Ok(vec![
            WindowInfo {
                id: 1,
                title: "Demo — terminal".into(),
                app: "Yonda demo".into(),
                bundle: None,
                width: 800,
                height: 600,
                kind: Default::default(),
            },
            WindowInfo {
                id: 2,
                title: "Demo — agent".into(),
                app: "Yonda demo".into(),
                bundle: None,
                width: 1200,
                height: 800,
                kind: Default::default(),
            },
        ])
    }

    fn start(
        &self,
        capture: u64,
        window: u32,
        options: CaptureOptions,
        sink: Arc<dyn FrameSink>,
    ) -> Result<Picture, String> {
        let (width, height) = match window {
            1 => (1600, 1200),
            2 => (2400, 1600),
            _ => return Err(format!("there is no window {window}")),
        };
        let state = Arc::new(Capture::default());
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
                let timestamp_us = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_micros() as u64)
                    .unwrap_or(0);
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
        }
    }

    fn input(&self, capture: u64, event: InputEvent) -> Result<(), String> {
        let captures = self.captures.lock().unwrap();
        let state = captures.get(&capture).ok_or("that window is not open")?;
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

    fn request_mend(&self, capture: u64) {
        if let Some(state) = self.captures.lock().unwrap().get(&capture) {
            state.mend_wanted.store(true, Ordering::SeqCst);
        }
    }
}
