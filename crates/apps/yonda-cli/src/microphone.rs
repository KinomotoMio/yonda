//! `yonda microphone`: a microphone called Yonda for the other programs on this Mac. A trial.

pub const HELP: &str = "\
yonda microphone — a trial: a microphone called Yonda for the other programs on this Mac, for
the voice of somebody who is at another one. Nothing speaks into it yet. Whether macOS accepts
it is what the trial is to find out.

  yonda microphone status         Whether it is installed, in which version, and whether macOS
                                  offers it. Exits with 0 if it does, 1 if it is not
                                  installed and 3 if macOS does not show it
  sudo yonda microphone install   Install the one that came with this Yonda.app. If macOS does
                                  not load it, it is removed again, and the version before
                                  it that worked is put back
  sudo yonda microphone remove    Remove it, and nothing else

Installing and removing need an administrator, for a folder of the system
(/Library/Audio/Plug-Ins/HAL), and stop all sound on this Mac for a moment. Yonda never asks
for a password: sudo does. No program changes its microphone by this. You choose Yonda in it.";

#[cfg(not(unix))]
pub fn run(_: &str) {
    crate::support::fail("`yonda microphone` is not available on this platform", 1)
}

#[cfg(unix)]
pub use here::run;

#[cfg(unix)]
mod here {
    use yonda_unix::microphone::{self, Installed, Refused, Removed, Status};
    use yonda_unix::shell::shell_quote;

    use crate::support::{fail, say};

    const SILENCE: &str = "All sound on this Mac stops for a moment.";

    /// `word` is one of those in [`HELP`](super::HELP).
    pub fn run(word: &str) {
        if !microphone::is_possible() {
            fail("`yonda microphone` is not available on this platform", 1);
        }
        match word {
            "install" => install(),
            "remove" => remove(),
            _ => status(),
        }
    }

    fn status() {
        let (text, code) = told(&microphone::status());
        say(&text);
        std::process::exit(code)
    }

    /// The exit status is the one in [`HELP`](super::HELP). The command itself goes by it when
    /// it waits for macOS to load the plug-in.
    fn told(status: &Status) -> (String, i32) {
        match status {
            Status::NotInstalled => ("The Yonda microphone is not installed.".to_string(), 1),
            Status::Installed { version, is_seen: true } => {
                (format!("The Yonda microphone {version} is installed."), 0)
            }
            Status::Installed { version, .. } => (
                format!(
                    "The Yonda microphone {version} is installed, but macOS does not show it. Restart this Mac. If that \
                     changes nothing, remove it: {}",
                    as_root("remove")
                ),
                3,
            ),
        }
    }

    fn install() {
        // Before anybody types a password for nothing.
        if let Err(problem) = microphone::may_be_installed() {
            fail(&words(&problem), 1);
        }
        only_root("install");
        match microphone::install(|| say(SILENCE)) {
            Ok(Installed::Now(version)) => say(&format!(
                "The Yonda microphone {version} is installed, and macOS offers it to programs."
            )),
            Ok(Installed::Already(version)) => say(&format!(
                "The Yonda microphone {version} is installed already. Nothing was changed."
            )),
            Ok(Installed::AfterRestart(version)) => say(&format!(
                "The Yonda microphone {version} is installed, but macOS did not start its audio service again. Restart \
                 this Mac to have it loaded."
            )),
            Ok(Installed::NotLoaded { back: None }) => {
                fail("this macOS did not load the Yonda microphone. It was removed again.", 1)
            }
            Ok(Installed::NotLoaded { back: Some(version) }) => fail(
                &format!("this macOS did not load the new Yonda microphone. Version {version} is back in its place."),
                1,
            ),
            Err(problem) => fail(&words(&problem), 1),
        }
    }

    fn remove() {
        only_root("remove");
        match microphone::remove(|| say(SILENCE)) {
            Ok(Removed::Now) => say("The Yonda microphone is removed."),
            Ok(Removed::NotInstalled) => say("The Yonda microphone is not installed."),
            Ok(Removed::AfterRestart) => say(
                "The Yonda microphone is removed, but macOS did not start its audio service again. Until this Mac is \
                 restarted, programs may still offer it.",
            ),
            Err(problem) => fail(&words(&problem), 1),
        }
    }

    fn only_root(word: &str) {
        if !microphone::is_root() {
            fail(&format!("this needs an administrator. Run:\n  {}", as_root(word)), 1);
        }
    }

    fn as_root(word: &str) -> String {
        format!("sudo {} microphone {word}", shell_quote(&microphone::program()))
    }

    fn words(problem: &Refused) -> String {
        match problem {
            Refused::NoApp => {
                "this yonda did not come with a Yonda.app that has the microphone. Use the one in the app: \
                 Yonda.app/Contents/Helpers/yonda"
                    .to_string()
            }
            Refused::Quarantined(path) => format!(
                "macOS has marked {} as downloaded, and does not load it like that. Install Yonda with its installer, or \
                 build it on this Mac.",
                path.display()
            ),
            Refused::Unsigned => "the microphone in this Yonda.app is not as it was built, so it was not installed. \
                 Install Yonda again."
                .to_string(),
            Refused::NotOurs(path) => format!(
                "{} is not Yonda's, or is too damaged to tell. It was left alone. If you know that it can go, delete it \
                 and restart this Mac.",
                path.display()
            ),
            Refused::File(path, error) => format!("{}: {error}", path.display()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_exit_status_says_whether_macos_shows_it() {
            let installed = |is_seen| Status::Installed {
                version: "1.0".to_string(),
                is_seen,
            };
            let all = [Status::NotInstalled, installed(true), installed(false)];
            assert_eq!(all.map(|status| told(&status).1), [1, 0, 3]);
            assert!(told(&installed(false)).0.contains(" microphone remove"));
        }
    }
}
