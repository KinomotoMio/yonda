use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// What is at a path, as far as finding a repository needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Nothing,
    Directory,
    /// A file, and what it says.
    Text(String),
}

/// The project a process was started in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// What to call it: the repository's directory, with the branch after it in a linked
    /// worktree, because several of those are the same repository.
    pub name: String,
    /// It is a linked git worktree: a second checkout somebody made to work in. Coding
    /// agents make them, often under a dot-directory.
    pub worktree: bool,
}

/// Maps a process working directory to the project it belongs to: the nearest directory
/// that is the root of a repository, or the directory itself when there is none.
///
/// A dev server started from a shell or by a coding agent has its working directory inside a
/// project; apps launched by the system have `/`.
///
/// What is on the disk is asked of the platform, which is the one that can look.
pub struct ProjectResolver {
    cache: HashMap<String, Option<Found>>,
    look: Box<dyn Fn(&Path) -> Entry + Send>,
}

/// What does not change about a directory while a server runs in it. The branch can.
struct Found {
    name: String,
    worktree: Option<Worktree>,
}

struct Worktree {
    /// Where git keeps what it knows of this worktree alone.
    git: PathBuf,
    /// What tells it apart when it is on no branch, as those Codex makes are: the first
    /// directory up from it that is not called what the repository is.
    directory: String,
}

impl ProjectResolver {
    /// Seam (entry): a platform says what is at a path: nothing, a directory, or a file and its text.
    pub fn new(look: impl Fn(&Path) -> Entry + Send + 'static) -> Self {
        ProjectResolver {
            cache: HashMap::new(),
            look: Box::new(look),
        }
    }

    pub fn project(&mut self, cwd: &str) -> Option<Project> {
        if !self.cache.contains_key(cwd) {
            self.cache.insert(cwd.to_string(), find(cwd, &self.look));
        }
        let found = self.cache.get(cwd)?.as_ref()?;
        let Some(worktree) = &found.worktree else {
            return Some(Project {
                name: found.name.clone(),
                worktree: false,
            });
        };
        let checked_out =
            branch(&(self.look)(&worktree.git.join("HEAD"))).unwrap_or_else(|| worktree.directory.clone());
        Some(Project {
            name: format!("{} · {checked_out}", found.name),
            worktree: true,
        })
    }
}

fn find(cwd: &str, look: &dyn Fn(&Path) -> Entry) -> Option<Found> {
    let start = Path::new(cwd);
    for directory in start.ancestors().take_while(|directory| directory.parent().is_some()) {
        let linked = match look(&directory.join(".git")) {
            Entry::Nothing => continue,
            Entry::Directory => None,
            Entry::Text(text) => linked_worktree(directory, &text),
        };
        return Some(match linked {
            Some((name, worktree)) => Found {
                name,
                worktree: Some(worktree),
            },
            None => Found {
                name: last(directory)?,
                worktree: None,
            },
        });
    }
    Some(Found {
        name: last(start)?,
        worktree: None,
    })
}

/// The repository a linked worktree belongs to, from the file that stands in for its `.git`:
/// `gitdir: <repository>/.git/worktrees/<name>`. A submodule has such a file too, which
/// points elsewhere, and is a project of its own.
fn linked_worktree(directory: &Path, text: &str) -> Option<(String, Worktree)> {
    let git = tidy(&directory.join(text.trim().strip_prefix("gitdir:")?.trim()));
    let worktrees = git.parent().filter(|parent| parent.ends_with("worktrees"))?;
    let repository = worktrees.parent()?;
    let name = match last(repository)?.as_str() {
        ".git" => last(repository.parent()?)?,
        bare => bare.strip_suffix(".git").unwrap_or(bare).to_string(),
    };
    let directory = directory
        .ancestors()
        .filter_map(last)
        .find(|directory| *directory != name)?;
    Some((name, Worktree { git, directory }))
}

fn branch(head: &Entry) -> Option<String> {
    let Entry::Text(text) = head else { return None };
    Some(text.trim().strip_prefix("ref: refs/heads/")?.to_string())
}

