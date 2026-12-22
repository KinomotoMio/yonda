//! Calls as the app sees them: what agents on this machine ask, and handing back what the
//! person answers. The types are the core's own; their fields are described to UniFFI here.

use std::sync::Arc;

pub use yonda_host::calls::{CallState, Standing};
pub use yonda_protocol::call::{Answer, Call, Caller, Page, Pointed, Seen, Verdict};

use crate::YondaError;

#[uniffi::remote(Record)]
pub struct Page {
    pub port: u16,
    pub connect_host: String,
    pub path: String,
}

#[uniffi::remote(Record)]
pub struct Call {
    pub number: u32,
    pub at: u64,
    pub question: String,
    pub page: Page,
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
pub struct Answer {
    pub at: u64,
    pub verdict: Verdict,
    pub words: Option<String>,
    pub seen: Option<Seen>,
    pub pointed: Option<Pointed>,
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
