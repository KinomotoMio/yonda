//! Which processes a dev server is made of. It is seldom one: a package manager starts a
//! watcher, which starts the server, and ending only the one that listens leaves the others to
//! start it again. What does not belong to it is close by: the shell the person types in, their
//! editor, and the agent that started it.

use std::fmt;

use yonda_protocol::ListeningPort;

use crate::calls::{AGENTS, PROGRAMS};

/// A process of this user, as far as stopping a server needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    pub group: i32,
    /// In microseconds since 1970. With `pid` it says which process is meant.
    pub started: u64,
    /// What its program is called, without the way there.
    pub name: String,
    /// Its program is a part of an application, and not only a tool that one brings along. Also
    /// true where the system does not tell: what it is may not be guessed at.
    pub in_an_app: bool,
    /// What a person typed into it is lost with it ([`is_typed_into`]).
    pub typed_into: bool,
    /// Every port it listens on. Several processes can hold the same one.
    pub listens: Vec<u16>,
    /// The directory it works in. Known only of one that listens.
    pub folder: Option<String>,
    /// What people call the agent, if the program is one ([`agent_of`]).
    pub agent: Option<String>,
    pub conversation: Conversation,
}

impl Process {
    /// Whether the two are the same process, whatever else has become of it.
    pub fn is(&self, other: &Process) -> bool {
        (self.pid, self.started) == (other.pid, other.started)
    }
}

/// In which conversation with an agent a process was started, by the variables it was given.
#[derive(Clone, PartialEq, Eq)]
pub enum Conversation {
    /// The system does not show with which it was started. macOS hides that of its own
    /// programs, the shells included. It says nothing, and is not to be taken for `None`.
    Hidden,
    None,
    /// `id` stays in this process: it is never printed, noted or sent.
    Of {
        agent: String,
        id: String,
    },
}

impl Conversation {
    /// What a `variable` it was started with says.
    pub fn from_variables(variable: impl Fn(&str) -> Option<String>) -> Self {
        let mut agents = AGENTS.iter();
        let found = agents.find_map(|(name, agent)| Some((*agent, variable(name).filter(|id| !id.is_empty())?)));
        found.map_or(Conversation::None, |(agent, id)| Conversation::Of {
            agent: agent.to_string(),
            id,
        })
    }

    fn agent(&self) -> Option<&str> {
        match self {
            Conversation::Of { agent, .. } => Some(agent),
            Conversation::Hidden | Conversation::None => None,
        }
    }
}

impl fmt::Debug for Conversation {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Conversation::Hidden => to.write_str("Hidden"),
            Conversation::None => to.write_str("None"),
            Conversation::Of { agent, .. } => write!(to, "Of({agent})"),
        }
    }
}

/// These run the script they are given.
const INTERPRETERS: [&str; 3] = ["node", "bun", "deno"];

/// They run a command in their own group, and hold what was typed into them.
const EDITORS: [&str; 7] = ["vi", "vim", "nvim", "emacs", "nano", "pico", "hx"];

/// Without a script these take what is typed.
const WITH_A_PROMPT: [&str; 3] = ["python", "node", "deno"];

/// Scripts and modules that take what is typed, the last for a notebook.
const PROMPTS: [&str; 4] = ["ipython", "irb", "pry", "ipykernel_launcher"];

/// Of the options an interpreter is given before the script, those whose value follows as an
/// argument of its own.
const WITH_A_VALUE: [&str; 8] = [
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
    "--preload",
    "-C",
    "--conditions",
];

/// What people call the agent that a process is, by the path of its program and the arguments
/// it was started with, its own name first.
pub fn agent_of(program: &str, arguments: &[String]) -> Option<&'static str> {
    let named = |path: &str| {
        let mut programs = PROGRAMS.iter();
        programs.find_map(|(name, _, agent)| is_called(last(path), name).then_some(*agent))
    };
    // Claude Code's program is called what its version is.
    let versioned = |path: &str| {
        let (directory, _) = path.rsplit_once('/')?;
        directory.ends_with("/claude/versions").then_some("Claude Code")
    };
    let script = || {
        let Given::Script(script) = given(arguments) else {
            return None;
        };
        let mut programs = PROGRAMS.iter();
        let packaged = programs.find_map(|(_, packages, agent)| {
            let is_in = |package: &&str| script.contains(*package);
            packages.iter().any(is_in).then_some(*agent)
        });
        packaged.or_else(|| named(script))
    };
    named(program)
        .or_else(|| versioned(program))
        .or_else(|| named(arguments.first()?))
        .or_else(|| INTERPRETERS.contains(&last(program)).then(script)?)
}

