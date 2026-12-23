//! `yonda doctor` as it is run, with a made-up home. The app of whoever runs this may be open
//! or not, so what it says of that is not looked at.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

use yonda_protocol::doctor::Report;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("yonda-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Home(path)
    }

    fn doctor(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_yonda"))
            .arg("doctor")
            .args(arguments)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", self.0.join("bin"))
            .env("YONDA_HOME", self.0.join("state/deep"))
            .output()
            .unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn it_names_neither_the_home_nor_what_a_hook_holds_and_changes_nothing() {
    let home = Home::new("ann-example");
    let claude = home.0.join(".claude");
    std::fs::create_dir(&claude).unwrap();
    let hooks = r#"[{"hooks":[{"type":"command","command":"TOKEN=hunter2 yonda hook"}]}]"#;
    let settings = format!(r#"{{"hooks":{{"SessionStart":{hooks},"Stop":{hooks}}}}}"#);
    std::fs::write(claude.join("settings.json"), &settings).unwrap();

    for arguments in [&["--json"][..], &[]] {
        let output = home.doctor(arguments);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(
            matches!(output.status.code(), Some(1 | 3)),
            "{:?}: {text}",
            output.status
        );
        assert!(text.contains("~/.claude/settings.json"), "{text}");
        assert!(!text.contains("ann-example") && !text.contains("hunter2"), "{text}");
        if arguments == ["--json"] {
            let report: Report = yonda_protocol::call::decode(&text).expect("one line of JSON");
            assert_eq!(report.doctor, 1);
        }
    }
    let there: Vec<_> = std::fs::read_dir(&home.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(there, [".claude"]);
    assert_eq!(std::fs::read_to_string(claude.join("settings.json")).unwrap(), settings);
}

#[test]
fn it_says_how_it_is_used() {
    let home = Home::new("usage");
    assert_eq!(home.doctor(&["--fix"]).status.code(), Some(2));
    let help = home.doctor(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("not permission to change anything")
    );
}
