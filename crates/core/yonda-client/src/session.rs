use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use yonda_protocol::call::{Call, CallState, Kept, Standing, standing, standings, state};
use yonda_protocol::notice::Notice;
use yonda_protocol::{HostMessage, Kind, ListeningPort};

use crate::forward::{Forward, ForwardPlan};
use crate::trouble::Trouble;

/// Makes one host port reachable on this device, and takes it away again.
///
/// This is the seam between "what should be mirrored" and "how bytes get to the host".
/// On a desktop the system `ssh` does it; on a phone an embedded SSH client would.
///
/// Seam (platform): implemented by whatever reaches the host on this platform.
pub trait PortForwarder {
    /// `Err` carries the reason the forward could not be set up.
    fn add(&self, forward: &Forward) -> Result<(), String>;
    fn cancel(&self, forward: &Forward);
}

impl<T: PortForwarder + ?Sized> PortForwarder for &T {
    fn add(&self, forward: &Forward) -> Result<(), String> {
        (**self).add(forward)
    }
    fn cancel(&self, forward: &Forward) {
        (**self).cancel(forward)
    }
}

impl<T: PortForwarder + ?Sized> PortForwarder for Arc<T> {
    fn add(&self, forward: &Forward) -> Result<(), String> {
        (**self).add(forward)
    }
    fn cancel(&self, forward: &Forward) {
        (**self).cancel(forward)
    }
}

/// How often a client tells a host that listens that it is still there. Several of them fit in
/// the time after which the host gives it up, so that one held up on the way costs nothing.
pub const SIGN_OF_LIFE_EVERY: Duration = Duration::from_secs(5);

/// Something an app would show or react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorEvent {
    /// None until a host supporting notification selection chooses a recipient.
    Recipient(Option<bool>),
    Connected {
        hostname: Option<String>,
    },
    Mirrored {
        forward: Forward,
        source: ListeningPort,
    },
    Closed {
        forward: Forward,
    },
    /// The local port could not be used (usually taken). It is retried, and reported once.
    Blocked {
        forward: Forward,
        reason: String,
    },
    Disconnected {
        dropped_forwards: usize,
    },
    Reconnecting {
        after: Duration,
    },
    /// An attempt to reach the host failed, and it is tried again: the first ones, or those after
    /// a connection was lost.
    Unreached {
        trouble: Trouble,
        /// What the transport said last. May be empty.
        said: String,
        after: Duration,
    },
    /// All that is running on the host now, after any of it changed. The events above say
    /// what happened to each forward; this is for showing the whole.
    Serving {
        servers: Vec<DevServer>,
    },
    /// What agents on the host ask the person, after any of it changed.
    Calling {
        calls: Vec<HostCall>,
    },
    /// Which agents on the host stopped or wait, after any of it changed. One that is no
    /// longer among them went on.
    Noticing {
        notices: Vec<Notice>,
    },
}

/// A call made on the host, as somebody on this machine is to answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCall {
    pub call: Call,
    pub state: CallState,
    /// The person said not now, and is to be told again then. By the host's clock, in seconds
    /// since 1970.
    pub later: Option<u64>,
    /// Whether the page it is about is still the one served there.
    pub standing: Standing,
    /// The port that leads to the page on this machine; none while there is no such port.
    pub local_port: Option<u16>,
    /// The same of each of its versions, in their order.
    pub versions: Vec<VersionPlace>,
}

/// Where one of the versions of a page is found from this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPlace {
    pub standing: Standing,
    pub local_port: Option<u16>,
}

/// A dev server on the host, as somebody on this machine would look for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevServer {
    /// The project it was started in, with the branch in a worktree.
    pub project: Option<String>,
    pub process: String,
    /// The port on the host.
    pub port: u16,
    /// The port that leads to it on this machine; none while there is no port to be had.
    pub local_port: Option<u16>,
    pub pid: i32,
    /// When its process was started, by which the host knows the one that was seen. Only there
    /// if the host would stop it.
    pub started: Option<u64>,
    /// The agent that started it, as people call it.
    pub agent: Option<String>,
    /// The other ports of the same process, which close with this one.
    pub along: Vec<u16>,
    /// Where on the host it was started: what tells its pages from another project's at the same
    /// port. To compare, not to show.
    pub folder: Option<String>,
}

