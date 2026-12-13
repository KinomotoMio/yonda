//! The seams: every place where the core asks something of a platform or a technology.
//!
//! In the code each is marked `/// Seam (kind): …` above the trait, type or function it is.
//! In `docs/architecture.md` each is a row of a table. This keeps the two the same, so that
//! the table can be trusted and a name in it can be searched for and found.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

const KINDS: &[&str] = &["platform", "technology", "strategy", "entry"];
const DOCUMENT: &str = "docs/architecture.md";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("this crate is two directories below the repository's root")
        .to_path_buf()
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

/// A seam as one place states it: what to search for, its kind, and the file it is in.
type Seam = (String, String, String);

/// The word after `keyword` in a line of code: the name being declared.
fn declared(line: &str, keyword: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix(keyword)?;
    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    (!name.is_empty()).then_some(name)
}

/// The type an `impl` block at the left margin is for.
fn implemented(line: &str) -> Option<String> {
    let rest = line.strip_prefix("impl")?;
    let rest = rest.rsplit_once(" for ").map_or(rest, |(_, after)| after);
    let rest = rest.trim_start_matches(|c: char| c == '<' || c.is_whitespace());
    let rest = match rest.split_once("> ") {
        Some((generics, after)) if !generics.contains(' ') || generics.contains(':') => after,
        _ => rest,
    };
    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    (!name.is_empty()).then_some(name)
}

/// Every seam marked in the core's code, and every public trait there that is not marked.
fn in_the_code() -> (BTreeSet<Seam>, Vec<String>) {
    let (mut seams, mut unmarked) = (BTreeSet::new(), Vec::new());
    let mut files = Vec::new();
    sources(&repository().join("crates/core"), &mut files);
    for path in files
        .iter()
        .filter(|path| path.components().any(|part| part.as_os_str() == "src"))
    {
        let text = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", shown(path)));
        let lines: Vec<&str> = text.lines().collect();
        let mut owner: Option<String> = None;
        for (at, line) in lines.iter().enumerate() {
            if line.starts_with("#[cfg(test)]") || line.starts_with("#[cfg(all(test") {
                break;
            }
            if line.starts_with("impl") {
                owner = implemented(line);
            }
            if line.starts_with("pub trait ") {
                let above = lines[..at]
                    .iter()
                    .rev()
                    .take_while(|above| above.trim_start().starts_with("///") || above.trim_start().starts_with("#["));
                if !above
                    .into_iter()
                    .any(|above| above.trim_start().starts_with("/// Seam ("))
                {
                    unmarked.push(format!("{}:{}: {}", shown(path), at + 1, line.trim_end_matches(" {")));
                }
            }
            let Some(marked) = line.trim_start().strip_prefix("/// Seam (") else {
                continue;
            };
            let kind = marked.split(')').next().unwrap_or_default().to_string();
            // What the mark is on: the first line below it that is neither documentation
            // nor an attribute.
            let item = lines[at + 1..]
                .iter()
                .find(|below| !below.trim_start().starts_with("///") && !below.trim_start().starts_with("#["))
                .copied()
                .unwrap_or_default();
            let name = declared(item, "pub trait ")
                .or_else(|| declared(item, "pub type "))
                .or_else(|| {
                    let name = declared(item, "pub fn ")?;
                    // A function inside an `impl` block is searched for with its type.
                    match (&owner, item.starts_with(' ')) {
                        (Some(owner), true) => Some(format!("{owner}::{name}")),
                        _ => Some(name),
                    }
                })
                .unwrap_or_else(|| panic!("{}:{}: a seam mark on nothing that can be named", shown(path), at + 1));
            seams.insert((name, kind, shown(path)));
        }
    }
    (seams, unmarked)
}

/// The cells of the rows of the table between the two marks in the document.
fn rows_of_the_table() -> Vec<Vec<String>> {
    let path = repository().join(DOCUMENT);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{DOCUMENT}: {error}"));
    let table = text
        .split_once("<!-- seams:begin -->")
        .and_then(|(_, after)| after.split_once("<!-- seams:end -->"))
        .map(|(table, _)| table)
        .unwrap_or_else(|| panic!("{DOCUMENT} has no table between `<!-- seams:begin -->` and `<!-- seams:end -->`"));
    table
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            line.trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_string())
                .collect()
        })
        .collect()
}

