//! Calls as the app sees them: what agents on this machine ask, and handing back what the
//! person answers. The types are the core's own; their fields are described to UniFFI here.

use std::sync::Arc;

pub use yonda_host::calls::{CallState, Standing};
pub use yonda_protocol::call::{
    Answer, Call, Caller, Mark, Page, PictureMark, PictureReference, Pointed, Reply, Seen, Verdict, Version, Wants,
    WindowPicture,
};

use crate::YondaError;

#[uniffi::remote(Record)]
pub struct Page {
    pub port: u16,
    pub connect_host: String,
    pub path: String,
}

#[uniffi::remote(Enum)]
pub enum Wants {
    Hands,
    Nothing,
    Answer,
}

#[uniffi::remote(Record)]
pub struct Mark {
    pub selector: String,
    pub note: Option<String>,
}

#[uniffi::remote(Record)]
pub struct Version {
    pub name: String,
    pub page: Page,
    pub project: Option<String>,
    pub served_from: Option<String>,
}

#[uniffi::remote(Record)]
pub struct Call {
    pub number: u32,
    pub at: u64,
    pub question: String,
    pub wants: Wants,
    #[uniffi(default = None)]
    pub about: Option<String>,
    #[uniffi(default = [])]
    pub options: Vec<String>,
    pub page: Option<Page>,
    #[uniffi(default = [])]
    pub marks: Vec<Mark>,
    #[uniffi(default = [])]
    pub versions: Vec<Version>,
    #[uniffi(default = None)]
    pub window: Option<String>,
    #[uniffi(default = None)]
    pub on_picture: Option<PictureReference>,
    pub project: Option<String>,
    pub served_from: Option<String>,
    pub caller: Option<Caller>,
}

#[uniffi::remote(Record)]
pub struct Caller {
    pub agent: Option<String>,
    pub task: Option<String>,
    pub session: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum Verdict {
    Good,
    Said,
    SetAside,
}

#[uniffi::remote(Record)]
pub struct Seen {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[uniffi::remote(Record)]
pub struct Pointed {
    pub selector: String,
    pub element: String,
    pub text: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[uniffi::remote(Record)]
pub struct PictureMark {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[uniffi::remote(Record)]
pub struct PictureReference {
    pub source: u32,
    pub source_at: u64,
    pub app: String,
    pub width: u32,
    pub height: u32,
    pub mark: PictureMark,
}

#[uniffi::remote(Record)]
pub struct WindowPicture {
    pub width: u32,
    pub height: u32,
    #[uniffi(default = None)]
    pub mark: Option<PictureMark>,
}

#[uniffi::remote(Record)]
pub struct Reply {
    pub mark: u32,
    pub verdict: Verdict,
    pub words: Option<String>,
}

#[uniffi::remote(Record)]
pub struct Answer {
    pub at: u64,
    pub verdict: Verdict,
    pub words: Option<String>,
    #[uniffi(default = None)]
    pub chosen: Option<String>,
    #[uniffi(default = false)]
    pub cannot: bool,
    #[uniffi(default = [])]
    pub replies: Vec<Reply>,
    #[uniffi(default = [])]
    pub missing: Vec<u32>,
    pub seen: Option<Seen>,
    pub pointed: Option<Pointed>,
    #[uniffi(default = None)]
    pub window_picture: Option<WindowPicture>,
    pub picture: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum CallState {
    Waiting,
    Answered,
    Taken,
    Withdrawn,
    Replaced { by: u32 },
}

#[uniffi::remote(Enum)]
pub enum Standing {
    Same,
    Gone,
    Another { project: Option<String> },
}

/// A call and how far it has come.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CallProgress {
    pub call: Call,
    pub state: CallState,
    /// The person said not now. It still waits, and they are to be told of it again then, in
    /// seconds since 1970.
    pub later: Option<u64>,
}

/// The calls kept on this machine for this user.
#[derive(uniffi::Object)]
pub struct CallDesk {
    #[cfg(unix)]
    calls: yonda_host::calls::Calls,
}

#[uniffi::export]
impl CallDesk {
    /// `directory` is where Yonda keeps its state, if not the usual place.
    #[uniffi::constructor]
    pub fn open(directory: Option<String>) -> Arc<Self> {
        #[cfg(not(unix))]
        let _ = directory;
        Arc::new(CallDesk {
            #[cfg(unix)]
            calls: directory.map_or_else(yonda_unix::calls::here, |directory| {
                yonda_unix::calls::under(std::path::Path::new(&directory))
            }),
        })
    }

    /// Every call of the last week, the latest first.
    pub fn progress(&self) -> Result<Vec<CallProgress>, YondaError> {
        #[cfg(unix)]
        {
            let kept = self.calls.kept().map_err(YondaError::new)?;
            Ok(kept
                .into_iter()
                .map(|kept| CallProgress {
                    state: yonda_host::calls::state(&kept),
                    later: kept.later,
                    call: kept.call,
                })
                .collect())
        }
        #[cfg(not(unix))]
        Ok(Vec::new())
    }

    /// Whether the page a call is about is still the one being served.
    pub fn standing(&self, call: Call) -> Standing {
        #[cfg(unix)]
        if let Some(ports) = yonda_unix::ports::listening() {
            return yonda_host::calls::standing(&call, &ports);
        }
        let _ = call;
        Standing::Same
    }

    /// The same of each of its versions, in their order.
    pub fn standings(&self, call: Call) -> Vec<Standing> {
        #[cfg(unix)]
        if !call.versions.is_empty()
            && let Some(ports) = yonda_unix::ports::listening()
        {
            return yonda_host::calls::standings(&call, &ports);
        }
        call.versions.iter().map(|_| Standing::Same).collect()
    }

    /// The person says not now: the call stays, and they are to be told of it again after so
    /// many seconds, or as long as is usual. Returns when that is, in seconds since 1970.
    pub fn put_off(&self, number: u32, seconds: Option<u64>) -> Result<u64, YondaError> {
        #[cfg(unix)]
        {
            self.calls
                .put_off(number, crate::now(), seconds)
                .map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (number, seconds);
            Err(YondaError::new("calls are not available on this platform yet"))
        }
    }

    /// Gets the original PNG only when the person opens a question about that picture.
    /// This may wait for the host, so keep it off the drawing thread.
    pub fn picture(&self, number: u32) -> Result<Vec<u8>, YondaError> {
        #[cfg(unix)]
        {
            self.calls.picture(number, crate::now()).map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = number;
            Err(YondaError::new("calls are not available on this platform yet"))
        }
    }

    /// Hands the person's answer to the agent, with a picture (PNG) of what they saw.
    pub fn answer(&self, number: u32, answer: Answer, picture: Option<Vec<u8>>) -> Result<(), YondaError> {
        #[cfg(unix)]
        {
            self.calls
                .answer(number, &answer, picture.as_deref())
                .map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (number, answer, picture);
            Err(YondaError::new("calls are not available on this platform yet"))
        }
    }
}
