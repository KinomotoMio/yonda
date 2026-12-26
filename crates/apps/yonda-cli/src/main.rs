mod call;
mod doctor;
mod hook;
mod host;
mod microphone;
mod record_commands;
mod stop_command;
mod support;

#[cfg(unix)]
mod close_command;
#[cfg(unix)]
mod drop_command;
#[cfg(unix)]
mod up;
#[cfg(unix)]
mod window_commands;

use support::{Arguments, UsageError, fail, say};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
yonda — use another machine as your dev machine, from this one.

For an agent, on the machine it works on:
  yonda call \"<what you need>\"   Reach the person when you need them, with a page to try or
                                 without, and wait for what they say. Read `yonda call
                                 --help` before the first call
  yonda calls [<number>]        The calls of the last week, or one and its answer
  yonda hook                    For the agent's own hooks: tells it of calls, and you that it
                                 stopped or waits. `yonda hook --help` sets it up

On this machine:
  yonda up <host>               Mirror the host's project ports to localhost here
      --all                      Mirror every listening port, not only project ones
      --offset <n>               Listen on (host port + n) here
      --remote-yonda <path>     Where yonda lives on the host, if not on its PATH
      --ssh-arg <arg>            Extra argument for ssh (repeatable)
  yonda drop <host> <file>...   Copy files to the host; their paths land on the clipboard
      --no-copy                  Only print the paths
      --ssh-arg <arg>
  yonda stop <host> <port>      Stop the dev server on a port of the host, with what started it
      --force                    End it at once if it does not stop: what it has not saved is lost
      --remote-yonda <path>, --ssh-arg <arg>
  yonda windows <host>          List the host's windows that can be opened
  yonda close <host> <id> [--quit] [--sure]    Close one of them there, or quit its application;
                                 --sure also if an agent is at work in it
  yonda window <host> <id>      Open one and report what arrives (a check, not a viewer)
      --frames <n>               Stop after this many frames (default 30)
      --lose-after <n>           After this many, say frames were lost, and count the
                                 frames that mend among what the host sends then
      --text <text>              Type this into the window first
  yonda report <host>           Fetch the record of the latest stream the host sent, to any
                                 client, also while it runs: numbers only, a file to attach
                                 to an issue. Saved here and summed up
      --back <n>                 The stream n before the latest
      --output <file>            Where to save it (default yonda-record-<date>-<time>.jsonl)
      --every <seconds>          How long a row of the summary covers (default 10)

On either:
  yonda replay <file>           Sum up a record saved by `report`
      --pacing <strategy>        Play it back to this pacing strategy, as `strategies` names
                                 them: what it would have decided, told the same
      --output <file>            Save what it decided, as a record
      --every <seconds>          How long a row covers (default 10)
  yonda doctor [<host>]         Say what does not work here, or on the way to the host and
                                 there, and what to do about it. It only looks. `yonda doctor
                                 --help` lists the exit statuses
      --json                     The same for programs
      --remote-yonda <path>, --ssh-arg <arg>
  yonda strategies [--json]     The ways there are to pace a stream: what each does, when to
                                 choose it, where it comes from and what can be set on it

On the host:
  yonda host ports [--all] [--json]    Show what would be mirrored
  yonda host stop <port> [--force] [--json]    As `yonda stop`, of a server here
  yonda host watch [--all]             Stream port changes (what `up` runs over SSH)
  yonda host attach                    Connect a client to the host program (run over SSH)
  yonda host report                    As `yonda report`, of the streams this machine sent:
                                        --back, --output and --every likewise
  yonda host pacing [<strategy>]       What the host program paces streams by; with one, as
                                        `strategies` names them, pace by it from now until
                                        it is started again, a stream being sent included
  yonda host transport [<strategy>]    The same for the transport strategy of its direct
                                        connections, the ones there are included
  yonda host repair [<strategy>]       The same for what a client that lost frames is sent
                                        on its way with
  yonda host serve --demo              A host program with made-up windows, for testing

  yonda microphone status              A trial: a microphone called Yonda for the programs on
                                        this Mac. `yonda microphone --help` has the rest

<host> is anything `ssh <host>` accepts.";

fn main() {
    let tokens: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = run(&tokens) {
        fail(&error.0, 2);
    }
}

