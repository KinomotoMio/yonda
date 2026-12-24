use std::collections::BTreeMap;

use yonda_protocol::ListeningPort;

/// A host port made reachable on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Forward {
    pub remote_port: u16,
    pub connect_host: String,
    pub local_port: u16,
}

impl Forward {
    pub fn new(remote_port: u16, connect_host: &str, local_port: u16) -> Self {
        Forward {
            remote_port,
            connect_host: connect_host.to_string(),
            local_port,
        }
    }

    fn leads_where(&self, other: &Forward) -> bool {
        self.remote_port == other.remote_port && self.connect_host == other.connect_host
    }
}

/// The difference between what the host is serving and what is currently mirrored.
/// Both lists are sorted by host port.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForwardPlan {
    pub remove: Vec<Forward>,
    pub add: Vec<Forward>,
}

impl ForwardPlan {
    /// - `desired`: ports the host reports right now.
    /// - `active`: forwards currently in place, keyed by host port.
    /// - `offset`: added to the host port to get the local one (0 mirrors to the same port).
    ///
    /// A forward in place stays while it leads to the right server, also when it had to
    /// settle for another local port than this one.
    pub fn make(desired: &[ListeningPort], active: &BTreeMap<u16, Forward>, offset: u16) -> ForwardPlan {
        let mut wanted: BTreeMap<u16, Forward> = BTreeMap::new();
        for port in desired {
            let local = u32::from(port.port) + u32::from(offset);
            let Ok(local) = u16::try_from(local) else { continue };
            if local == 0 {
                continue;
            }
            wanted.insert(port.port, Forward::new(port.port, &port.connect_host, local));
        }
        ForwardPlan {
            remove: active
                .values()
                .filter(|f| !wanted.get(&f.remote_port).is_some_and(|wanted| wanted.leads_where(f)))
                .cloned()
                .collect(),
            add: wanted
                .values()
                .filter(|f| !active.get(&f.remote_port).is_some_and(|active| active.leads_where(f)))
                .cloned()
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn active(forwards: &[Forward]) -> BTreeMap<u16, Forward> {
        forwards.iter().map(|f| (f.remote_port, f.clone())).collect()
    }

    #[test]
    fn adds_new_ports_and_removes_closed_ones() {
        let kept = Forward::new(3000, "127.0.0.1", 3000);
        let closed = Forward::new(5173, "::1", 5173);
        let plan = ForwardPlan::make(
            &[port(3000, "127.0.0.1"), port(8080, "127.0.0.1")],
            &active(&[kept, closed.clone()]),
            0,
        );

        assert_eq!(plan.remove, vec![closed]);
        assert_eq!(plan.add, vec![Forward::new(8080, "127.0.0.1", 8080)]);
    }

    #[test]
    fn nothing_to_do_when_in_sync() {
        let current = active(&[Forward::new(3000, "127.0.0.1", 3000)]);
        assert_eq!(
            ForwardPlan::make(&[port(3000, "127.0.0.1")], &current, 0),
            ForwardPlan::default()
        );
    }

    #[test]
    fn replaces_a_forward_whose_target_address_changed() {
        let old = Forward::new(3000, "127.0.0.1", 3000);
        let plan = ForwardPlan::make(&[port(3000, "::1")], &active(std::slice::from_ref(&old)), 0);

        assert_eq!(plan.remove, vec![old]);
        assert_eq!(plan.add, vec![Forward::new(3000, "::1", 3000)]);
    }

    #[test]
    fn offset_shifts_local_ports_and_skips_ones_out_of_range() {
        let plan = ForwardPlan::make(
            &[port(3000, "127.0.0.1"), port(60000, "127.0.0.1")],
            &BTreeMap::new(),
            10000,
        );
        assert_eq!(plan.add, vec![Forward::new(3000, "127.0.0.1", 13000)]);
    }
}
