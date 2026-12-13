use std::collections::HashMap;
use std::path::Path;

/// Maps a process working directory to the project it belongs to: the nearest directory
/// that is the root of a repository, or the directory itself when there is none.
///
/// A dev server started from a shell or by a coding agent has its working directory inside a
/// project; apps launched by the system have `/`.
///
/// Whether a directory is a repository's root is asked of the platform, which is the one
/// that can look.
pub struct ProjectResolver {
    cache: HashMap<String, Option<String>>,
    is_root: Box<dyn Fn(&Path) -> bool + Send>,
}

impl ProjectResolver {
    /// Seam (entry): a platform says whether a directory is the root of a repository.
    pub fn new(is_root: impl Fn(&Path) -> bool + Send + 'static) -> Self {
        ProjectResolver {
            cache: HashMap::new(),
            is_root: Box::new(is_root),
        }
    }

    pub fn project_name(&mut self, cwd: &str) -> Option<String> {
        if let Some(hit) = self.cache.get(cwd) {
            return hit.clone();
        }
        let name = resolve(cwd, &self.is_root);
        self.cache.insert(cwd.to_string(), name.clone());
        name
    }
}

fn resolve(cwd: &str, is_root: &dyn Fn(&Path) -> bool) -> Option<String> {
    let start = Path::new(cwd);
    let name = |directory: &Path| directory.file_name().map(|name| name.to_string_lossy().into_owned());
    start
        .ancestors()
        .take_while(|directory| directory.parent().is_some())
        .find(|directory| is_root(directory))
        .and_then(name)
        .or_else(|| name(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Knows of one repository, at `/work/my-app`.
    fn resolver() -> ProjectResolver {
        ProjectResolver::new(|directory| directory == Path::new("/work/my-app"))
    }

    #[test]
    fn uses_the_repository_root() {
        assert_eq!(
            resolver().project_name("/work/my-app/packages/web"),
            Some("my-app".to_string())
        );
        assert_eq!(resolver().project_name("/work/my-app"), Some("my-app".to_string()));
    }

    #[test]
    fn falls_back_to_the_directory_name() {
        assert_eq!(resolver().project_name("/work/scratch"), Some("scratch".to_string()));
    }

    #[test]
    fn root_directory_is_not_a_project() {
        assert_eq!(resolver().project_name("/"), None);
        assert_eq!(resolver().project_name(""), None);
    }

    #[test]
    fn the_platform_is_asked_once_for_each_directory() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let asked = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&asked);
        let mut resolver = ProjectResolver::new(move |_| {
            counting.fetch_add(1, Ordering::SeqCst);
            false
        });
        resolver.project_name("/work/scratch");
        let first = asked.load(Ordering::SeqCst);
        resolver.project_name("/work/scratch");
        assert_eq!(asked.load(Ordering::SeqCst), first);
    }
}