fn run(tokens: &[String]) -> Result<(), UsageError> {
    let Some((command, rest)) = tokens.split_first() else {
        say(USAGE);
        return Ok(());
    };
    match command.as_str() {
        "up" => {
            let args = Arguments::parse(rest, &["--all"], &["--offset", "--remote-yonda", "--ssh-arg"])?;
            let [host] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda up <host>".to_string()));
            };
            let offset = match args.value("--offset") {
                None => 0,
                Some(text) => text
                    .parse::<u16>()
                    .ok()
                    .filter(|&number| number <= 60000)
                    .ok_or_else(|| UsageError("--offset must be a number between 0 and 60000".to_string()))?,
            };
            up_command(
                host,
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
                args.has("--all"),
                offset,
            )
        }
        "drop" => {
            let args = Arguments::parse(rest, &["--no-copy"], &["--ssh-arg"])?;
            let [host, files @ ..] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda drop <host> <file>...".to_string()));
            };
            if files.is_empty() {
                return Err(UsageError("usage: yonda drop <host> <file>...".to_string()));
            }
            drop_files(host, files, args.values("--ssh-arg"), !args.has("--no-copy"));
        }
        "stop" => {
            let args = Arguments::parse(rest, &["--force"], &["--remote-yonda", "--ssh-arg"])?;
            let [host, port] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda stop <host> <port>".to_string()));
            };
            stop_command::run(
                host,
                stop_command::port(port)?,
                args.has("--force"),
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
            );
        }
        "host" => {
            let Some((subcommand, rest)) = rest.split_first() else {
                return Err(UsageError(
                    "usage: yonda host ports|stop|watch|answer|picture|later|attach|report|pacing|transport|repair|serve"
                        .to_string(),
                ));
            };
            let args = Arguments::parse(
                rest,
                &["--all", "--json", "--demo", "--force"],
                &["--interval", "--socket", "--back", "--output", "--every", "--as"],
            )?;
            let allowed = match subcommand.as_str() {
                "pacing" | "transport" | "repair" | "answer" | "picture" | "stop" => 1,
                "later" => 2,
                _ => 0,
            };
            if let Some(extra) = args.positionals.get(allowed) {
                return Err(UsageError(format!("unexpected argument {extra}")));
            }
            match subcommand.as_str() {
                "pacing" | "transport" | "repair" => host::run_choose(
                    args.value("--socket"),
                    subcommand,
                    args.positionals.first().map(String::as_str),
                ),
                "ports" => host::run_ports(args.has("--all"), args.has("--json")),
                "stop" => {
                    let port = args.positionals.first().ok_or_else(|| {
                        UsageError(
                            "usage: yonda host stop <port> [--as <pid>:<started>] [--force] [--json]".to_string(),
                        )
                    })?;
                    let seen = args.value("--as").map(stop_command::seen).transpose()?;
                    stop_command::run_here(stop_command::port(port)?, seen, args.has("--force"), args.has("--json"))
                }
                "watch" => {
                    let interval = args
                        .value("--interval")
                        .and_then(|text| text.parse::<f64>().ok())
                        .unwrap_or(1.0);
                    if !(0.1..=3600.0).contains(&interval) {
                        return Err(UsageError("--interval must be at least 0.1".to_string()));
                    }
                    host::run_watch(args.has("--all"), std::time::Duration::from_secs_f64(interval))
                }
                "picture" => {
                    let number = args.positionals.first().and_then(|number| number.parse().ok());
                    host::run_picture(number.ok_or_else(|| UsageError("usage: yonda host picture <number>".into()))?)
                }

                "answer" => {
                    let number = args.positionals.first().and_then(|number| number.parse().ok());
                    host::run_answer(number.ok_or_else(|| {
                        UsageError("usage: yonda host answer <number>, with the answer on standard input".to_string())
                    })?)
                }
                "later" => {
                    let numbers = args.positionals.iter().map(|number| number.parse::<u64>().ok());
                    let numbers: Option<Vec<u64>> = numbers.collect();
                    let usage = || UsageError("usage: yonda host later <number> [<seconds>]".to_string());
                    let numbers = numbers.ok_or_else(usage)?;
                    let number = numbers.first().and_then(|number| u32::try_from(*number).ok());
                    host::run_later(number.ok_or_else(usage)?, numbers.get(1).copied())
                }
                "attach" => host::run_attach(args.value("--socket")),
                "report" => host::run_report(
                    args.value("--socket"),
                    back(&args)?,
                    args.value("--output"),
                    every(&args)?,
                ),
                "serve" => host::run_serve(args.has("--demo"), args.value("--socket")),
                other => return Err(UsageError(format!("unknown command: host {other}"))),
            }
        }
        "windows" => {
            let args = Arguments::parse(rest, &[], &["--remote-yonda", "--ssh-arg"])?;
            let [host] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda windows <host>".to_string()));
            };
            list_windows(host, args.values("--ssh-arg"), args.value("--remote-yonda"));
        }
        "close" => {
            let args = Arguments::parse(rest, &["--quit", "--sure"], &["--remote-yonda", "--ssh-arg"])?;
            let usage = || UsageError("usage: yonda close <host> <id> [--quit] [--sure]".to_string());
            let [host, id] = args.positionals.as_slice() else {
                return Err(usage());
            };
            close_window(
                host,
                id.parse::<u32>().map_err(|_| usage())?,
                args.has("--quit"),
                args.has("--sure"),
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
            );
        }
        "window" => {
            let args = Arguments::parse(
                rest,
                &[],
                &["--frames", "--lose-after", "--text", "--remote-yonda", "--ssh-arg"],
            )?;
            let usage = || UsageError("usage: yonda window <host> <id>".to_string());
            let [host, id] = args.positionals.as_slice() else {
                return Err(usage());
            };
            let window = id.parse::<u32>().map_err(|_| usage())?;
            let frames = match args.value("--frames") {
                None => 30,
                Some(text) => text
                    .parse::<usize>()
                    .ok()
                    .filter(|&count| count >= 1)
                    .ok_or_else(|| UsageError("--frames must be a number of at least 1".to_string()))?,
            };
            let lose_after = match args.value("--lose-after") {
                None => None,
                Some(text) => Some(
                    text.parse::<usize>()
                        .ok()
                        .filter(|&count| count >= 1)
                        .ok_or_else(|| UsageError("--lose-after must be a number of at least 1".to_string()))?,
                ),
            };
            probe_window(
                host,
                window,
                frames,
                lose_after,
                args.value("--text"),
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
            );
        }
        "report" => {
            let args = Arguments::parse(
                rest,
                &[],
                &["--back", "--output", "--every", "--remote-yonda", "--ssh-arg"],
            )?;
            let [host] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda report <host>".to_string()));
            };
            report(
                host,
                back(&args)?,
                args.value("--output"),
                every(&args)?,
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
            );
        }
        "replay" => {
            let args = Arguments::parse(rest, &[], &["--pacing", "--output", "--every"])?;
            let [file] = args.positionals.as_slice() else {
                return Err(UsageError("usage: yonda replay <file>".to_string()));
            };
            record_commands::run_replay(file, args.value("--pacing"), every(&args)?, args.value("--output"));
        }
        "call" => match call::request(rest)? {
            Some(request) => call::ask(request),
            None => say(call::HELP),
        },
        "calls" => {
            let args = Arguments::parse(rest, &["--wait", "--json", "--withdraw"], &["--at-most"])?;
            let number = match args.positionals.as_slice() {
                [] => {
                    call::list(args.has("--json"));
                    return Ok(());
                }
                [number] => number
                    .parse::<u32>()
                    .map_err(|_| UsageError(format!("{number} is not the number of a call")))?,
                _ => return Err(UsageError("usage: yonda calls [<number>]".to_string())),
            };
            if args.has("--withdraw") {
                call::withdraw(number);
            } else {
                let at_most = call::at_most(&args)?;
                call::one(
                    number,
                    args.has("--wait") || at_most.is_some(),
                    at_most,
                    args.has("--json"),
                );
            }
        }
        "hook" => {
            let args = Arguments::parse(rest, &["--help", "-h"], &[])?;
            if args.has("--help") || args.has("-h") {
                say(hook::HELP);
            } else {
                hook::run();
            }
        }
        "doctor" => {
            let args = Arguments::parse(rest, &["--json", "--help", "-h"], &["--remote-yonda", "--ssh-arg"])?;
            if args.has("--help") || args.has("-h") {
                say(doctor::HELP);
                return Ok(());
            }
            let host = match args.positionals.as_slice() {
                [] if args.value("--remote-yonda").or(args.value("--ssh-arg")).is_none() => None,
                [host] => Some(host.as_str()),
                _ => return Err(UsageError("usage: yonda doctor [<host>]".to_string())),
            };
            doctor::run(
                host,
                args.values("--ssh-arg"),
                args.value("--remote-yonda"),
                args.has("--json"),
            );
        }
        "microphone" => {
            let args = Arguments::parse(rest, &["--help", "-h"], &[])?;
            if args.has("--help") || args.has("-h") {
                say(microphone::HELP);
                return Ok(());
            }
            match args.positionals.as_slice() {
                [word] if ["status", "install", "remove"].contains(&word.as_str()) => microphone::run(word),
                _ => return Err(UsageError("usage: yonda microphone status|install|remove".to_string())),
            }
        }
        "strategies" => {
            let args = Arguments::parse(rest, &["--json"], &[])?;
            if let Some(extra) = args.positionals.first() {
                return Err(UsageError(format!("unexpected argument {extra}")));
            }
            let strategies = strategies();
            if args.has("--json") {
                say(&serde_json::to_string_pretty(&strategies).unwrap_or_default());
            } else {
                say(&format!(
                    "{}{STRATEGIES_NOTE}",
                    yonda_protocol::strategy::describe(&strategies)
                ));
            }
        }
        "version" | "--version" => say(VERSION),
        "help" | "--help" | "-h" => say(USAGE),
        other => return Err(UsageError(format!("unknown command: {other}\n\n{USAGE}"))),
    }
    Ok(())
}

