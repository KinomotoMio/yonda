use std::collections::BTreeSet;

use yonda_protocol::ListeningPort;

/// Decides which listening ports are dev servers worth mirroring, without knowing any tool.
///
/// Two observations do the work:
/// - A dev server is started from a directory the user works in. Chat apps, IDE helpers and
///   system services run from `/`, `~/Library`, app bundles or dot-directories. A linked git
///   worktree is worked in wherever it is, and coding agents keep theirs in dot-directories.
/// - A dev server listens on a port someone chose. Ports the system handed out (the ephemeral
///   range) are internal plumbing between processes.
#[derive(Debug, Clone)]
pub struct MirrorPolicy {
    home: String,
    /// Ports at or above this were assigned by the system, not chosen.
    pub ephemeral_start: u16,
    /// A port `ssh` listens on is the near end of a forward, not a server. Offering those would
    /// re-export other machines' ports, and loops when two machines mirror each other.
    pub excluded_processes: BTreeSet<String>,
}

impl MirrorPolicy {
    /// Seam (entry): a platform says where the user's home directory is and where the ports the system
    /// hands out by itself begin.
    pub fn new(home: &str, ephemeral_start: u16) -> Self {
        let home = if home.len() > 1 {
            home.trim_end_matches('/')
        } else {
            home
        };
        MirrorPolicy {
            home: home.to_string(),
            ephemeral_start,
            excluded_processes: BTreeSet::from(["ssh".to_string()]),
        }
    }

    pub fn should_mirror(&self, port: &ListeningPort) -> bool {
        let Some(cwd) = &port.cwd else { return false };
        port.port < self.ephemeral_start
            && !self.excluded_processes.contains(&port.process)
            && self.is_work_directory(cwd, port.worktree)
    }

    pub fn filter(&self, ports: Vec<ListeningPort>) -> Vec<ListeningPort> {
        ports.into_iter().filter(|port| self.should_mirror(port)).collect()
    }

    /// Inside the home directory, but not the home directory itself, `~/Library`, or anything
    /// under a dot-directory that is not a worktree.
    fn is_work_directory(&self, cwd: &str, worktree: bool) -> bool {
        let Some(inside) = cwd.strip_prefix(&self.home).and_then(|rest| rest.strip_prefix('/')) else {
            return false;
        };
        let mut components = inside.split('/').filter(|component| !component.is_empty()).peekable();
        match components.peek() {
            None | Some(&"Library") => false,
            Some(_) => worktree || !components.any(|component| component.starts_with('.')),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> MirrorPolicy {
        MirrorPolicy::new("/Users/someone", 49152)
    }

    fn port(number: u16, cwd: Option<&str>) -> ListeningPort {
        ListeningPort {
            port: number,
            connect_host: "127.0.0.1".to_string(),
            pid: 1,
            process: "node".to_string(),
            cwd: cwd.map(str::to_string),
            project: None,
            worktree: false,
            started: None,
            agent: None,
        }
    }

    #[test]
    fn mirrors_servers_started_in_a_work_directory() {
        assert!(policy().should_mirror(&port(3000, Some("/Users/someone/code/app/apps/web"))));
        assert!(policy().should_mirror(&port(8000, Some("/Users/someone/scratch"))));
    }

    #[test]
    fn skips_apps_and_system_services() {
        let policy = policy();
        assert!(!policy.should_mirror(&port(7000, Some("/"))));
        assert!(!policy.should_mirror(&port(
            4001,
            Some("/Users/someone/Library/Containers/com.example.chat/Data")
        )));
        assert!(!policy.should_mirror(&port(5432, Some("/opt/homebrew/var/postgresql@18"))));
        assert!(!policy.should_mirror(&port(9277, Some("/Users/someone"))));
        assert!(!policy.should_mirror(&port(6000, Some("/Users/someone/.config/tool/sidecar"))));
        assert!(!policy.should_mirror(&port(6001, Some("/Users/someone/code/app/.cache/helper"))));
        assert!(!policy.should_mirror(&port(6002, Some("/Users/someone-else/code/app"))));
        assert!(!policy.should_mirror(&port(6003, None)));
    }

    #[test]
    fn mirrors_servers_started_in_a_worktree_an_agent_made() {
        for cwd in [
            "/Users/someone/code/app/.claude/worktrees/brave-fox/web",
            "/Users/someone/.codex/worktrees/1f/app",
        ] {
            let helper = port(5173, Some(cwd));
            assert!(!policy().should_mirror(&helper));
            assert!(policy().should_mirror(&ListeningPort {
                worktree: true,
                ..helper
            }));
        }
        let elsewhere = ListeningPort {
            worktree: true,
            ..port(5173, Some("/Users/someone/Library/Caches/tool/app"))
        };
        assert!(!policy().should_mirror(&elsewhere));
    }

    #[test]
    fn skips_ports_that_are_themselves_forwards() {
        let forwarded = ListeningPort {
            process: "ssh".to_string(),
            ..port(13000, Some("/Users/someone/code/app"))
        };
        assert!(!policy().should_mirror(&forwarded));
    }

    #[test]
    fn skips_ports_the_system_assigned() {
        assert!(policy().should_mirror(&port(49151, Some("/Users/someone/code/app"))));
        assert!(!policy().should_mirror(&port(49152, Some("/Users/someone/code/app"))));
    }

    #[test]
    fn a_trailing_slash_on_home_changes_nothing() {
        let policy = MirrorPolicy::new("/Users/someone/", 49152);
        assert!(policy.should_mirror(&port(3000, Some("/Users/someone/code/app"))));
        assert!(!policy.should_mirror(&port(3000, Some("/Users/someone"))));
    }
}