impl DevServer {
    /// Each of the `ports` as a server, in the same order.
    pub fn of(ports: &[ListeningPort], local_port: impl Fn(u16) -> Option<u16>) -> Vec<DevServer> {
        let along = |port: &ListeningPort| {
            let others = ports
                .iter()
                .filter(|other| other.pid == port.pid && other.port != port.port);
            others.map(|other| other.port).collect()
        };
        let server = |port: &ListeningPort| DevServer {
            project: port.project.clone(),
            process: port.process.clone(),
            port: port.port,
            local_port: local_port(port.port),
            pid: port.pid,
            started: port.started,
            agent: port.agent.clone(),
            along: along(port),
            folder: port.cwd.clone(),
        };
        ports.iter().map(server).collect()
    }
}

/// The state of one connection's mirrored ports. Feed it what the host says; it drives the
/// forwarder and returns what changed. Holds no I/O of its own, so every app can share it.
pub struct MirrorSession<F: PortForwarder> {
    forwarder: F,
    offset: u16,
    active: BTreeMap<u16, Forward>,
    blocked: BTreeMap<u16, Forward>,
    latest: Vec<ListeningPort>,
    /// Take another local port when the one wanted is in use. Both machines of somebody
    /// who builds on both will have something at 5173.
    pub settle_for_another_port: bool,
    told: Option<Vec<DevServer>>,
    calls: Vec<Kept>,
    told_calls: Vec<HostCall>,
    /// `None` until the host has said which there are. One of version 0.2.0 never does.
    notices: Option<Vec<Notice>>,
    told_notices: Option<Vec<Notice>>,
}

impl<F: PortForwarder> MirrorSession<F> {
    pub fn new(forwarder: F, offset: u16) -> Self {
        MirrorSession {
            forwarder,
            offset,
            active: BTreeMap::new(),
            blocked: BTreeMap::new(),
            latest: Vec::new(),
            settle_for_another_port: false,
            told: None,
            calls: Vec::new(),
            told_calls: Vec::new(),
            notices: None,
            told_notices: None,
        }
    }

    /// What is running on the host, if that is different from the last time this was asked.
    pub fn changed(&mut self) -> Option<Vec<DevServer>> {
        let servers = self.servers();
        if self.told.as_ref() == Some(&servers) {
            return None;
        }
        self.told = Some(servers.clone());
        Some(servers)
    }

    /// The calls made on the host, if they or the pages they are about have changed.
    pub fn changed_calls(&mut self) -> Option<Vec<HostCall>> {
        let local_port = |port: u16| self.active.get(&port).map(|forward| forward.local_port);
        let calls: Vec<HostCall> = self
            .calls
            .iter()
            .map(|kept| HostCall {
                call: kept.call.clone(),
                state: state(kept),
                later: kept.later,
                standing: standing(&kept.call, &self.latest),
                local_port: kept.call.page.as_ref().and_then(|page| local_port(page.port)),
                versions: standings(&kept.call, &self.latest)
                    .into_iter()
                    .zip(&kept.call.versions)
                    .map(|(standing, version)| VersionPlace {
                        standing,
                        local_port: local_port(version.page.port),
                    })
                    .collect(),
            })
            .collect();
        if calls == self.told_calls {
            return None;
        }
        self.told_calls.clone_from(&calls);
        Some(calls)
    }

    /// The notices that stand on the host, if they have changed. At first also that there are
    /// none: some may be left of an earlier connection.
    pub fn changed_notices(&mut self) -> Option<Vec<Notice>> {
        if self.notices == self.told_notices {
            return None;
        }
        self.told_notices.clone_from(&self.notices);
        self.notices.clone()
    }

    /// By project, so that the servers of one are together, and those of none come last.
    fn servers(&self) -> Vec<DevServer> {
        let mut servers = DevServer::of(&self.latest, |port| {
            self.active.get(&port).map(|forward| forward.local_port)
        });
        servers
            .sort_by(|a, b| (a.project.is_none(), &a.project, a.port).cmp(&(b.project.is_none(), &b.project, b.port)));
        servers
    }