/// Whether a program file is the one of that `name`: also as a package for every system has it,
/// and as it is called when downloaded, with the kind of machine it is for.
fn is_called(file: &str, name: &str) -> bool {
    file.strip_prefix(name).is_some_and(|rest| {
        rest.is_empty() || rest == ".exe" || rest.starts_with("-aarch64-") || rest.starts_with("-x86_64-")
    })
}

/// What an interpreter was given to run.
enum Given<'a> {
    /// A file, or the name of a module.
    Script(&'a str),
    /// The program itself.
    Program,
    Nothing,
}

/// Looks past the options of the interpreter.
fn given(arguments: &[String]) -> Given<'_> {
    let mut given = arguments.iter().skip(1).map(String::as_str);
    while let Some(argument) = given.next() {
        match argument {
            "-c" | "-e" | "--eval" | "-p" | "--print" | "-pe" => return Given::Program,
            "-i" | "--interactive" => return Given::Nothing,
            "-m" => return given.next().map_or(Given::Nothing, Given::Script),
            // It comes from elsewhere.
            "-" => return Given::Program,
            "run" => {}
            _ if WITH_A_VALUE.contains(&argument) => _ = given.next(),
            _ if argument.starts_with('-') => {}
            _ => return Given::Script(argument),
        }
    }
    Given::Nothing
}

/// Whether a person types into the process, by the path of its program and the arguments it was
/// started with: an editor, or an interpreter that was given nothing to run.
pub fn is_typed_into(program: &str, arguments: &[String]) -> bool {
    let plain = |path: &str| {
        let name = last(path).to_lowercase();
        // As in python3.12.
        name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
            .to_string()
    };
    let is_prompt = |path: &str| PROMPTS.contains(&plain(path).as_str());
    EDITORS.contains(&last(program))
        || is_prompt(program)
        || match given(arguments) {
            Given::Script(script) => is_prompt(script),
            Given::Program => false,
            // Nor is anything known of one whose arguments the system does not tell.
            Given::Nothing => !arguments.is_empty() && WITH_A_PROMPT.contains(&plain(program).as_str()),
        }
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The processes that go when `server` is to stop listening on `port`, each before what it led
/// to: as far up as each was started for this server alone, and all there is below. The same for
/// every other that shares the port: with the one that started them gone, nothing else tells that
/// they belong together, and any of them keeps the page there.
pub fn run_of(server: &Process, port: u16, all: &[Process]) -> Vec<Process> {
    let mut run = Vec::new();
    let sharing = all.iter().filter(|other| shares(other, server, port));
    for one in std::iter::once(server).chain(sharing) {
        if !run.iter().any(|known: &Process| known.is(one)) {
            add(top_of(one, port, all), all, &mut run);
        }
    }
    run
}

/// Whether the process is of the same server: the same program, on its port, for its project. A
/// tunnel that somebody opened from the project's directory is not.
fn shares(process: &Process, server: &Process, port: u16) -> bool {
    process.listens.contains(&port)
        && process.name == server.name
        && process.folder.is_some()
        && process.folder == server.folder
}

/// The one furthest up that was started for this server alone.
fn top_of<'a>(server: &'a Process, port: u16, all: &'a [Process]) -> &'a Process {
    let mut top = server;
    // Of the nearest process so far that shows it.
    let mut said = &server.conversation;
    // The list was not made in one moment, so nothing says that it is a tree.
    for _ in all {
        let Some(parent) = all.iter().find(|parent| parent.pid == top.parent) else {
            break;
        };
        let is_shared = parent.group != server.group
            || parent.in_an_app
            || parent.agent.is_some()
            || parent.typed_into
            || (!parent.listens.contains(&port) && has_another_child(parent, top, server, port, all));
        // The agent itself was not started in the conversation that it has.
        let is_the_agent = matches!(said, Conversation::Of { .. })
            && parent.conversation != Conversation::Hidden
            && parent.conversation != *said;
        if is_shared || is_the_agent {
            break;
        }
        if parent.conversation != Conversation::Hidden {
            said = &parent.conversation;
        }
        top = parent;
    }
    top
}

/// Adds the process and all below it.
fn add(top: &Process, all: &[Process], run: &mut Vec<Process>) {
    let mut at = run.len();
    run.push(top.clone());
    while at < run.len() {
        let above = run[at].pid;
        let below = all
            .iter()
            .filter(|process| process.parent == above && !run.iter().any(|known| known.pid == process.pid));
        let below: Vec<Process> = below.cloned().collect();
        run.extend(below);
        at += 1;
    }
}

/// Whether `parent` has a child beside the one that leads to `server`. Workers of the same
/// server, which share its port, are no others.
fn has_another_child(parent: &Process, child: &Process, server: &Process, port: u16, all: &[Process]) -> bool {
    all.iter()
        .any(|other| other.parent == parent.pid && other.pid != child.pid && !shares(other, server, port))
}

/// Those of the run that led to one that listens and can start it again. One whose server is
/// still `there` is only waiting for it, as npm does while the last page is let go of.
pub fn may_start_it_again<'a>(run: &'a [Process], port: u16, there: &[Process]) -> Vec<&'a Process> {
    let is_there = |process: &Process| there.iter().any(|other| other.is(process));
    let (servers, others): (Vec<&Process>, Vec<&Process>) =
        run.iter().partition(|process| process.listens.contains(&port));
    let has_none_left = |launcher: &Process| {
        let mut own = servers
            .iter()
            .filter(|server| above(server, run).any(|above| above.is(launcher)))
            .peekable();
        own.peek().is_some() && !own.any(|server| is_there(server))
    };
    let mut left = others;
    left.retain(|process| is_there(process) && has_none_left(process));
    left
}

