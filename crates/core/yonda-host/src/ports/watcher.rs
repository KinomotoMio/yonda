use std::time::{Duration, Instant};

use yonda_protocol::{HostMessage, ListeningPort};

use yonda_protocol::call::Kept;
use yonda_protocol::notice::Notice;

use super::{MirrorPolicy, PortSource, ProjectResolver};
use crate::calls::{CallState, Calls, state};
use crate::notices::Notices;

/// The host side of port mirroring: reports the ports worth mirroring, and again whenever
/// they change. Knows nothing about where its messages go, or how ports are found.
pub struct PortWatcher {
    source: Box<dyn PortSource>,
    /// `None` offers every listening port.
    policy: Option<MirrorPolicy>,
    resolver: ProjectResolver,
    /// This machine's name, for the greeting a client sees.
    hostname: Option<String>,
    pub interval: Duration,
    /// With nothing to report for this long, a `ping` goes out — which is also how an
    /// orphaned watcher finds out nobody is listening any more.
    pub idle_limit: Duration,
    /// Whether what the client writes is read here, which it is then told.
    pub listens: bool,
    /// Where agents on this machine leave their calls, to be passed on too.
    pub calls: Option<Calls>,
    /// Where it is noted that an agent on this machine stopped or waits, likewise.
    pub notices: Option<Notices>,
}

impl PortWatcher {
    /// Seam (entry): a platform hands over its port source, the policy and the resolver made from what
    /// it knows, and the machine's name.
    pub fn new(
        source: Box<dyn PortSource>,
        policy: Option<MirrorPolicy>,
        resolver: ProjectResolver,
        hostname: Option<String>,
    ) -> Self {
        PortWatcher {
            source,
            policy,
            resolver,
            hostname,
            interval: Duration::from_secs(1),
            idle_limit: Duration::from_secs(10),
            listens: false,
            calls: None,
            notices: None,
        }
    }

    pub fn current_ports(&mut self) -> Vec<ListeningPort> {
        let calls = self.current_calls();
        self.ports_with(&calls)
    }

    /// A page the person is called to is offered whatever the policy makes of its server.
    fn ports_with(&mut self, calls: &[Kept]) -> Vec<ListeningPort> {
        let mut ports = self.source.scan(&mut self.resolver);
        if let Some(policy) = &self.policy {
            let called = |port: u16| {
                let mut waiting = calls.iter().filter(|kept| state(kept) == CallState::Waiting);
                waiting.any(|kept| kept.call.pages().any(|page| page.port == port))
            };
            ports.retain(|port| policy.should_mirror(port) || called(port.port));
        }
        // Of one that would not be stopped nothing is said that is needed to ask for it.
        for port in &mut ports {
            if !self.policy.as_ref().is_some_and(|policy| policy.should_mirror(port)) {
                (port.started, port.agent) = (None, None);
            }
        }
        ports
    }

    /// None where calls cannot be read: there is nobody here to tell why.
    fn current_calls(&self) -> Vec<Kept> {
        let calls = self.calls.as_ref().map(Calls::for_elsewhere);
        calls.and_then(Result::ok).unwrap_or_default()
    }

