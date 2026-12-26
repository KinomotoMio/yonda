//! A viewer can send a short JSON line in place of an empty keepalive.
//! The times are ages, never readings from different machines' clocks.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reminders {
    Always,
    #[default]
    Remote,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertSettings {
    pub reminders: Reminders,
    /// "auto", "local", "all", or the stable identifier of a specific viewer.
    pub destination: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerActivity {
    pub device: String,
    pub label: String,
    pub available: bool,
    pub idle: u64,
    pub interaction: Option<u64>,
}