    /// Sets the forward up, at another local port if it may. `Ok` is the one now in place.
    fn add(&self, forward: &Forward) -> Result<Forward, String> {
        let reason = match self.forwarder.add(forward) {
            Ok(()) => return Ok(forward.clone()),
            Err(reason) => reason,
        };
        if self.settle_for_another_port {
            for further in [10_000, 20_000, 30_000] {
                // Below what systems hand out by themselves, so nothing takes it by chance.
                let Some(local_port) = forward.local_port.checked_add(further).filter(|port| *port < 49_152) else {
                    break;
                };
                let other = Forward {
                    local_port,
                    ..forward.clone()
                };
                if self.forwarder.add(&other).is_ok() {
                    return Ok(other);
                }
            }
        }
        Err(reason)
    }

    /// Forwards in place, keyed by host port.
    pub fn active(&self) -> &BTreeMap<u16, Forward> {
        &self.active
    }

    /// Forwards that could not be set up and are retried, keyed by host port.
    pub fn blocked(&self) -> &BTreeMap<u16, Forward> {
        &self.blocked
    }

    pub fn handle(&mut self, message: &HostMessage) -> Vec<MirrorEvent> {
        match message.kind {
            Kind::Hello => vec![MirrorEvent::Connected {
                hostname: message.hostname.clone(),
            }],
            Kind::Snapshot => {
                self.latest = message.ports.clone().unwrap_or_default();
                self.reconcile()
            }
            Kind::Calls => {
                self.calls = message.every_call();
                Vec::new()
            }
            Kind::Notices => {
                self.notices = Some(message.notices.clone().unwrap_or_default());
                Vec::new()
            }
            Kind::Ping => {
                if self.blocked.is_empty() {
                    Vec::new()
                } else {
                    self.reconcile()
                }
            }
        }
    }

    /// The transport is gone, and every forward with it.
    pub fn connection_lost(&mut self) -> Vec<MirrorEvent> {
        let dropped = self.active.len();
        self.active.clear();
        self.blocked.clear();
        self.latest.clear();
        self.told = None;
        self.calls.clear();
        self.told_calls.clear();
        self.notices = None;
        self.told_notices = None;
        vec![MirrorEvent::Disconnected {
            dropped_forwards: dropped,
        }]
    }

