use std::time::{Duration, Instant};

use yonda_protocol::{HostMessage, ListeningPort};

use super::{MirrorPolicy, PortSource, ProjectResolver};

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
        }
    }

    pub fn current_ports(&mut self) -> Vec<ListeningPort> {
        let ports = self.source.scan(&mut self.resolver);
        match &self.policy {
            Some(policy) => policy.filter(ports),
            None => ports,
        }
    }

    /// Emits a `hello`, then a `snapshot` on every change. Returns when `emit` returns false,
    /// meaning the consumer is gone.
    pub fn run(&mut self, mut emit: impl FnMut(&HostMessage) -> bool) {
        if !emit(&HostMessage::hello(self.hostname.clone())) {
            return;
        }
        let mut last: Option<Vec<ListeningPort>> = None;
        let mut last_write = Instant::now();
        loop {
            let ports = self.current_ports();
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
    fn stops_as_soon_as_nobody_is_listening() {
        let mut watcher = watcher(vec![vec![]], None);
        assert_eq!(collect(&mut watcher, 1).len(), 1);
    }
}
