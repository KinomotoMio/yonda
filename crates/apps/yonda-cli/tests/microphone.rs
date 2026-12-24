//! `yonda microphone` as it is run by somebody who is no administrator.
#![cfg(unix)]

use std::process::{Command, Output};

fn microphone(home: &std::path::Path, word: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_yonda"))
        .args(["microphone", word])
        .env("HOME", home)
        .env("YONDA_HOME", home.join("state"))
        .output()
        .unwrap()
}

#[test]
fn it_leaves_nothing_in_the_home_and_does_nothing_without_an_administrator() {
    // As root it would do what it says.
    let who = Command::new("/usr/bin/id").arg("-u").output().unwrap();
    if who.stdout == b"0\n" {
        return;
    }
    let home = std::env::temp_dir().join(format!("yonda-microphone-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let status = microphone(&home, "status");
    assert!(matches!(status.status.code(), Some(0 | 1 | 3)));
    // This one did not come in an app.
    assert_eq!(microphone(&home, "install").status.code(), Some(1));
    let remove = microphone(&home, "remove");
    assert_eq!(remove.status.code(), Some(1));
    let said = String::from_utf8(remove.stderr).unwrap();
    if cfg!(target_os = "macos") {
        let program = std::path::Path::new(env!("CARGO_BIN_EXE_yonda"))
            .canonicalize()
            .unwrap();
        assert!(
            said.contains(&format!("sudo '{}' microphone remove", program.display())),
            "{said}"
        );
    }
    assert_eq!(microphone(&home, "whatever").status.code(), Some(2));
    // What an administrator's run would leave there would be root's.
    let left: Vec<_> = std::fs::read_dir(&home).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(&home).unwrap();
}
