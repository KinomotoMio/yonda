//! What may live where. Each rule names what it protects; `docs/architecture.md` says why.
//!
//! The checks read text. That is crude, and it is enough: what they look for (`std::env`,
//! `libc`, a platform `cfg`) has no innocent spelling, and a test that needs no compiler
//! plugin keeps working.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// The only crates a core crate may depend on. Anything else brings a platform, a network
/// stack or a runtime into code that every platform shares.
const CORE_MAY_DEPEND_ON: &[&str] = &["serde", "serde_json", "yonda-protocol"];

/// What core code may not say, and what to do instead.
const NOT_IN_CORE: &[(&str, &str)] = &[
    (
        "cfg(unix",
        "core is the same on every platform; put what differs in an adapter, behind an interface",
    ),
    (
        "cfg(windows",
        "core is the same on every platform; put what differs in an adapter, behind an interface",
    ),
    (
        "cfg(target_",
        "core is the same on every platform; put what differs in an adapter, behind an interface",
    ),
    (
        "cfg(not(",
        "core is the same on every platform; put what differs in an adapter, behind an interface",
    ),
    (
        "cfg(any(",
        "core is the same on every platform; put what differs in an adapter, behind an interface",
    ),
    (
        "libc",
        "core calls nothing of the system's; an adapter does, and hands in the result",
    ),
    ("std::os::", "core uses nothing that only one system has"),
    ("unsafe", "core has no unsafe code"),
    ("extern \"C\"", "core has no foreign code"),
    (
        "std::process",
        "core starts no programs and does not end the process; an adapter or a program does",
    ),
    (
        "std::env",
        "core does not read its surroundings; take the value as an argument (see settings.rs)",
    ),
    (
        "std::fs",
        "core does not touch files; ask through an interface, or take the value as an argument",
    ),
    (
        "std::net",
        "core opens no connections; it is handed a reader and a writer, or an interface",
    ),
];

/// A pacer is told the time. One that asks for it cannot be played back against a record.
const NOT_IN_PACING: &[(&str, &str)] = &[
    (
        "Instant::now",
        "a pacer is told the time (`now`), so that a recorded stream can be played back",
    ),
    (
        "SystemTime::now",
        "a pacer is told the time (`now`), so that a recorded stream can be played back",
    ),
];

/// What a program (`crates/apps`) may not say. It may choose an adapter by platform, and
/// that is all it knows of platforms.
const NOT_IN_APPS: &[(&str, &str)] = &[
    (
        "libc",
        "a program holds no platform code; it belongs in the platform's adapter",
    ),
    (
        "std::os::",
        "a program holds no platform code; it belongs in the platform's adapter",
    ),
    ("unsafe", "a program holds no unsafe code; it belongs in an adapter"),
    (
        "cfg(target_",
        "a program chooses an adapter by family (`cfg(unix)`), and the adapter knows the rest",
    ),
];

const PROGRAMS: &[&str] = &["yonda-cli", "yonda-ffi", "yonda-bindgen"];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("this crate is two directories below the repository's root")
        .to_path_buf()
}

fn crates_in(ring: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(repository().join("crates").join(ring))
        .unwrap_or_else(|error| panic!("crates/{ring}: {error}"))
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.join("Cargo.toml").is_file())
        .collect();
    found.sort();
    assert!(!found.is_empty(), "crates/{ring} holds no crates");
    found
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    found.sort();
}

fn shown(path: &Path) -> String {
    path.strip_prefix(repository()).unwrap_or(path).display().to_string()
}

/// The lines of a source file that are not tests or comments, numbered from 1.
///
/// Tests are exempt: a file named `tests.rs`, and everything from a test module that begins
/// at the left margin to the end of the file (this repository puts them last). Tests may
/// use a socket pair or a temporary directory to stand in for the world.
fn code(path: &Path) -> Vec<(usize, String)> {
    if path.file_name().is_some_and(|name| name == "tests.rs") {
        return Vec::new();
    }
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", shown(path)));
    text.lines()
        .enumerate()
        .take_while(|(_, line)| !line.starts_with("#[cfg(test)]") && !line.starts_with("#[cfg(all(test"))
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .map(|(number, line)| (number + 1, line.to_string()))
        .collect()
}