/// All that was started with the run by the same command, the run included: what is in one of its
/// groups. A launcher that was left alone ends those as well, or they end with it.
pub fn started_together<'a>(run: &'a [Process], all: &'a [Process]) -> impl Iterator<Item = &'a Process> {
    all.iter().filter(|process| {
        run.iter()
            .any(|known| known.is(process) || known.group == process.group)
    })
}

/// Whether something that led to the run was left alone and is still `there`: it has others to
/// look after, and may be about to start this one again. What is in a group of its own, as the
/// person's shell is, does not.
pub fn is_looked_after(run: &[Process], there: &[Process]) -> bool {
    run.iter().any(|process| {
        !run.iter().any(|known| known.pid == process.parent)
            && there
                .iter()
                .any(|parent| parent.pid == process.parent && parent.group == process.group)
    })
}

/// Whether an agent is at work inside the run, as in a terminal or a web page for agents that a
/// server offers. One that an agent started is not meant: there the whole run is of the same
/// conversation.
pub fn works_inside(run: &[Process]) -> bool {
    run.iter().any(|process| {
        let is_in_another =
            |above: &Process| above.conversation != Conversation::Hidden && above.conversation != process.conversation;
        process.agent.is_some()
            || (matches!(process.conversation, Conversation::Of { .. }) && above(process, run).any(is_in_another))
    })
}

/// Whether an editor is open inside the run, as a server starts one to show where an error is.
/// What is written there and not saved is somebody's work.
pub fn is_written_inside(run: &[Process]) -> bool {
    run.iter().any(|process| EDITORS.contains(&process.name.as_str()))
}

/// What people call the agent that started the server: what the nearest process says that
/// shows with which variables it was started.
pub fn started_by(server: &Process, run: &[Process]) -> Option<String> {
    let mut known = std::iter::once(server).chain(above(server, run));
    let nearest = known.find(|process| process.conversation != Conversation::Hidden)?;
    nearest.conversation.agent().map(str::to_string)
}

/// The processes of `run` that led to `process`, the nearest first.
fn above<'a>(process: &Process, run: &'a [Process]) -> impl Iterator<Item = &'a Process> {
    let parent = |pid: i32| run.iter().find(move |other| other.pid == pid);
    std::iter::successors(parent(process.parent), move |process| parent(process.parent)).take(run.len())
}

