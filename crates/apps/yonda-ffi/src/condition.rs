//! The app saying how it is and what the system allows it, for `yonda doctor` to read.

use std::sync::Arc;

pub use yonda_protocol::doctor::{Notices, Sharing};

use crate::YondaError;

#[uniffi::remote(Enum)]
pub enum Sharing {
    On,
    Off,
    Failed,
    Unknown,
}

#[uniffi::remote(Enum)]
pub enum Notices {
    Allowed,
    Denied,
    NotAsked,
    Unknown,
}

/// What this process says of itself.
#[derive(uniffi::Object)]
pub struct AppReport {
    #[cfg(unix)]
    report: yonda_unix::condition::AppReport,
}

#[uniffi::export]
impl AppReport {
    /// To be made at launch. `directory` is where Yonda keeps its state, if not the usual place.
    #[uniffi::constructor]
    pub fn opened(directory: Option<String>) -> Arc<Self> {
        #[cfg(not(unix))]
        let _ = directory;
        Arc::new(AppReport {
            #[cfg(unix)]
            report: yonda_unix::condition::AppReport::opened(
                &directory.map_or_else(yonda_unix::system::state_directory, Into::into),
            ),
        })
    }

    /// Says how things stand now. What is nil is not known.
    pub fn say(
        &self,
        sharing: Sharing,
        sees_screen: bool,
        controls: bool,
        notices: Option<Notices>,
        banner: Option<bool>,
        announced: Option<bool>,
    ) -> Result<(), YondaError> {
        #[cfg(unix)]
        {
            self.report
                .say(|condition| {
                    condition.sharing = Some(sharing);
                    condition.sees_screen = Some(sees_screen);
                    condition.controls = Some(controls);
                    condition.notices = notices;
                    condition.banner = banner;
                    condition.announced = announced;
                })
                .map_err(YondaError::new)
        }
        #[cfg(not(unix))]
        {
            let _ = (sharing, sees_screen, controls, notices, banner, announced);
            Err(YondaError::new("not available on this platform yet"))
        }
    }

    /// The app is about to end. Nothing more is said after this.
    pub fn withdraw(&self) {
        #[cfg(unix)]
        self.report.withdraw();
    }
}