    /// `None` where none are kept, or they cannot be read.
    fn current_notices(&self) -> Option<Vec<Notice>> {
        let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs());
        self.notices.as_ref()?.standing(now).ok()
    }

    /// Emits a `hello`, then a `snapshot` on every change, and the `calls` and `notices`
    /// likewise. That no notice stands is said at first, too: whoever was connected before may
    /// still show one. Returns when `emit` returns false, meaning the consumer is gone.
    pub fn run(&mut self, emit: impl FnMut(&HostMessage) -> bool) {
        self.run_routed(|| None, emit)
    }

    /// A change of recipient must reach an idle client even when no call has changed.
    pub fn run_routed(&mut self, mut route: impl FnMut() -> Option<bool>, mut emit: impl FnMut(&HostMessage) -> bool) {
        let hello = HostMessage {
            listens: self.listens,
            notify: self.listens.then_some(false),
            ..HostMessage::hello(self.hostname.clone())
        };
        if !emit(&hello) {
            return;
        }
        let mut last: Option<Vec<ListeningPort>> = None;
        let mut last_calls = Vec::new();
        let mut last_notices = None;
        let mut last_write = Instant::now();
        let mut previous = None;
        loop {
            let notify = route();
            if notify != previous {
                if !emit(&HostMessage {
                    notify: Some(notify.unwrap_or(false)),
                    ..HostMessage::ping()
                }) {
                    return;
                }
                previous = notify;
                last_write = Instant::now();
            }
            let calls = self.current_calls();
            let ports = self.ports_with(&calls);
            if last.as_ref() != Some(&ports) {
                if !emit(&HostMessage::snapshot(ports.clone())) {
                    return;
                }
                last = Some(ports);
                last_write = Instant::now();
            } else if last_write.elapsed() >= self.idle_limit {
                if !emit(&HostMessage::ping()) {
                    return;
                }
                last_write = Instant::now();
            }
            // After the ports, so that a page is there by the time the call about it is.
            if calls != last_calls {
                if !emit(&HostMessage::calls(calls.clone())) {
                    return;
                }
                last_calls = calls;
                last_write = Instant::now();
            }
            // After the calls, so that who hears of an agent by a call knows it.
            if let Some(notices) = self.current_notices()
                && last_notices.as_ref() != Some(&notices)
            {
                if !emit(&HostMessage::notices(notices.clone())) {
                    return;
                }
                last_notices = Some(notices);
                last_write = Instant::now();
            }
            std::thread::sleep(self.interval);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use yonda_protocol::Kind;

    use crate::ports::Entry;

    use super::*;

    /// Plays back a fixed sequence of scans, repeating the last one.
    struct Scripted(VecDeque<Vec<ListeningPort>>);

    impl PortSource for Scripted {
        fn scan(&mut self, _resolver: &mut ProjectResolver) -> Vec<ListeningPort> {
            if self.0.len() > 1 {
                self.0.pop_front().unwrap()
            } else {
                self.0[0].clone()
            }
        }
    }

    fn port(number: u16, cwd: &str) -> ListeningPort {
        ListeningPort {
            port: number,
            connect_host: "127.0.0.1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: Some(cwd.to_string()),
            project: None,
            worktree: false,
            started: None,
            agent: None,
        }
    }

    fn watcher(scans: Vec<Vec<ListeningPort>>, policy: Option<MirrorPolicy>) -> PortWatcher {
        let mut watcher = PortWatcher::new(
            Box::new(Scripted(scans.into())),
            policy,
            ProjectResolver::new(|_| Entry::Nothing),
            Some("a host".to_string()),
        );
        watcher.interval = Duration::from_millis(1);
        watcher.idle_limit = Duration::from_millis(20);
        watcher
    }

    fn collect(watcher: &mut PortWatcher, count: usize) -> Vec<HostMessage> {
        let mut seen = Vec::new();
        watcher.run(|message| {
            seen.push(message.clone());
            seen.len() < count
        });
        seen
    }

    #[test]
    fn greets_then_reports_only_changes_and_pings_when_idle() {
        let web = port(3000, "/Users/someone/app");
        let api = port(4000, "/Users/someone/app");
        let mut watcher = watcher(
            vec![vec![web.clone()], vec![web.clone()], vec![web.clone(), api.clone()]],
            None,
        );

        let seen = collect(&mut watcher, 4);
        assert_eq!(seen[0].kind, Kind::Hello);
        assert_eq!(seen[0].version, Some(yonda_protocol::PROTOCOL_VERSION));
        assert_eq!(seen[1], HostMessage::snapshot(vec![web.clone()]));
        assert_eq!(seen[2], HostMessage::snapshot(vec![web, api]));
        assert_eq!(seen[3], HostMessage::ping());
    }

    #[test]
    fn the_policy_decides_what_is_offered() {
        let project = port(3000, "/Users/someone/app");
        let chat_app = port(4001, "/Users/someone/Library/Containers/chat");
        let scans = vec![vec![project.clone(), chat_app.clone()]];

        let policy = MirrorPolicy::new("/Users/someone", 49152);
        assert_eq!(
            watcher(scans.clone(), Some(policy)).current_ports(),
            vec![project.clone()]
        );
        assert_eq!(watcher(scans, None).current_ports(), vec![project, chat_app]);
    }

    #[test]
    fn only_a_server_that_would_be_stopped_says_what_is_needed_to_ask() {
        use crate::calls::tests::{Memory, about};

        let known = |number: u16, cwd: &str| ListeningPort {
            started: Some(5),
            agent: Some("Codex".to_string()),
            ..port(number, cwd)
        };
        // The second is offered only because somebody is called to its page.
        let scans = vec![vec![known(3000, "/Users/someone/app"), known(4001, "/opt/tool")]];
        let calls = Calls::new(Memory::default());
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        calls.make(about("4001", "Good?", None), &scans[0], now).unwrap();
        let mut watcher = watcher(scans.clone(), Some(MirrorPolicy::new("/Users/someone", 49152)));
        watcher.calls = Some(calls);
        assert_eq!(
            watcher.current_ports(),
            [known(3000, "/Users/someone/app"), port(4001, "/opt/tool")]
        );
        watcher.policy = None;
        assert!(
            watcher
                .current_ports()
                .iter()
                .all(|port| port.started.is_none() && port.agent.is_none())
        );
    }

    #[test]
    fn stops_as_soon_as_nobody_is_listening() {
        let mut watcher = watcher(vec![vec![]], None);
        assert_eq!(collect(&mut watcher, 1).len(), 1);
    }

    #[test]
    fn notices_that_stand_are_told_after_the_ports_and_only_when_they_change() {
        use crate::notices::tests::{Memory, news};
        use yonda_protocol::notice::NoticeAbout;

        let notices = Notices::new(Memory::default());
        let now = std::time::UNIX_EPOCH.elapsed().unwrap();
        notices.post(news("a", NoticeAbout::Stopped, "Done."), now).unwrap();
        let mut watcher = watcher(vec![vec![]], None);
        watcher.notices = Some(notices);
        let kinds: Vec<Kind> = collect(&mut watcher, 4).iter().map(|message| message.kind).collect();
        assert_eq!(kinds, [Kind::Hello, Kind::Snapshot, Kind::Notices, Kind::Ping]);
    }

    #[test]
    fn that_no_notice_stands_is_told_at_first() {
        let mut watcher = watcher(vec![vec![]], None);
        watcher.notices = Some(Notices::new(crate::notices::tests::Memory::default()));
        let seen = collect(&mut watcher, 4);
        assert_eq!(seen[2], HostMessage::notices(Vec::new()));
        assert_eq!(seen[3], HostMessage::ping());
    }
}