/// How many streams before the latest the record asked for is of.
fn back(args: &Arguments) -> Result<u32, UsageError> {
    match args.value("--back") {
        None => Ok(0),
        Some(text) => text
            .parse::<u32>()
            .map_err(|_| UsageError("--back must be a number of streams".to_string())),
    }
}

/// How many seconds a row of a record's summary covers.
fn every(args: &Arguments) -> Result<u64, UsageError> {
    match args.value("--every") {
        None => Ok(10),
        Some(text) => text
            .parse::<u64>()
            .ok()
            .filter(|seconds| (1..=3600).contains(seconds))
            .ok_or_else(|| UsageError("--every must be a number of seconds, at least 1".to_string())),
    }
}

const STRATEGIES_NOTE: &str = "\
One of each is used. Nothing has to be chosen: the defaults are what a host uses unless told
otherwise. To choose, set these in the environment of the host program before it starts:

  YONDA_PACING=<name>            or  <name>:<key>=<value>,<key>=<value>
  YONDA_TRANSPORT=<name>   likewise
  YONDA_REPAIR=<name>      likewise

or, while it runs, on the host: yonda host pacing|transport|repair <name>.

What a host is told that it cannot do, it says in its trace, and uses the default.";

#[cfg(unix)]
fn strategies() -> Vec<yonda_protocol::strategy::Strategy> {
    yonda_unix::strategies()
}