/// Where a file says something it may not, with what to do instead.
fn offences(files: &[PathBuf], forbidden: &[(&str, &str)], found: &mut String) {
    for path in files {
        for (number, line) in code(path) {
            for (what, instead) in forbidden {
                if line.contains(what) {
                    let _ = writeln!(found, "  {}:{number}: `{what}`: {instead}", shown(path));
                }
            }
        }
    }
}

/// The names a manifest depends on, and whether it has dependencies for some targets only.
fn dependencies(manifest: &Path) -> (BTreeSet<String>, bool) {
    let text = std::fs::read_to_string(manifest).unwrap_or_else(|error| panic!("{}: {error}", shown(manifest)));
    let (mut names, mut per_target, mut listing) = (BTreeSet::new(), false, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            per_target |= line.starts_with("[target.");
            listing = line.ends_with("dependencies]");
        } else if listing && !line.is_empty() && !line.starts_with('#') {
            let name = line.split(['.', ' ', '=']).next().unwrap_or_default();
            names.insert(name.to_string());
        }
    }
    (names, per_target)
}

fn verdict(rule: &str, found: String) {
    assert!(
        found.is_empty(),
        "\n{rule}\n\n{found}\nWhat belongs where, and why: docs/architecture.md\n"
    );
}

#[test]
fn core_depends_on_nothing_but_itself() {
    let mut found = String::new();
    for directory in crates_in("core") {
        let manifest = directory.join("Cargo.toml");
        let (names, per_target) = dependencies(&manifest);
        for name in names.iter().filter(|name| !CORE_MAY_DEPEND_ON.contains(&name.as_str())) {
            let _ = writeln!(found, "  {}: depends on `{name}`", shown(&manifest));
        }
        if per_target {
            let _ = writeln!(
                found,
                "  {}: has dependencies for some platforms only",
                shown(&manifest)
            );
        }
    }
    verdict(
        "A core crate depends only on the protocol and on serde: no platform, no network stack, \
         no runtime, and not on the other side (host and client meet in the protocol).",
        found,
    );
}

#[test]
fn core_is_the_same_on_every_platform_and_reaches_nothing_outside_the_process() {
    let mut found = String::new();
    for directory in crates_in("core") {
        let mut files = Vec::new();
        sources(&directory.join("src"), &mut files);
        offences(&files, NOT_IN_CORE, &mut found);
    }
    verdict(
        "Core code is the same on every platform and reaches nothing outside the process. \
         What a platform supplies comes in through an interface or as a value.",
        found,
    );
}

#[test]
fn a_pacer_is_told_the_time() {
    let mut files = Vec::new();
    sources(&repository().join("crates/core/yonda-host/src/pacing"), &mut files);
    assert!(
        !files.is_empty(),
        "the pacing module has moved; this rule has to follow it"
    );
    let mut found = String::new();
    offences(&files, NOT_IN_PACING, &mut found);
    verdict("Pacing decides from what it is told, the time included.", found);
}

#[test]
fn adapters_do_not_depend_on_programs() {
    let mut found = String::new();
    for directory in crates_in("adapters") {
        let manifest = directory.join("Cargo.toml");
        for name in dependencies(&manifest)
            .0
            .iter()
            .filter(|name| PROGRAMS.contains(&name.as_str()))
        {
            let _ = writeln!(found, "  {}: depends on `{name}`", shown(&manifest));
        }
    }
    verdict(
        "An adapter serves the core. The programs are built from adapters, not the other way.",
        found,
    );
}

#[test]
fn programs_hold_no_platform_code() {
    let mut found = String::new();
    for directory in crates_in("apps") {
        let mut files = Vec::new();
        sources(&directory.join("src"), &mut files);
        offences(&files, NOT_IN_APPS, &mut found);
    }
    verdict(
        "A program is assembled from the core and the adapter for its platform. It chooses the \
         adapter and holds no platform code of its own.",
        found,
    );
}

#[test]
fn the_rules_see_what_they_look_for() {
    // A rule that never fires may be looking in the wrong place. This one must: the Unix
    // adapter is where the platform code is.
    let mut files = Vec::new();
    sources(&repository().join("crates/adapters/yonda-unix/src"), &mut files);
    let mut found = String::new();
    offences(&files, NOT_IN_CORE, &mut found);
    assert!(
        found.contains("libc") && found.contains("std::env"),
        "the check for platform code found none in the Unix adapter, so it is not looking properly"
    );
}