/// What is written between backticks in a cell, in order.
fn quoted(cell: &str) -> Vec<&str> {
    cell.split('`').skip(1).step_by(2).collect()
}

#[test]
fn every_public_trait_of_the_core_says_what_kind_of_seam_it_is() {
    let (seams, unmarked) = in_the_code();
    assert!(
        unmarked.is_empty(),
        "\nA public trait in the core is something the core asks of a platform, a technology or a strategy. \
         Say which, in its documentation: `/// Seam (platform): …` (or technology, strategy, entry), and add \
         its row to the table in {DOCUMENT}.\n\n  {}\n",
        unmarked.join("\n  ")
    );
    let unknown: Vec<_> = seams
        .iter()
        .filter(|(_, kind, _)| !KINDS.contains(&kind.as_str()))
        .collect();
    assert!(unknown.is_empty(), "\nA seam is one of {KINDS:?}:\n\n  {unknown:?}\n");
}

#[test]
fn the_table_of_seams_is_the_seams_in_the_code() {
    let (code, _) = in_the_code();
    let table: BTreeSet<Seam> = rows_of_the_table()
        .iter()
        .map(|cells| {
            let name = quoted(&cells[0]).first().copied().unwrap_or_default().to_string();
            let file = quoted(&cells[2]).first().copied().unwrap_or_default().to_string();
            (name, cells[1].clone(), file)
        })
        .collect();
    let mut found = String::new();
    for (name, kind, file) in code.difference(&table) {
        let _ = writeln!(
            found,
            "  marked in the code, not in the table: `{name}` ({kind}) in {file}"
        );
    }
    for (name, kind, file) in table.difference(&code) {
        let _ = writeln!(
            found,
            "  in the table, not marked in the code: `{name}` ({kind}) in {file}"
        );
    }
    assert!(
        found.is_empty(),
        "\nThe table of seams in {DOCUMENT} and the `/// Seam (kind):` marks in crates/core must name the \
         same things, of the same kind, in the same files. Correct whichever is wrong, in the same commit \
         as the change.\n\n{found}"
    );
}

#[test]
fn what_the_table_says_answers_a_seam_is_where_it_says() {
    let mut found = String::new();
    for cells in rows_of_the_table() {
        // In the last cell, names are followed by the file they are in.
        let mut names = Vec::new();
        for token in quoted(cells.last().map(String::as_str).unwrap_or_default()) {
            if !token.contains('/') {
                names.push(token);
                continue;
            }
            match std::fs::read_to_string(repository().join(token)) {
                Err(_) => {
                    let _ = writeln!(found, "  {}: there is no file {token}", cells[0]);
                }
                Ok(text) => {
                    for name in names.iter().filter(|name| !text.contains(**name)) {
                        let _ = writeln!(found, "  {}: `{name}` is not in {token}", cells[0]);
                    }
                }
            }
            names.clear();
        }
    }
    assert!(
        found.is_empty(),
        "\nThe last column of the table of seams in {DOCUMENT} names what answers each seam and the file it \
         is in. Something moved or was renamed:\n\n{found}"
    );
}

#[test]
fn the_check_reads_the_code_as_meant() {
    assert_eq!(implemented("impl MirrorPolicy {").as_deref(), Some("MirrorPolicy"));
    assert_eq!(implemented("impl<T: Send> Wrapper<T> {").as_deref(), Some("Wrapper"));
    assert_eq!(implemented("impl Pacer for Steps {").as_deref(), Some("Steps"));
    assert_eq!(
        declared("pub trait PortSource {", "pub trait ").as_deref(),
        Some("PortSource")
    );
    assert_eq!(declared("    pub fn over(", "pub fn ").as_deref(), Some("over"));

    let (code, _) = in_the_code();
    for expected in ["PortSource", "WindowClient::over", "serve", "Connector"] {
        assert!(
            code.iter().any(|(name, _, _)| name == expected),
            "the seam `{expected}` was not found in the code, so the check is not reading it properly: {code:?}"
        );
    }
}