    fn reconcile(&mut self) -> Vec<MirrorEvent> {
        let mut events = Vec::new();
        let plan = ForwardPlan::make(&self.latest, &self.active, self.offset);
        for forward in plan.remove {
            self.forwarder.cancel(&forward);
            self.active.remove(&forward.remote_port);
            events.push(MirrorEvent::Closed { forward });
        }
        let mut wanted: BTreeMap<u16, &ListeningPort> = BTreeMap::new();
        for port in &self.latest {
            wanted.entry(port.port).or_insert(port);
        }
        self.blocked.retain(|remote_port, _| wanted.contains_key(remote_port));
        for forward in plan.add {
            let Some(source) = wanted.get(&forward.remote_port) else {
                continue;
            };
            match self.add(&forward) {
                Err(reason) => {
                    if self.blocked.get(&forward.remote_port) != Some(&forward) {
                        events.push(MirrorEvent::Blocked {
                            forward: forward.clone(),
                            reason,
                        });
                    }
                    self.blocked.insert(forward.remote_port, forward);
                }
                Ok(forward) => {
                    self.blocked.remove(&forward.remote_port);
                    self.active.insert(forward.remote_port, forward.clone());
                    events.push(MirrorEvent::Mirrored {
                        forward,
                        source: (*source).clone(),
                    });
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use super::*;

    /// Stands in for the transport: records what it was asked to do and can refuse ports.
    #[derive(Default)]
    struct FakeForwarder {
        refused: RefCell<BTreeSet<u16>>,
        log: RefCell<Vec<String>>,
    }

    impl PortForwarder for FakeForwarder {
        fn add(&self, forward: &Forward) -> Result<(), String> {
            if self.refused.borrow().contains(&forward.local_port) {
                self.log.borrow_mut().push(format!("refuse {}", forward.local_port));
                return Err("address already in use".to_string());
            }
            self.log.borrow_mut().push(format!("add {}", forward.local_port));
            Ok(())
        }

        fn cancel(&self, forward: &Forward) {
            self.log.borrow_mut().push(format!("cancel {}", forward.local_port));
        }
    }

    fn port(number: u16, host: &str) -> ListeningPort {
        ListeningPort {
            port: number,
            connect_host: host.to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: Some("/x/app".to_string()),
            project: Some("app".to_string()),
            worktree: false,
            started: None,
            agent: None,
        }
    }

    fn local(number: u16) -> ListeningPort {
        port(number, "127.0.0.1")
    }

    fn snapshot(ports: &[ListeningPort]) -> HostMessage {
        HostMessage::snapshot(ports.to_vec())
    }

    #[test]
    fn mirrors_what_the_host_reports_and_follows_changes() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 0);

        assert_eq!(
            session.handle(&HostMessage::hello(Some("pro".to_string()))),
            vec![MirrorEvent::Connected {
                hostname: Some("pro".to_string())
            }]
        );

        let web = Forward::new(5174, "::1", 5174);
        let api = Forward::new(4100, "127.0.0.1", 4100);
        assert_eq!(
            session.handle(&snapshot(&[local(4100), port(5174, "::1")])),
            vec![
                MirrorEvent::Mirrored {
                    forward: api.clone(),
                    source: local(4100)
                },
                MirrorEvent::Mirrored {
                    forward: web.clone(),
                    source: port(5174, "::1")
                },
            ]
        );

        assert_eq!(
            session.handle(&snapshot(&[port(5174, "::1")])),
            vec![MirrorEvent::Closed { forward: api }]
        );
        assert_eq!(session.active(), &BTreeMap::from([(5174, web)]));
        assert_eq!(*forwarder.log.borrow(), ["add 4100", "add 5174", "cancel 4100"]);
    }

    #[test]
    fn a_restarted_server_on_the_same_port_is_left_alone() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 0);
        session.handle(&snapshot(&[local(3000)]));

        let restarted = ListeningPort {
            pid: 999,
            ..local(3000)
        };
        assert!(session.handle(&snapshot(&[restarted])).is_empty());
        assert_eq!(*forwarder.log.borrow(), ["add 3000"]);
    }

    #[test]
    fn a_taken_local_port_is_reported_once_and_retried_on_ping() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().insert(3000);
        let mut session = MirrorSession::new(&forwarder, 0);
        let wanted = Forward::new(3000, "127.0.0.1", 3000);

        assert_eq!(
            session.handle(&snapshot(&[local(3000)])),
            vec![MirrorEvent::Blocked {
                forward: wanted.clone(),
                reason: "address already in use".to_string()
            }]
        );
        assert!(session.handle(&HostMessage::ping()).is_empty()); // retried, still taken, not repeated
        assert!(session.active().is_empty());