// Without a platform there is no direct connection, and so no transport to choose.
#[cfg(not(unix))]
fn strategies() -> Vec<yonda_protocol::strategy::Strategy> {
    yonda_host::pacing::strategies()
}

#[cfg(unix)]
fn up_command(host: &str, ssh_args: &[String], remote_yonda: Option<&str>, include_all: bool, offset: u16) -> ! {
    up::run(host, ssh_args, remote_yonda, include_all, offset)
}

#[cfg(unix)]
fn drop_files(host: &str, files: &[String], ssh_args: &[String], copy_to_clipboard: bool) {
    drop_command::run(host, files, ssh_args, copy_to_clipboard)
}

#[cfg(unix)]
fn list_windows(host: &str, ssh_args: &[String], remote_yonda: Option<&str>) {
    window_commands::run_list(host, ssh_args, remote_yonda)
}

#[cfg(unix)]
fn close_window(host: &str, window: u32, quit: bool, sure: bool, ssh_args: &[String], remote_yonda: Option<&str>) {
    close_command::run(host, window, quit, sure, ssh_args, remote_yonda)
}

#[cfg(not(unix))]
fn close_window(_: &str, _: u32, _: bool, _: bool, _: &[String], _: Option<&str>) {
    fail("`yonda close` is not available on this platform yet", 1)
}

#[cfg(unix)]
fn probe_window(
    host: &str,
    window: u32,
    frames: usize,
    lose_after: Option<usize>,
    text: Option<&str>,
    ssh_args: &[String],
    remote_yonda: Option<&str>,
) {
    window_commands::run_probe(host, window, frames, lose_after, text, ssh_args, remote_yonda)
}

#[cfg(unix)]
fn report(host: &str, back: u32, output: Option<&str>, every: u64, ssh_args: &[String], remote_yonda: Option<&str>) {
    window_commands::run_report(host, back, output, every, ssh_args, remote_yonda)
}

#[cfg(not(unix))]
fn report(_: &str, _: u32, _: Option<&str>, _: u64, _: &[String], _: Option<&str>) {
    fail("`yonda report` is not available on this platform yet", 1)
}

// The only transport so far drives the system `ssh` through a shared connection, which
// OpenSSH supports on Unix alone. Other platforms need the built-in SSH transport.
#[cfg(not(unix))]
fn up_command(_: &str, _: &[String], _: Option<&str>, _: bool, _: u16) -> ! {
    fail("`yonda up` is not available on this platform yet", 1)
}

#[cfg(not(unix))]
fn drop_files(_: &str, _: &[String], _: &[String], _: bool) {
    fail("`yonda drop` is not available on this platform yet", 1)
}

#[cfg(not(unix))]
fn list_windows(_: &str, _: &[String], _: Option<&str>) {
    fail("`yonda windows` is not available on this platform yet", 1)
}

#[cfg(not(unix))]
fn probe_window(_: &str, _: u32, _: usize, _: Option<usize>, _: Option<&str>, _: &[String], _: Option<&str>) {
    fail("`yonda window` is not available on this platform yet", 1)
}
