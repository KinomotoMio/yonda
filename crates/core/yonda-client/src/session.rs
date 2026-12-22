use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use yonda_protocol::{HostMessage, Kind, ListeningPort};

use crate::forward::{Forward, ForwardPlan};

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

/// Something an app would show or react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MirrorEvent {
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
}

/// The state of one connection's mirrored ports. Feed it what the host says; it drives the
/// forwarder and returns what changed. Holds no I/O of its own, so every app can share it.
pub struct MirrorSession<F: PortForwarder> {
    forwarder: F,
    offset: u16,
    active: BTreeMap<u16, Forward>,
    blocked: BTreeMap<u16, Forward>,
    latest: Vec<ListeningPort>,
}

impl<F: PortForwarder> MirrorSession<F> {
    pub fn new(forwarder: F, offset: u16) -> Self {
        MirrorSession {
            forwarder,
            offset,
            active: BTreeMap::new(),
            blocked: BTreeMap::new(),
            latest: Vec::new(),
        }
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
            match self.forwarder.add(&forward) {
                Err(reason) => {
                    if self.blocked.get(&forward.remote_port) != Some(&forward) {
                        events.push(MirrorEvent::Blocked {
                            forward: forward.clone(),
                            reason,
                        });
                    }
                    self.blocked.insert(forward.remote_port, forward);
                }
                Ok(()) => {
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
}
