//! Stopping the server behind a port: whether it is one to stop, whether it is still the one
//! that was seen, which processes go with it, and what came of it.
//!
//! This gives nobody a power they did not have, since whoever can ask over SSH can end any
//! process of this user. It ends the right ones, and tells what happened.

use std::time::{Duration, Instant};

use yonda_protocol::ListeningPort;
use yonda_protocol::stop::{Came, Stopped};

use super::tree::{
    Process, is_looked_after, is_written_inside, may_start_it_again, run_of, started_together, works_inside,
};
use super::{MirrorPolicy, PortSource, ProjectResolver};

/// How long a server has to end properly, and whatever would start it again to do so.
const PATIENCE: Duration = Duration::from_secs(5);

/// Whatever keeps a server running starts it again within so long, as a rule.
const WATCHED_FOR: Duration = Duration::from_millis(1500);

const LOOKS_EVERY: Duration = Duration::from_millis(100);

/// The processes of this user, and ending one.
///
/// Seam (platform): implemented once for each operating system.
pub trait Processes {
    /// Every process of this user, and of nobody else.
    fn all(&self) -> Vec<Process>;

    /// Whether anything answers on the port of this machine, also of another user, whose
    /// processes `all` does not tell of.
    fn is_served(&self, port: u16) -> bool;

    /// The process that asks and all that led to it, those of other users included.
    fn led_here(&self) -> Vec<i32>;

    /// Asks a process to end, or with `forced` ends it. Does nothing if its number belongs to
    /// another by now, which is no error: it has ended.
    fn end(&self, who: &Process, forced: bool) -> Result<(), String>;
}

/// Stops servers of this machine.
pub struct Stopping {
    source: Box<dyn PortSource>,
    policy: MirrorPolicy,
    resolver: ProjectResolver,
    processes: Box<dyn Processes>,
    /// The time since some moment, and waiting for a while.
    now: Box<dyn Fn() -> Duration>,
    sleep: Box<dyn Fn(Duration)>,
}

impl Stopping {
    /// Seam (entry): a platform hands over the port source, the policy and the resolver a
    /// watcher has, and its processes.
    pub fn new(
        source: Box<dyn PortSource>,
        policy: MirrorPolicy,
        resolver: ProjectResolver,
        processes: Box<dyn Processes>,
    ) -> Self {
        let begun = Instant::now();
        Stopping {
            source,
            policy,
            resolver,
            processes,
            now: Box::new(move || begun.elapsed()),
            sleep: Box::new(std::thread::sleep),
        }
    }

    /// Stops the server on `port`: the process that was `seen` there, by its number and the time
    /// it was started, or whichever a client would be told of. It is asked to end, unless it is
    /// `forced` to. Returns once it is known what came of it, after seven seconds at most.
    pub fn stop(&mut self, port: u16, seen: Option<(i32, u64)>, forced: bool) -> Stopped {
        let before = self.source.scan(&mut self.resolver);
        let all = self.processes.all();
        let untouched = |came| Stopped {
            port,
            came,
            also: Vec::new(),
        };
        let holders: Vec<&Process> = all.iter().filter(|process| process.listens.contains(&port)).collect();
        if holders.is_empty() {
            // It may be another user's, who alone can end it.
            return untouched(match (self.processes.is_served(port), seen) {
                (false, _) => Came::Gone,
                (true, None) => Came::Refused,
                (true, Some(_)) => Came::Other,
            });
        }
        // Two projects can have the same number, each at an address of its own.
        let server = holders.iter().find(|process| match seen {
            Some(seen) => (process.pid, process.started) == seen,
            None => before
                .iter()
                .any(|shown| (shown.port, shown.pid) == (port, process.pid)),
        });
        let Some(&server) = server else {
            return untouched(Came::Other);
        };
        if !self.is_offered(server, port) {
            return untouched(Came::Refused);
        }
        let run = run_of(server, port, &all);
        let led_here = self.processes.led_here();
        if run.iter().any(|process| led_here.contains(&process.pid)) {
            return untouched(Came::Refused);
        }
        if works_inside(&run) {
            return untouched(Came::Agent);
        }
        if is_written_inside(&run) {
            return untouched(Came::Refused);
        }

        let ended = run.iter().filter(|who| self.processes.end(who, forced).is_ok()).count();
        let came = match ended {
            0 => Came::Still,
            _ => self.outcome(server, port, &run, &holders),
        };
        let offered = self.policy.filter(before);
        let after = self.source.scan(&mut self.resolver);
        // Another program may have ended at the same time, and that is not of this.
        let together: Vec<u16> = started_together(&run, &all)
            .flat_map(|one| one.listens.clone())
            .collect();
        let is_closed = |offered: &u16| {
            *offered != port && together.contains(offered) && !after.iter().any(|port| port.port == *offered)
        };
        Stopped {
            port,
            came,
            also: offered.iter().map(|port| port.port).filter(is_closed).collect(),
        }
    }