fn last(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

/// The path with each `..` taken back: git may write the way to a worktree as a relative one.
fn tidy(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                tidy.pop();
            }
            Component::CurDir => {}
            other => tidy.push(other),
        }
    }
    tidy
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A disk with these files on it. A path ending in `/` is a directory.
    fn resolver(files: &[(&str, &str)]) -> ProjectResolver {
        let files: Vec<(PathBuf, Entry)> = files
            .iter()
            .map(|(path, text)| match path.strip_suffix('/') {
                Some(directory) => (PathBuf::from(directory), Entry::Directory),
                None => (PathBuf::from(path), Entry::Text(text.to_string())),
            })
            .collect();
        ProjectResolver::new(move |path| {
            let found = files.iter().find(|(at, _)| at == path);
            found.map_or(Entry::Nothing, |(_, entry)| entry.clone())
        })
    }

    fn project(name: &str, worktree: bool) -> Option<Project> {
        Some(Project {
            name: name.to_string(),
            worktree,
        })
    }

    #[test]
    fn uses_the_repository_root() {
        let mut resolver = resolver(&[("/work/my-app/.git/", "")]);
        assert_eq!(resolver.project("/work/my-app/packages/web"), project("my-app", false));
        assert_eq!(resolver.project("/work/my-app"), project("my-app", false));
    }

    #[test]
    fn falls_back_to_the_directory_name() {
        assert_eq!(resolver(&[]).project("/work/scratch"), project("scratch", false));
    }

    #[test]
    fn root_directory_is_not_a_project() {
        assert_eq!(resolver(&[]).project("/"), None);
        assert_eq!(resolver(&[]).project(""), None);
    }

    #[test]
    fn a_worktree_is_named_after_its_repository_and_branch() {
        let mut resolver = resolver(&[
            ("/work/shop/.git/", ""),
            (
                "/work/shop/.claude/worktrees/brave-fox/.git",
                "gitdir: /work/shop/.git/worktrees/brave-fox\n",
            ),
            (
                "/work/shop/.git/worktrees/brave-fox/HEAD",
                "ref: refs/heads/agent/new-sidebar\n",
            ),
            // Written as a relative path, and on no branch.
            (
                "/home/.codex/worktrees/1f/shop/.git",
                "gitdir: ../../../../../work/shop/.git/worktrees/shop3",
            ),
            ("/work/shop/.git/worktrees/shop3/HEAD", "9d56dba0c3\n"),
            // Of a repository that has no checkout of its own.
            ("/work/api-main/.git", "gitdir: /work/api.git/worktrees/api-main"),
            ("/work/api.git/worktrees/api-main/HEAD", "ref: refs/heads/main\n"),
        ]);
        assert_eq!(
            resolver.project("/work/shop/.claude/worktrees/brave-fox/web"),
            project("shop · agent/new-sidebar", true)
        );
        assert_eq!(
            resolver.project("/home/.codex/worktrees/1f/shop"),
            project("shop · 1f", true)
        );
        assert_eq!(resolver.project("/work/api-main"), project("api · main", true));
    }

    #[test]
    fn a_submodule_is_a_project_of_its_own() {
        let mut resolver = resolver(&[("/work/shop/theme/.git", "gitdir: ../.git/modules/theme")]);
        assert_eq!(resolver.project("/work/shop/theme"), project("theme", false));
    }

    #[test]
    fn a_worktree_that_changes_branch_changes_its_name() {
        let on = Arc::new(Mutex::new("one"));
        let now = Arc::clone(&on);
        let mut resolver = ProjectResolver::new(move |path| match path.to_str() {
            Some("/work/w/.git") => Entry::Text("gitdir: /work/shop/.git/worktrees/w".to_string()),
            Some("/work/shop/.git/worktrees/w/HEAD") => Entry::Text(format!("ref: refs/heads/{}", now.lock().unwrap())),
            _ => Entry::Nothing,
        });
        assert_eq!(resolver.project("/work/w"), project("shop · one", true));
        *on.lock().unwrap() = "two";
        assert_eq!(resolver.project("/work/w"), project("shop · two", true));
    }

    #[test]
    fn the_platform_is_asked_once_for_each_directory() {
        let asked = Arc::new(Mutex::new(0));
        let counting = Arc::clone(&asked);
        let mut resolver = ProjectResolver::new(move |_| {
            *counting.lock().unwrap() += 1;
            Entry::Nothing
        });
        resolver.project("/work/scratch");
        let first = *asked.lock().unwrap();
        resolver.project("/work/scratch");
        assert_eq!(*asked.lock().unwrap(), first);
    }
}
