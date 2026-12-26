//! Each watch process and the local app choose from the same set of live viewers.
//! A new connection alone is not evidence that the person moved there.
use yonda_protocol::attention::{AlertSettings, ViewerActivity};

#[derive(Debug, Clone)]
pub struct Viewer {
    pub activity: ViewerActivity,
    pub reported: u64,
    pub connection: u32,
}

impl Viewer {
    fn rank(&self, now: u64) -> (Option<u64>, u64, &str, u32) {
        let activity = &self.activity;
        let recent = activity
            .interaction
            .map(|age| self.reported.saturating_sub(age))
            .filter(|at| now.saturating_sub(*at) < 120);
        (
            recent,
            self.reported.saturating_sub(activity.idle),
            &activity.device,
            self.connection,
        )
    }
}

/// A specific viewer that cannot receive notifications falls back to the host.
pub fn receives(settings: &AlertSettings, viewers: &[Viewer], connection: Option<u32>, now: u64) -> bool {
    let destination = settings.destination.as_str();
    if destination == "all" {
        return true;
    }
    if destination == "local" {
        return connection.is_none();
    }
    let chosen = viewers
        .iter()
        .filter(|v| v.activity.available && (matches!(destination, "" | "auto") || v.activity.device == destination))
        .max_by_key(|v| v.rank(now));
    chosen.map(|v| v.connection) == connection
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewer(connection: u32, idle: u64, interaction: Option<u64>) -> Viewer {
        Viewer {
            connection,
            reported: 500,
            activity: ViewerActivity {
                device: format!("device-{connection}"),
                label: String::new(),
                available: true,
                idle,
                interaction,
            },
        }
    }

    #[test]
    fn one_recipient_across_activity_changes_reconnects_and_locks() {
        let auto = AlertSettings::default();
        let mut live = [viewer(1, 12, Some(12)), viewer(2, 0, None)];
        let recipients = |s: &AlertSettings, v: &[Viewer], at| {
            [None, Some(1), Some(2)]
                .into_iter()
                .filter(|id| receives(s, v, *id, at))
                .collect::<Vec<_>>()
        };
        assert_eq!(recipients(&auto, &live, 501), [Some(1)]);
        assert_eq!(recipients(&auto, &live, 620), [Some(2)]);
        live[1].activity.interaction = Some(1);
        assert_eq!(recipients(&auto, &live, 501), [Some(2)]);
        live[1].activity.available = false;
        assert_eq!(recipients(&auto, &live, 501), [Some(1)]);
        assert_eq!(recipients(&auto, &[], 501), [None]);
        let mut pin = AlertSettings {
            destination: "device-2".into(),
            ..auto
        };
        assert_eq!(recipients(&pin, &live, 501), [None]);
        live[1].activity.available = true;
        assert_eq!(recipients(&pin, &live, 501), [Some(2)]);
        pin.destination = "all".into();
        assert_eq!(recipients(&pin, &live, 501), [None, Some(1), Some(2)]);
        pin.destination = "local".into();
        assert_eq!(recipients(&pin, &live, 501), [None]);
    }
}