    /// What became of the port after the processes of the `run` were told to end. `holders` are
    /// all that listened there until then.
    fn outcome(&self, server: &Process, port: u16, run: &[Process], holders: &[&Process]) -> Came {
        let begun = (self.now)();
        let mut closed = None;
        loop {
            let there = self.processes.all();
            let now = (self.now)();
            let is_late = now - begun >= PATIENCE;
            let mut listening = there.iter().filter(|process| process.listens.contains(&port));
            // One that listened there before is another server, and not to be spoken of. One that
            // only waited for the port is.
            let is_again =
                |process: &Process| process.folder == server.folder && !holders.iter().any(|holder| holder.is(process));
            if listening
                .clone()
                .any(|process| run.iter().any(|known| known.is(process)))
            {
                if is_late {
                    return Came::Still;
                }
                // It was not closed: a system may tell only after a moment that a young process
                // shares the port. That one is ending too, and has the same time for it.
                closed = None;
            } else if listening.any(is_again) {
                return Came::Again;
            } else if now - *closed.get_or_insert(now) >= WATCHED_FOR {
                let has_ended = may_start_it_again(run, port, &there).is_empty();
                if is_late || (has_ended && !is_looked_after(run, &there)) {
                    return if has_ended { Came::Closed } else { Came::Still };
                }
            }
            (self.sleep)(LOOKS_EVERY);
        }
    }

