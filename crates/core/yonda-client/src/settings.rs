//! What a client can be told to do differently. The programs read it once, from wherever
//! their platform keeps such things, and hand the result down.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientSettings {
    /// Whether a host is taken up on the direct connection it offers for the video.
    pub direct: bool,
    /// Whether to say, on standard error, what became of the direct connection.
    pub notes: bool,
}

impl Default for ClientSettings {
    fn default() -> Self {
        ClientSettings {
            direct: true,
            notes: false,
        }
    }
}

impl ClientSettings {
    /// Reads the settings from named values, which `lookup` finds: on a desktop, the
    /// variables of the environment.
    ///
    /// `YONDA_DIRECT=off` keeps everything inside the connection the host was reached on.
    /// `YONDA_TRACE`, set to anything, asks for the notes.
    ///
    /// Seam (entry): a platform says where named settings are found.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        ClientSettings {
            direct: lookup("YONDA_DIRECT").as_deref() != Some("off"),
            notes: lookup("YONDA_TRACE").is_some(),
        }
    }
}
