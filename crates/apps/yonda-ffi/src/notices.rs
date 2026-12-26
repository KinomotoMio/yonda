//! Notices as the app sees them: which agents on this machine stopped or wait. There is
//! nothing to hand back. The types are the core's own; their fields are described to UniFFI
//! here.

use std::sync::Arc;

pub use yonda_protocol::notice::{AgentApp, Notice, NoticeAbout};

use crate::YondaError;

#[uniffi::remote(Enum)]
pub enum NoticeAbout {
    Stopped,
    Asks,
    Permission,
    Unknown,
}

#[uniffi::remote(Record)]
pub struct AgentApp {
    pub name: String,
    pub bundle: Option<String>,
    pub pid: Option<u32>,
}

#[uniffi::remote(Record)]
pub struct Notice {
    pub id: String,
    pub session: String,
    pub at: u64,
    pub about: NoticeAbout,
    pub words: Option<String>,
    pub options: Vec<String>,
    pub project: Option<String>,
    pub agent: Option<String>,
    pub app: Option<AgentApp>,
}

/// The notices kept on this machine for this user.
#[derive(uniffi::Object)]
pub struct NoticeDesk {
    #[cfg(unix)]
    notices: yonda_host::notices::Notices,
}

#[uniffi::export]
impl NoticeDesk {
    /// `directory` is where Yonda keeps its state, if not the usual place.
    #[uniffi::constructor]
    pub fn open(directory: Option<String>) -> Arc<Self> {
        #[cfg(not(unix))]
        let _ = directory;
        Arc::new(NoticeDesk {
            #[cfg(unix)]
            notices: directory.map_or_else(yonda_unix::notices::here, |directory| {
                yonda_unix::notices::under(std::path::Path::new(&directory))
            }),
        })
    }

    /// Those that stand, the latest first: at most one for a conversation. One that is no
    /// longer among them is to be taken back.
    pub fn standing(&self) -> Result<Vec<Notice>, YondaError> {
        #[cfg(unix)]
        return self.notices.standing(crate::now()).map_err(YondaError::new);
        #[cfg(not(unix))]
        Ok(Vec::new())
    }
}

/// Whether the person sees for themselves what the notice tells. `in_front` is the bundle
/// identifier of the application in front here or, for a notice of another machine, of the one
/// whose window of that machine they are working in.
#[uniffi::export]
pub fn notice_is_seen(notice: Notice, in_front: Option<String>, is_at_the_screen: bool) -> bool {
    yonda_host::notices::is_seen(&notice, in_front.as_deref(), is_at_the_screen)
}

/// Whether the person can have what is on the screen here before them: it is not locked, and they
/// are not connected to this machine from another device. Where that cannot be told, they can.
#[uniffi::export]
pub fn person_is_at_the_screen() -> bool {
    #[cfg(unix)]
    return yonda_unix::presence::here().is_at_the_screen();
    #[cfg(not(unix))]
    true
}

pub use yonda_protocol::attention::{AlertSettings, Reminders, ViewerActivity};

#[uniffi::remote(Enum)]
pub enum Reminders {
    Always,
    Remote,
    Never,
}

#[uniffi::remote(Record)]
pub struct AlertSettings {
    pub reminders: Reminders,
    pub destination: String,
    pub label: String,
}

#[uniffi::remote(Record)]
pub struct ViewerActivity {
    pub device: String,
    pub label: String,
    pub available: bool,
    pub idle: u64,
    pub interaction: Option<u64>,
}

#[uniffi::export]
pub fn alert_settings() -> AlertSettings {
    #[cfg(unix)]
    return yonda_unix::attention::preferences();
    #[cfg(not(unix))]
    AlertSettings::default()
}

#[uniffi::export]
pub fn save_alert_settings(settings: AlertSettings) -> Result<(), YondaError> {
    #[cfg(unix)]
    return yonda_unix::attention::save(&settings).map_err(YondaError::new);
    #[cfg(not(unix))]
    Err(YondaError::new("Not available"))
}

#[derive(uniffi::Record)]
pub struct AlertViewer {
    pub device: String,
    pub label: String,
    pub available: bool,
    pub selected: bool,
}

#[uniffi::export]
pub fn alert_viewers() -> Vec<AlertViewer> {
    #[cfg(unix)]
    {
        let live = yonda_unix::attention::viewers();
        let settings = alert_settings();
        let at = crate::now();
        live.iter()
            .map(|v| AlertViewer {
                device: v.activity.device.clone(),
                label: v.activity.label.clone(),
                available: v.activity.available,
                selected: yonda_host::attention::receives(&settings, &live, Some(v.connection), at),
            })
            .collect()
    }
    #[cfg(not(unix))]
    Vec::new()
}

#[uniffi::export]
pub fn notify_here() -> bool {
    #[cfg(unix)]
    return yonda_unix::attention::notify_here();
    #[cfg(not(unix))]
    true
}

#[uniffi::export]
pub fn screen_is_locked() -> bool {
    #[cfg(unix)]
    return yonda_unix::presence::is_locked().unwrap_or(false);
    #[cfg(not(unix))]
    false
}