    /// Whether a client is offered this server for what it is, and not only because somebody
    /// is called to its page. Of several on one port, a scan tells of one.
    fn is_offered(&mut self, server: &Process, port: u16) -> bool {
        let project = server
            .folder
            .as_deref()
            .and_then(|folder| self.resolver.project(folder));
        self.policy.should_mirror(&ListeningPort {
            port,
            connect_host: String::new(),
            pid: server.pid,
            process: server.name.clone(),
            cwd: server.folder.clone(),
            worktree: project.as_ref().is_some_and(|project| project.worktree),
            project: project.map(|project| project.name),
            started: None,
            agent: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::super::Entry;
    use super::super::tree::tests::{PORT, agent, process, serving, shell};
    use super::*;

    /// A machine whose processes end when they are told to, except for some, and where others
    /// are started or end at a given time.
    #[derive(Default)]
    struct Machine {
        now: Duration,
        processes: Vec<Process>,
        deaf: Vec<i32>,
        /// They end by themselves at a given time.
        ending: Vec<(Duration, i32)>,
        /// They end as soon as another has.
        follow: Vec<(i32, i32)>,
        coming: Vec<(Duration, Process)>,
        told: Vec<(i32, bool)>,
        led_here: Vec<i32>,
        /// Ports that another user's processes listen on.
        of_others: Vec<u16>,
    }

    #[derive(Clone, Default)]
    struct Shared(Rc<RefCell<Machine>>);

    impl Processes for Shared {
        fn all(&self) -> Vec<Process> {
            self.0.borrow().processes.clone()
        }
        fn is_served(&self, port: u16) -> bool {
            let machine = self.0.borrow();
            let mut served = machine.processes.iter().flat_map(|process| &process.listens);
            machine.of_others.contains(&port) || served.any(|served| *served == port)
        }
        fn led_here(&self) -> Vec<i32> {
            self.0.borrow().led_here.clone()
        }
        fn end(&self, who: &Process, forced: bool) -> Result<(), String> {
            let mut machine = self.0.borrow_mut();
            machine.told.push((who.pid, forced));
            if forced || !machine.deaf.contains(&who.pid) {
                let follow = machine.follow.clone();
                let goes = |pid: i32| pid == who.pid || follow.contains(&(pid, who.pid));
                machine.processes.retain(|process| !goes(process.pid));
            }
            Ok(())
        }
    }

    impl PortSource for Shared {
        fn scan(&mut self, _: &mut ProjectResolver) -> Vec<ListeningPort> {
            let machine = self.0.borrow();
            let mut ports: Vec<ListeningPort> = Vec::new();
            for process in &machine.processes {
                for port in &process.listens {
                    if !ports.iter().any(|known| known.port == *port) {
                        ports.push(ListeningPort {
                            port: *port,
                            connect_host: "::1".to_string(),
                            pid: process.pid,
                            process: process.name.clone(),
                            cwd: process.folder.clone(),
                            project: None,
                            worktree: false,
                            started: None,
                            agent: None,
                        });
                    }
                }
            }
            ports
        }
    }

    impl Shared {
        fn with(processes: &[Process]) -> Self {
            let machine = Shared::default();
            machine.0.borrow_mut().processes = processes.to_vec();
            machine
        }

        fn stop(&self, port: u16, seen: Option<(i32, u64)>, forced: bool) -> Stopped {
            let policy = MirrorPolicy::new("/home", 49152);
            let resolver = ProjectResolver::new(|_| Entry::Nothing);
            let mut stopping = Stopping::new(Box::new(self.clone()), policy, resolver, Box::new(self.clone()));
            let (clock, time) = (self.clone(), self.clone());
            stopping.now = Box::new(move || clock.0.borrow().now);
            stopping.sleep = Box::new(move |duration| {
                let mut machine = time.0.borrow_mut();
                machine.now += duration;
                let now = machine.now;
                let (here, coming) = machine.coming.drain(..).partition(|(at, _)| *at <= now);
                machine.coming = coming;
                let ending = machine.ending.clone();
                let has_ended = |pid: i32| ending.iter().any(|(at, ends)| *at <= now && *ends == pid);
                // One that was there already is only seen to listen now.
                let is_seen_anew = |old: &Process| here.iter().any(|(_, new): &(_, Process)| new.is(old));
                machine
                    .processes
                    .retain(|process| !has_ended(process.pid) && !is_seen_anew(process));
                machine
                    .processes
                    .extend(here.into_iter().map(|(_, process): (_, Process)| process));
            });
            stopping.stop(port, seen, forced)
        }

        fn told(&self) -> Vec<i32> {
            self.0.borrow().told.iter().map(|(pid, _)| *pid).collect()
        }
    }

    fn came(came: Came) -> Stopped {
        Stopped {
            port: PORT,
            came,
            also: Vec::new(),
        }
    }

    fn chain() -> [Process; 3] {
        [shell(5), process(10, 5, "npm"), serving(11, 10, "node")]
    }

    const SEEN: Option<(i32, u64)> = Some((11, 11_000));

    #[test]
    fn the_whole_run_is_asked_to_end_what_led_to_the_rest_first() {
        for seen in [SEEN, None] {
            let machine = Shared::with(&chain());
            assert_eq!(machine.stop(PORT, seen, false), came(Came::Closed));
            assert_eq!(machine.0.borrow().told, [(10, false), (11, false)]);
            assert!(machine.0.borrow().now < Duration::from_secs(2));
        }
    }

    #[test]
    fn nothing_is_touched_where_it_is_not_the_one_that_was_seen() {
        let machine = Shared::with(&chain());
        assert_eq!(machine.stop(3000, None, false).came, Came::Gone);
        // Its number was given to another process since.
        assert_eq!(machine.stop(PORT, Some((11, 7)), false), came(Came::Other));
        assert_eq!(machine.stop(PORT, Some((10, 10_000)), false), came(Came::Other));
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn what_another_user_serves_is_not_said_to_be_gone() {
        let machine = Shared::with(&chain());
        machine.0.borrow_mut().of_others = vec![3000];
        assert_eq!(machine.stop(3000, None, false).came, Came::Refused);
        // It took the place of the one that was seen.
        assert_eq!(machine.stop(3000, SEEN, true).came, Came::Other);
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn of_two_servers_on_one_port_the_one_that_was_seen_is_stopped() {
        let blog = Process {
            folder: Some("/home/blog".to_string()),
            ..serving(21, 1, "ruby")
        };
        // The scan tells of the first.
        let machine = Shared::with(&[blog, serving(11, 1, "node")]);
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Closed));
        assert_eq!(machine.told(), [11]);
    }

    #[test]
    fn a_server_that_is_offered_only_for_a_call_is_not_stopped() {
        let elsewhere = Process {
            folder: Some("/opt/tool".to_string()),
            ..serving(11, 1, "node")
        };
        let machine = Shared::with(&[elsewhere]);
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Refused));
        // Beside one that is offered for what it is.
        machine.0.borrow_mut().processes.insert(0, serving(9, 1, "node"));
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Refused));
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn whoever_asks_is_not_ended_by_it() {
        let machine = Shared::with(&chain());
        // By way of a process of another user.
        machine.0.borrow_mut().led_here = vec![40, 30, 11, 5];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Refused));
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn a_server_with_an_agent_at_work_inside_is_left_running_also_by_force() {
        let machine = Shared::with(&chain());
        machine.0.borrow_mut().processes.push(agent(12, 11));
        for forced in [false, true] {
            assert_eq!(machine.stop(PORT, SEEN, forced), came(Came::Agent));
        }
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn a_server_with_an_editor_open_inside_is_left_running_also_by_force() {
        let machine = Shared::with(&chain());
        machine.0.borrow_mut().processes.push(process(12, 11, "vim"));
        for forced in [false, true] {
            assert_eq!(machine.stop(PORT, SEEN, forced), came(Came::Refused));
        }
        assert_eq!(machine.told(), [0; 0]);
    }

    #[test]
    fn one_that_does_not_end_is_forced_to_though_its_launcher_is_gone() {
        let machine = Shared::with(&chain());
        machine.0.borrow_mut().deaf = vec![11];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Still));
        let waited = machine.0.borrow().now;
        assert!(waited >= PATIENCE && waited < PATIENCE + WATCHED_FOR, "{waited:?}");
        machine.0.borrow_mut().processes[1].parent = 1;
        assert_eq!(machine.stop(PORT, SEEN, true), came(Came::Closed));
        assert_eq!(machine.0.borrow().told, [(10, false), (11, false), (11, true)]);
    }

    #[test]
    fn one_that_comes_back_is_told_of_and_one_that_was_there_is_not() {
        let machine = Shared::with(&chain());
        let again = serving(31, 1, "node");
        machine.0.borrow_mut().coming = vec![(Duration::from_millis(900), again.clone())];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Again));

        // A second one of the same project was waiting for the number.
        let waiting = Process {
            listens: Vec::new(),
            ..again.clone()
        };
        let machine = Shared::with(&[chain().to_vec(), vec![waiting]].concat());
        machine.0.borrow_mut().coming = vec![(Duration::from_millis(200), again.clone())];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Again));
        assert_eq!(machine.told(), [10, 11]);

        // Another project was there, or was waiting for it.
        let other = Process {
            folder: Some("/home/blog".to_string()),
            ..again
        };
        let machine = Shared::with(&[chain().to_vec(), vec![other.clone()]].concat());
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Closed));
        let machine = Shared::with(&chain());
        machine.0.borrow_mut().coming = vec![(Duration::from_millis(100), other)];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Closed));
    }

    #[test]
    fn a_server_is_stopped_with_all_that_share_its_port() {
        let machine = Shared::with(&[serving(11, 1, "python"), serving(12, 1, "python")]);
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Closed));
        assert_eq!(machine.told(), [11, 12]);
        // One of them does not end.
        let machine = Shared::with(&[serving(11, 1, "python"), serving(12, 1, "python")]);
        machine.0.borrow_mut().deaf = vec![12];
        assert_eq!(machine.stop(PORT, SEEN, false), came(Came::Still));
    }

    #[test]
    fn a_young_worker_that_is_found_late_has_time_to_end_as_well() {
        for (ends, expected) in [(2500, Came::Closed), (60_000, Came::Still)] {
            let machine = Shared::with(&[serving(11, 1, "python"), process(12, 11, "python")]);
            machine.0.borrow_mut().deaf = vec![12];
            machine.0.borrow_mut().coming = vec![(Duration::from_millis(600), serving(12, 11, "python"))];
            machine.0.borrow_mut().ending = vec![(Duration::from_millis(ends), 12)];
            assert_eq!(machine.stop(PORT, SEEN, false), came(expected), "{ends}");
            assert_eq!(machine.told(), [11, 12]);
            assert!(machine.0.borrow().now <= PATIENCE + LOOKS_EVERY);
        }
    }

    #[test]
    fn a_launcher_that_does_not_end_is_no_stopped_server() {
        let server = |pid: i32| Process {
            group: 5,
            ..serving(pid, 10, "node")
        };
        let launcher = Process {
            group: 5,
            ..process(10, 1, "bash")
        };
        // It is quick to start another, or takes its time.
        for (at, expected) in [(300, Came::Again), (3000, Came::Again), (60_000, Came::Still)] {
            let machine = Shared::with(&[launcher.clone(), server(11)]);
            machine.0.borrow_mut().deaf = vec![10];
            machine.0.borrow_mut().coming = vec![(Duration::from_millis(at), server(12))];
            assert_eq!(machine.stop(PORT, SEEN, false), came(expected), "{at}");
            assert!(machine.0.borrow().now <= PATIENCE + LOOKS_EVERY);
        }
    }

    #[test]
    fn a_launcher_that_was_left_alone_is_given_longer_to_start_it_again() {
        let launcher = [process(10, 1, "sh"), serving(11, 10, "node"), process(12, 10, "sleep")];
        for (at, expected) in [(3000, Came::Again), (60_000, Came::Closed)] {
            let machine = Shared::with(&launcher);
            machine.0.borrow_mut().coming = vec![(Duration::from_millis(at), serving(13, 10, "node"))];
            assert_eq!(machine.stop(PORT, SEEN, false), came(expected), "{at}");
            assert_eq!(machine.told(), [11]);
        }
    }

    #[test]
    fn what_closed_with_it_is_told() {
        let mut server = serving(11, 10, "node");
        server.listens.push(24678);
        let beside = |pid: i32, port: u16, folder: &str| Process {
            listens: vec![port],
            folder: Some(folder.to_string()),
            ..process(pid, 10, "node")
        };
        let machine = Shared::with(&[
            process(10, 1, "pnpm"),
            server,
            beside(12, 8787, "/home/shop/api"),
            beside(13, 9000, "/opt/tool"),
            beside(14, 4321, "/home/shop/docs"),
        ]);
        // As pnpm does it, which has others to look after and is not ended itself.
        machine.0.borrow_mut().follow = vec![(12, 11), (13, 11)];
        // Somebody else's test run, which ends in the same second.
        let mut elsewhere = beside(41, 28790, "/home/blog");
        (elsewhere.parent, elsewhere.group) = (40, 40);
        machine.0.borrow_mut().processes.push(elsewhere);
        machine.0.borrow_mut().follow.push((41, 11));
        let stopped = machine.stop(PORT, SEEN, false);
        assert_eq!((stopped.came, stopped.also), (Came::Closed, vec![24678, 8787]));
        assert_eq!(machine.told(), [11]);
    }
}