        forwarder.refused.borrow_mut().clear();
        assert_eq!(
            session.handle(&HostMessage::ping()),
            vec![MirrorEvent::Mirrored {
                forward: wanted,
                source: local(3000)
            }]
        );
        assert!(session.blocked().is_empty());
        assert!(session.handle(&HostMessage::ping()).is_empty()); // nothing left to retry
        assert_eq!(*forwarder.log.borrow(), ["refuse 3000", "refuse 3000", "add 3000"]);
    }

    #[test]
    fn a_blocked_port_that_goes_away_is_forgotten() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().insert(3000);
        let mut session = MirrorSession::new(&forwarder, 0);
        session.handle(&snapshot(&[local(3000)]));

        assert!(session.handle(&snapshot(&[])).is_empty());
        assert!(session.blocked().is_empty());
    }

    #[test]
    fn offset_applies_to_local_ports_only() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 10000);

        let expected = Forward::new(3000, "127.0.0.1", 13000);
        assert_eq!(
            session.handle(&snapshot(&[local(3000)])),
            vec![MirrorEvent::Mirrored {
                forward: expected,
                source: local(3000)
            }]
        );
    }

    #[test]
    fn losing_the_connection_drops_everything() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 0);
        session.handle(&snapshot(&[local(3000), local(4000)]));

        assert_eq!(
            session.connection_lost(),
            vec![MirrorEvent::Disconnected { dropped_forwards: 2 }]
        );
        assert!(session.active().is_empty());

        // After reconnecting, the same ports are set up again from scratch.
        assert_eq!(session.handle(&snapshot(&[local(3000), local(4000)])).len(), 2);
    }

    #[test]
    fn a_port_in_use_here_is_reached_at_another_that_is_kept() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().extend([5173, 15173]);
        let mut session = MirrorSession::new(&forwarder, 0);
        session.settle_for_another_port = true;
        let snapshot = HostMessage::snapshot(vec![port(5173, "::1")]);
        session.handle(&snapshot);
        assert_eq!(session.changed().unwrap()[0].local_port, Some(25173));

        // Free again, but whoever has the page open at the other port keeps it.
        forwarder.refused.borrow_mut().clear();
        assert_eq!(session.handle(&snapshot), vec![]);
        assert_eq!(session.changed(), None);
        assert_eq!(forwarder.log.borrow().last().unwrap(), "add 25173");
    }

    #[test]
    fn what_is_running_is_told_whole_and_only_when_it_changes() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().insert(3000);
        let mut session = MirrorSession::new(&forwarder, 0);
        let named = |number, project: Option<&str>| ListeningPort {
            project: project.map(String::from),
            ..port(number, "::1")
        };
        session.handle(&HostMessage::snapshot(vec![
            named(3000, None),
            named(4000, Some("shop")),
            named(5000, Some("blog")),
        ]));
        let servers = session.changed().unwrap();
        let seen: Vec<_> = servers
            .iter()
            .map(|server| (server.project.as_deref(), server.port, server.local_port))
            .collect();
        assert_eq!(
            seen,
            [
                (Some("blog"), 5000, Some(5000)),
                (Some("shop"), 4000, Some(4000)),
                (None, 3000, None),
            ]
        );
        session.handle(&HostMessage::ping());
        assert_eq!(session.changed(), None);

        // The same forward, for a worktree that is now on another branch.
        let events = session.handle(&HostMessage::snapshot(vec![named(4000, Some("shop · two"))]));
        assert!(!events.iter().any(|event| matches!(event, MirrorEvent::Mirrored { .. })));
        assert_eq!(session.changed().unwrap()[0].project.as_deref(), Some("shop · two"));
    }

    #[test]
    fn a_server_brings_what_it_takes_to_ask_for_its_end() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 0);
        let of_vite = |number| ListeningPort {
            pid: 7,
            started: Some(5),
            agent: Some("Codex".to_string()),
            ..local(number)
        };
        session.handle(&snapshot(&[local(3000), of_vite(5173), of_vite(24678)]));
        let servers = session.changed().unwrap();
        // Of a host of version 0.2.0 all are like this one.
        assert_eq!((servers[0].started, servers[0].agent.as_ref()), (None, None));
        assert_eq!(servers[0].along, [0; 0]);
        let vite = &servers[1];
        assert_eq!(
            (vite.pid, vite.started, vite.agent.as_deref()),
            (7, Some(5), Some("Codex"))
        );
        assert_eq!(
            (vite.along.as_slice(), vite.folder.as_deref()),
            (&[24678][..], Some("/x/app"))
        );

        // Started again on the same port, it is another one to ask for.
        let again = ListeningPort {
            started: Some(9),
            ..of_vite(5173)
        };
        assert_eq!(session.handle(&snapshot(&[again])).len(), 2, "two others closed");
        assert_eq!(session.changed().unwrap()[0].started, Some(9));
    }

    #[test]
    fn a_call_on_the_host_leads_to_the_page_here() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().insert(5173);
        let mut session = MirrorSession::new(&forwarder, 0);
        session.settle_for_another_port = true;
        session.handle(&HostMessage::snapshot(vec![port(5173, "::1")]));
        assert_eq!(session.changed_calls(), None);

        let call: Call = yonda_protocol::call::decode(
            r#"{"number":3,"at":1,"question":"Quick enough?","page":{"port":5173,"connectHost":"::1","path":"/a"},"project":"app"}"#,
        )
        .unwrap();
        let waiting = Kept {
            call: call.clone(),
            answer: None,
            closed: None,
            taken: false,
            waited: false,
            later: None,
        };
        // As the host writes it and this side reads it.
        let line = HostMessage::calls(vec![waiting]).encoded_line();
        session.handle(&HostMessage::decode(&line).unwrap());
        let expected = HostCall {
            call,
            state: CallState::Waiting,
            later: None,
            standing: Standing::Same,
            local_port: Some(15173),
            versions: Vec::new(),
        };
        assert_eq!(session.changed_calls(), Some(vec![expected.clone()]));
        assert_eq!(session.changed_calls(), None);

        session.handle(&HostMessage::snapshot(vec![]));
        let gone = HostCall {
            standing: Standing::Gone,
            local_port: None,
            ..expected
        };
        assert_eq!(session.changed_calls(), Some(vec![gone]));
    }

    #[test]
    fn notices_are_told_whole_when_they_change() {
        let forwarder = FakeForwarder::default();
        let mut session = MirrorSession::new(&forwarder, 0);
        assert_eq!(session.changed_notices(), None);
        let notice: Notice =
            yonda_protocol::call::decode(r#"{"id":"a1","session":"a","at":1,"about":"stopped"}"#).unwrap();
        let line = HostMessage::notices(vec![notice.clone()]).encoded_line();
        for told in [Some(vec![notice]), None] {
            session.handle(&HostMessage::decode(&line).unwrap());
            assert_eq!(session.changed_notices(), told);
        }
        session.handle(&HostMessage::notices(Vec::new()));
        assert_eq!(session.changed_notices(), Some(Vec::new()));

        // Whatever an earlier connection left behind is over.
        let mut again = MirrorSession::new(&forwarder, 0);
        again.handle(&HostMessage::snapshot(Vec::new()));
        assert_eq!(again.changed_notices(), None);
        for told in [Some(Vec::new()), None] {
            again.handle(&HostMessage::notices(Vec::new()));
            assert_eq!(again.changed_notices(), told);
        }
    }

    #[test]
    fn a_call_without_a_page_arrives_and_each_version_has_a_way_of_its_own() {
        let forwarder = FakeForwarder::default();
        forwarder.refused.borrow_mut().insert(5174);
        let mut session = MirrorSession::new(&forwarder, 0);
        session.settle_for_another_port = true;
        session.handle(&HostMessage::snapshot(vec![port(5173, "::1"), port(5174, "::1")]));
        let kept = |text: &str| -> Kept { yonda_protocol::call::decode(text).unwrap() };
        let at = |port: u16| format!(r#"{{"port":{port},"connectHost":"::1","path":"/"}}"#);
        let versions = format!(
            r#"{{"call":{{"number":2,"at":1,"question":"Which?","page":{0},"versions":[{{"name":"A","page":{0}}},{{"name":"B","page":{1}}},{{"name":"C","page":{2}}}]}},"later":9}}"#,
            at(5173),
            at(5174),
            at(5175)
        );
        let line = HostMessage::calls(vec![
            kept(r#"{"call":{"number":3,"at":1,"question":"Keep it?"}}"#),
            kept(&versions),
        ])
        .encoded_line();
        session.handle(&HostMessage::decode(&line).unwrap());
        let calls = session.changed_calls().unwrap();
        assert_eq!((calls[0].call.number, calls[0].local_port), (3, None));
        assert_eq!(calls[0].standing, Standing::Same);
        assert_eq!(calls[1].later, Some(9));
        let ways: Vec<_> = calls[1]
            .versions
            .iter()
            .map(|version| (version.standing.clone(), version.local_port))
            .collect();
        assert_eq!(
            ways,
            [
                (Standing::Same, Some(5173)),
                (Standing::Same, Some(15174)),
                (Standing::Gone, None),
            ]
        );
    }
}