/// Says of a port what a client has to know to ask for its server to be stopped, if the
/// server would be, and which agent started it.
pub fn describe(port: &mut ListeningPort, all: &[Process]) {
    let is_it = |process: &&Process| process.pid == port.pid && process.listens.contains(&port.port);
    let Some(server) = all.iter().find(is_it) else { return };
    let run = run_of(server, port.port, all);
    port.agent = started_by(server, &run);
    port.started = (!works_inside(&run) && !is_written_inside(&run)).then_some(server.started);
}

/// What people call the agents at work under a process, such as a terminal or an editor.
/// `parent` also knows the processes of other users: between a terminal and its shell there may
/// be one. What a terminal multiplexer runs is under no terminal.
pub fn agents_below(pid: i32, all: &[Process], parent: impl Fn(i32) -> Option<i32>) -> Vec<String> {
    let leads_there = |process: &&Process| {
        let mut above = std::iter::successors(Some(process.pid), |pid| parent(*pid).filter(|parent| *parent > 0));
        // No tree is so deep. The processes may change while it is looked at.
        above.by_ref().skip(1).take(256).any(|above| above == pid)
    };
    let agents = all.iter().filter(|process| process.agent.is_some());
    let mut names: Vec<String> = agents
        .filter(leads_there)
        .filter_map(|process| process.agent.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const PORT: u16 = 5173;

    /// One that shows it was started by the person, in a group of its own with the others made
    /// here.
    pub fn process(pid: i32, parent: i32, name: &str) -> Process {
        Process {
            pid,
            parent,
            group: 10,
            started: u64::from(pid.unsigned_abs()) * 1000,
            name: name.to_string(),
            in_an_app: false,
            typed_into: is_typed_into(name, &[]),
            listens: Vec::new(),
            folder: None,
            agent: None,
            conversation: Conversation::None,
        }
    }

    pub fn serving(pid: i32, parent: i32, name: &str) -> Process {
        Process {
            listens: vec![PORT],
            folder: Some("/home/shop".to_string()),
            ..process(pid, parent, name)
        }
    }

    pub fn of(id: &str) -> Conversation {
        Conversation::Of {
            agent: "Claude Code".to_string(),
            id: id.to_string(),
        }
    }

    pub fn agent(pid: i32, parent: i32) -> Process {
        Process {
            agent: Some("Claude Code".to_string()),
            ..process(pid, parent, "claude")
        }
    }

    /// The person's shell, which has a group of its own.
    pub fn shell(pid: i32) -> Process {
        Process {
            group: pid,
            conversation: Conversation::Hidden,
            ..process(pid, 1, "zsh")
        }
    }

    fn hidden(process: Process) -> Process {
        Process {
            conversation: Conversation::Hidden,
            ..process
        }
    }

    fn within(id: &str, process: Process) -> Process {
        Process {
            conversation: of(id),
            ..process
        }
    }

    /// The run of the process `pid`, by number.
    fn run(pid: i32, all: &[Process]) -> Vec<i32> {
        let server = all.iter().find(|process| process.pid == pid).unwrap();
        run_of(server, PORT, all).iter().map(|process| process.pid).collect()
    }

    fn inside(pid: i32, all: &[Process]) -> bool {
        let server = all.iter().find(|process| process.pid == pid).unwrap();
        works_inside(&run_of(server, PORT, all))
    }

    #[test]
    fn a_package_manager_and_a_watcher_go_with_the_server_and_the_shell_stays() {
        let all = [
            shell(5),
            process(10, 5, "npm"),
            hidden(process(11, 10, "sh")),
            process(12, 11, "nodemon"),
            serving(13, 12, "node"),
            process(14, 13, "esbuild"),
        ];
        assert_eq!(run(13, &all), [10, 11, 12, 13, 14]);
    }

    #[test]
    fn a_shell_that_starts_it_again_and_again_goes_also_where_its_variables_are_hidden() {
        for conversation in [Conversation::None, of("a")] {
            let of_it = |process: Process| Process {
                conversation: conversation.clone(),
                ..process
            };
            let all = [
                hidden(process(10, 1, "sh")),
                hidden(process(11, 10, "sh")),
                of_it(serving(12, 11, "node")),
            ];
            assert_eq!(run(12, &all), [10, 11, 12]);
        }
    }

    #[test]
    fn what_was_started_beside_it_is_left_alone() {
        // One script starts two servers, in one group.
        let mut all = vec![
            process(10, 1, "sh"),
            serving(11, 10, "node"),
            Process {
                listens: vec![8787],
                ..process(12, 10, "wrangler")
            },
        ];
        assert_eq!(run(11, &all), [11]);
        // A group is no sign of belonging together: a stranger may have joined it.
        all[2].parent = 1;
        assert_eq!(run(11, &all), [10, 11]);
    }

    #[test]
    fn an_application_and_an_editor_that_run_it_stay() {
        let editor = Process {
            in_an_app: true,
            ..process(10, 1, "Editor Helper")
        };
        let below = [process(11, 10, "npm"), serving(12, 11, "node")];
        assert_eq!(run(12, &[std::slice::from_ref(&editor), &below].concat()), [11, 12]);
        // It runs the server with a program of its own.
        let own = Process {
            in_an_app: true,
            ..serving(12, 10, "Editor Helper")
        };
        assert_eq!(run(12, &[editor, own.clone()]), [12]);
        // An application that is being worked on goes with what started it.
        assert_eq!(run(12, &[process(10, 5, "npm"), own]), [10, 12]);
        let all = [process(10, 5, "vim"), process(11, 10, "sh"), serving(12, 11, "node")];
        assert_eq!(run(12, &all), [11, 12]);
        // Somebody started it from Python's prompt.
        let python = Process {
            typed_into: true,
            ..process(10, 5, "Python")
        };
        assert_eq!(run(12, &[python, serving(12, 10, "node")]), [12]);
    }

    #[test]
    fn it_ends_below_the_agent_that_started_it() {
        // Its only child, in its group.
        let known = [
            agent(10, 5),
            hidden(within("a", process(11, 10, "zsh"))),
            within("a", serving(12, 11, "node")),
        ];
        assert_eq!(run(12, &known), [11, 12]);
        assert!(!inside(12, &known));
        // Under a name nobody knows. It was not started in the conversation it has.
        for conversation in [Conversation::None, of("whoever started it")] {
            let mut unknown = known.clone();
            unknown[0].agent = None;
            unknown[0].conversation = conversation;
            assert_eq!(run(12, &unknown), [11, 12]);
        }
    }

    #[test]
    fn a_master_goes_with_its_workers_and_a_helper() {
        let master = [
            serving(10, 5, "python"),
            process(11, 10, "tracker"),
            serving(12, 10, "python"),
            serving(13, 10, "python"),
        ];
        assert_eq!(run(12, &master), [10, 11, 12, 13]);
        // It gave the socket away.
        let mut without = master.to_vec();
        without.remove(1);
        without[0].listens.clear();
        assert_eq!(run(12, &without), [10, 12, 13]);
        // The same number, for another project.
        without[2].folder = Some("/home/blog".to_string());
        assert_eq!(run(12, &without), [12]);
    }

    #[test]
    fn those_that_share_the_port_go_together_though_nothing_leads_to_them_any_more() {
        // Workers whose master was killed, and one that made itself a group of its own.
        let mut all = vec![
            serving(12, 1, "python"),
            serving(13, 1, "python"),
            process(14, 13, "tracker"),
            Process {
                group: 20,
                ..serving(20, 1, "python")
            },
        ];
        assert_eq!(run(13, &all), [13, 14, 12, 20]);
        // One of them is started again and again.
        all.push(process(9, 1, "sh"));
        all[1].parent = 9;
        assert_eq!(run(12, &all), [12, 9, 13, 14, 20]);
        // At the other address the port has.
        let mut beside = all.clone();
        beside.push(serving(30, 1, "ssh"));
        assert_eq!(run(12, &beside), [12, 9, 13, 14, 20]);
        // An agent at work inside one is at work inside the server.
        assert!(!inside(12, &all));
        all.push(agent(15, 14));
        assert!(inside(12, &all));
    }

    #[test]
    fn what_can_start_it_again_is_told_from_what_waits_for_it() {
        let all = [
            shell(5),
            process(10, 5, "npm"),
            process(11, 10, "sh"),
            serving(12, 11, "node"),
            process(13, 12, "esbuild"),
        ];
        let run = run_of(&all[3], PORT, &all);
        let left = |there: &[Process]| -> Vec<i32> {
            let left = may_start_it_again(&run, PORT, there);
            left.iter().map(|process| process.pid).collect()
        };
        assert_eq!(left(&all), [0; 0]);
        assert_eq!(left(&[all[2].clone(), all[4].clone()]), [11]);
        assert_eq!(left(&[]), [0; 0]);
        assert!(!is_looked_after(&run, &all));

        let beside = [
            process(10, 5, "concurrently"),
            serving(12, 10, "node"),
            process(13, 10, "tsc"),
        ];
        let run = run_of(&beside[1], PORT, &beside);
        assert!(is_looked_after(&run, &beside));
        assert!(!is_looked_after(&run, &beside[2..]));
    }

    #[test]
    fn an_agent_at_work_inside_is_noticed() {
        let mut all = vec![process(10, 5, "npm"), serving(11, 10, "node"), agent(12, 11)];
        assert!(inside(11, &all));
        // Of one that is not known, by what it runs.
        all[2] = process(12, 11, "helper");
        assert!(!inside(11, &all));
        all.push(hidden(process(13, 12, "sh")));
        all.push(within("b", process(14, 13, "cargo")));
        assert!(inside(11, &all));
        // Also in a server that an agent started itself.
        for process in &mut all[..3] {
            process.conversation = of("a");
        }
        assert!(inside(11, &all));
        all[4].conversation = of("a");
        assert!(!inside(11, &all));
    }

    #[test]
    fn a_port_says_who_started_its_server_and_whether_it_would_be_stopped() {
        let mut port = ListeningPort {
            port: PORT,
            connect_host: "::1".to_string(),
            pid: 12,
            process: "ruby".to_string(),
            cwd: None,
            project: None,
            worktree: false,
            started: None,
            agent: None,
        };
        let mut all = vec![
            within("a", process(10, 1, "npm")),
            hidden(process(11, 10, "sh")),
            hidden(serving(12, 11, "ruby")),
        ];
        describe(&mut port, &all);
        assert_eq!(
            (port.started, port.agent.as_deref()),
            (Some(12_000), Some("Claude Code"))
        );
        for inside in [agent(13, 12), process(13, 12, "vim")] {
            all.push(inside);
            describe(&mut port, &all);
            assert_eq!((port.started, port.agent.as_deref()), (None, Some("Claude Code")));
            all.pop();
        }
    }

    #[test]
    fn agents_are_found_below_an_application_past_what_belongs_to_the_system() {
        let mut all = vec![process(10, 1, "Terminal"), agent(13, 12), agent(23, 22), agent(33, 1)];
        all[2].agent = Some("Codex".to_string());
        // 11 is `login`, which is not in the list.
        let parent = |pid: i32| {
            Some(
                [(13, 12), (12, 11), (11, 10), (23, 11), (10, 1), (33, 1)]
                    .iter()
                    .find(|it| it.0 == pid)?
                    .1,
            )
        };
        assert_eq!(agents_below(10, &all, parent), ["Claude Code", "Codex"]);
        assert_eq!(agents_below(33, &all, parent), [""; 0]);
        assert_eq!(agents_below(12, &all, parent), ["Claude Code"]);
    }

    #[test]
    fn an_agent_is_known_by_its_program_or_its_script() {
        let is = |program: &str, arguments: &[&str]| {
            let arguments: Vec<String> = arguments.iter().map(|argument| argument.to_string()).collect();
            agent_of(program, &arguments)
        };
        let node = "/opt/homebrew/bin/node";
        assert_eq!(is("/x/bin/claude", &["claude"]), Some("Claude Code"));
        assert_eq!(is("/x/share/claude/versions/2.1.9", &["-"]), Some("Claude Code"));
        assert_eq!(
            is("/Applications/Codex.app/Contents/Resources/codex", &[]),
            Some("Codex")
        );
        assert_eq!(is(node, &["node", "/opt/homebrew/bin/codex"]), Some("Codex"));
        let package = "/x/node_modules/@anthropic-ai/claude-code/cli.js";
        assert_eq!(is(node, &["node", "--no-warnings", package]), Some("Claude Code"));
        let sdk = "/x/node_modules/@anthropic-ai/claude-agent-sdk/cli.js";
        for before in [
            &["--no-warnings", "--enable-source-maps"][..],
            &["-r", "./a.js", "--max-old-space-size=4096"],
            &["--import", "tsx", "--"],
            &["run"],
        ] {
            for script in [package, sdk] {
                let arguments = [&["node"], before, &[script, "-p", "hello"]].concat();
                assert_eq!(is(node, &arguments), Some("Claude Code"), "{arguments:?}");
            }
        }
        assert_eq!(
            is("/x/@anthropic-ai/claude-code/bin/claude.exe", &["-"]),
            Some("Claude Code")
        );
        assert_eq!(is("/x/codex-aarch64-apple-darwin", &["-"]), Some("Codex"));
        // One that gave itself a name.
        assert_eq!(is(node, &["claude", "", ""]), Some("Claude Code"));

        assert_eq!(is("/Applications/Claude.app/Contents/MacOS/Claude", &[]), None);
        assert_eq!(is(node, &["node", "/x/claude/versions/server.js"]), None);
        assert_eq!(is(node, &["node", "build.js", "claude"]), None);
        assert_eq!(is(node, &["node", "build.js", package]), None);
        assert_eq!(is(node, &["node", "-e", package]), None);
        assert_eq!(is(node, &["node", "-r", package, "server.js"]), None);
        assert_eq!(is("/x/bin/claude-science", &[]), None);
        assert_eq!(is("/x/bin/codex-code-mode-host", &[]), None);
        assert_eq!(is("/usr/bin/vim", &["vim", package]), None);
        assert_eq!(is("/usr/bin/tail", &["tail", "/x/codex"]), None);
    }

    #[test]
    fn an_interpreter_with_nothing_to_run_is_typed_into() {
        let is = |program: &str, arguments: &[&str]| {
            let arguments: Vec<String> = arguments.iter().map(|argument| argument.to_string()).collect();
            is_typed_into(program, &arguments)
        };
        let python = "/x/Python.framework/Versions/3.9/Resources/Python.app/Contents/MacOS/Python";
        assert!(is(python, &["python3"]));
        assert!(is(python, &["python3", "-q", "-i", "setup.py"]));
        assert!(is("/x/bin/python3.12", &["python3", "/x/bin/ipython"]));
        assert!(is(python, &["python3", "-m", "ipykernel_launcher", "-f", "k.json"]));
        assert!(is("/x/bin/node", &["node", "--no-warnings"]));
        assert!(is("/usr/bin/ruby", &["ruby", "/usr/bin/irb"]));
        assert!(is("/usr/bin/vim", &[]));

        assert!(!is(python, &["python3", "-u", "manage.py", "-i"]));
        assert!(!is(python, &["python3", "-m", "http.server"]));
        assert!(!is(python, &["python3", "-c", "import this"]));
        assert!(!is(python, &["python3", "-"]));
        assert!(!is(python, &[]));
        // npm writes its title over its arguments.
        assert!(!is("/x/bin/node", &["npm run dev", "", ""]));
        assert!(!is("/bin/sh", &["sh"]));
    }

    #[test]
    fn a_conversation_is_known_by_its_variable_and_never_printed() {
        let started = |given: &'static [(&str, &str)]| {
            Conversation::from_variables(|name| {
                let found = given.iter().find(|(given, _)| *given == name);
                found.map(|(_, value)| value.to_string())
            })
        };
        assert_eq!(started(&[("CODEX_THREAD_ID", "")]), Conversation::None);
        let both = started(&[("CLAUDE_CODE_SESSION_ID", "secret"), ("CODEX_THREAD_ID", "secret")]);
        assert_eq!(both.agent(), Some("Codex"));
        assert!(!format!("{both:?}").contains("secret"));
    }
}
