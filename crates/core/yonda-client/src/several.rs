//! Several windows of a host open here at once: how many, which of them are heard, and which
//! one is the same after the connection was lost.

use yonda_protocol::attach::{WindowInfo, WindowKind};

/// How many windows of a host are open at once at most.
///
/// Each has its own pacer. On a path of 3 Mbit/s, four
/// that move leave the one that is worked in several times the delay it has alone, or no
/// picture at all (docs/streaming.md, "Several windows at once").
pub const MOST_WINDOWS: usize = 2;

/// A ceiling for a second visible picture. Start low, then allow up to a quarter of
/// what the foreground is actually using within its target. Do not follow a burst
/// into a queue. Round down so small changes need no message.
///
/// Seam (entry): the client supplies the latest foreground report, or zeros at first.
pub fn background_bitrate(target: u32, sent: u32, delay_ms: u32) -> u32 {
    if delay_ms > 150 {
        return 250_000;
    }
    (target.min(sent) / 1_000_000).clamp(1, 16) * 250_000
}

/// A window that is open here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWindow {
    pub window: WindowInfo,
    /// Higher for one that was used later.
    pub last_used: u64,
}

fn is_same_application(one: &WindowInfo, other: &WindowInfo) -> bool {
    match (&one.bundle, &other.bundle) {
        (Some(one), Some(other)) => one == other,
        _ => one.app == other.app,
    }
}

/// The window that was open before, among those there are `now`, by the id it has now. Never one
/// like it: the system may have given its number to another application's window since. A display
/// is known by its name, since the host numbers them anew when it starts.
///
/// Seam (entry): the caller supplies the window as it was last listed and a new list.
pub fn same_window(before: &WindowInfo, now: &[WindowInfo]) -> Option<u32> {
    let is_it = |window: &&WindowInfo| {
        window.kind == before.kind
            && match before.kind {
                WindowKind::Window => window.id == before.id && is_same_application(before, window),
                WindowKind::Display => window.title == before.title,
            }
    };
    let found: Vec<_> = now.iter().filter(is_it).collect();
    // Two displays of one make have one name.
    match found[..] {
        [one] => Some(one.id),
        _ => found
            .iter()
            .find(|window| window.id == before.id)
            .map(|window| window.id),
    }
}

/// Which of the open windows are heard, so that nothing is heard twice. A window brings the
/// sound of its whole application, and a display that of all of them.
///
/// Seam (entry): the caller supplies what is open whenever that, or which was used last, changes.
pub fn heard_from(open: &[OpenWindow]) -> Vec<u32> {
    let mut latest: Vec<_> = open.iter().collect();
    latest.sort_by_key(|open| std::cmp::Reverse(open.last_used));
    if let Some(display) = latest.iter().find(|open| open.window.kind == WindowKind::Display) {
        return vec![display.window.id];
    }
    let mut heard: Vec<&WindowInfo> = Vec::new();
    for open in latest {
        if !heard.iter().any(|other| is_same_application(other, &open.window)) {
            heard.push(&open.window);
        }
    }
    heard.iter().map(|window| window.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_picture_only_grows_with_timely_foreground_traffic() {
        assert_eq!(background_bitrate(0, 0, 0), 250_000);
        assert_eq!(background_bitrate(16_000_000, 350_000, 30), 250_000);
        assert_eq!(background_bitrate(2_000_000, 9_000_000, 40), 500_000);
        assert_eq!(background_bitrate(16_000_000, 12_800_000, 40), 3_000_000);
        assert_eq!(background_bitrate(40_000_000, 40_000_000, 40), 4_000_000);
        assert_eq!(background_bitrate(16_000_000, 12_000_000, 300), 250_000);
    }

    fn window(id: u32, app: &str, bundle: Option<&str>) -> WindowInfo {
        WindowInfo {
            id,
            title: format!("{app} {id}"),
            app: app.into(),
            bundle: bundle.map(String::from),
            width: 800,
            height: 600,
            kind: WindowKind::Window,
            deeds: Vec::new(),
        }
    }

    fn display(id: u32, title: &str) -> WindowInfo {
        WindowInfo {
            title: title.into(),
            kind: WindowKind::Display,
            ..window(id, "Desktop", None)
        }
    }

    #[test]
    fn a_window_is_the_same_by_its_number_and_its_application() {
        let before = window(7, "Editor", Some("com.editor"));
        for (now, same) in [
            (vec![window(7, "Editor", Some("com.editor"))], Some(7)),
            // The system's language was changed, or the host was replaced by an older one.
            (vec![window(7, "编辑器", Some("com.editor"))], Some(7)),
            (vec![window(7, "Editor", None)], Some(7)),
            // Another by that number, and one like it.
            (vec![window(7, "Mail", Some("com.mail"))], None),
            (vec![window(7, "Editor", Some("com.other.editor"))], None),
            (vec![window(8, "Editor", Some("com.editor"))], None),
            (vec![display(7, "Editor 7")], None),
            (vec![], None),
        ] {
            assert_eq!(same_window(&before, &now), same, "{now:?}");
        }
        let renamed = WindowInfo {
            title: "another file".into(),
            ..before.clone()
        };
        assert_eq!(same_window(&before, &[renamed]), Some(7));
    }

    #[test]
    fn a_display_is_the_same_by_its_name() {
        let before = display(1000, "Studio Display");
        let other = display(1000, "Built-in");
        assert_eq!(
            same_window(&before, &[other.clone(), display(1001, "Studio Display")]),
            Some(1001)
        );
        assert_eq!(same_window(&before, &[other]), None);
        // Two of a name.
        let two = [display(1000, "Studio Display"), display(1001, "Studio Display")];
        assert_eq!(same_window(&before, &two), Some(1000));
        assert_eq!(
            same_window(&display(1002, "Studio Display"), &two),
            None,
            "which one is not known"
        );
    }

    #[test]
    fn each_application_is_heard_once_and_a_display_alone() {
        let editor = |id| window(id, "Editor", Some("com.editor"));
        let mail = window(3, "Mail", None);
        for (open, heard) in [
            (vec![], vec![]),
            (vec![(editor(1), 0)], vec![1]),
            (vec![(editor(1), 5), (editor(2), 4)], vec![1]),
            (vec![(editor(1), 5), (editor(2), 6)], vec![2]),
            (vec![(editor(1), 5), (mail.clone(), 6)], vec![3, 1]),
            (vec![(editor(1), 5), (mail.clone(), 6), (editor(2), 7)], vec![2, 3]),
            (vec![(editor(1), 9), (display(1000, "a"), 1)], vec![1000]),
            (vec![(display(1000, "a"), 1), (display(1001, "b"), 2)], vec![1001]),
        ] {
            let open: Vec<_> = (open.into_iter())
                .map(|(window, last_used)| OpenWindow { window, last_used })
                .collect();
            assert_eq!(heard_from(&open), heard, "{open:?}");
        }
    }
}
