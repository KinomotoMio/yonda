//! What a host program can be told to do differently. The programs read it once, from
//! wherever their platform keeps such things, and hand the result down.

use yonda_protocol::strategy::Choice;

#[derive(Debug, Clone, PartialEq)]
pub struct HostSettings {
    /// Whether clients are offered a direct connection for the video.
    pub direct: bool,
    /// The pacing strategy to use instead of the default one.
    pub pacing: Option<Choice>,
    /// The transport strategy of the direct connection to use instead of the default one.
    pub transport: Option<Choice>,
    /// What a loss is answered with, instead of the default.
    pub repair: Option<Choice>,
}

impl Default for HostSettings {
    fn default() -> Self {
        HostSettings {
            direct: true,
            pacing: None,
            transport: None,
            repair: None,
        }
    }
}

impl HostSettings {
    /// Reads the settings from named values, which `lookup` finds: on a desktop, the
    /// variables of the environment.
    ///
    /// `YONDA_DIRECT=off` keeps everything on the connection a client came in on.
    /// `YONDA_PACING`, `YONDA_TRANSPORT` and `YONDA_REPAIR` name a strategy as `yonda strategies` lists
    /// them: `name`, or `name:key=value,key=value`. What cannot be read as one is passed
    /// over, and `problems` is told.
    ///
    /// Seam (entry): a platform says where named settings are found.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>, mut problems: impl FnMut(String)) -> Self {
        let mut strategy = |variable: &str| {
            let text = lookup(variable).filter(|text| !text.trim().is_empty())?;
            Choice::parse(&text)
                .map_err(|error| problems(format!("{variable}: {error}")))
                .ok()
        };
        HostSettings {
            direct: lookup("YONDA_DIRECT").as_deref() != Some("off"),
            pacing: strategy("YONDA_PACING"),
            transport: strategy("YONDA_TRANSPORT"),
            repair: strategy("YONDA_REPAIR"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_read_is_passed_over_and_said() {
        let given = |name: &str| match name {
            "YONDA_DIRECT" => Some("off".to_string()),
            "YONDA_PACING" => Some("fixed:rate=1000000".to_string()),
            "YONDA_TRANSPORT" => Some("bbr:initial-window".to_string()),
            _ => None,
        };
        let mut problems = Vec::new();
        let settings = HostSettings::from_lookup(given, |problem| problems.push(problem));

        assert!(!settings.direct);
        assert_eq!(settings.pacing.map(|choice| choice.name), Some("fixed".to_string()));
        assert_eq!(settings.transport, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
    }
}
