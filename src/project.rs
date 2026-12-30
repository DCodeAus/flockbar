//! Working out which project each session belongs to, so sessions can be
//! grouped ("3 sessions in flockbar, 1 in my-website").
//!
//! A session's project is the git repository its folder is in: starting at
//! the session's folder, we look for a `.git` entry there or in any folder
//! above it. The first folder that has one is the project. `.git` is
//! usually a folder, but in a git "worktree" (a second checkout of the same
//! repository) or a submodule it's a small file instead, so either counts.
//! A worktree's `.git` file points back at the main repository
//! ("gitdir: /code/my-app/.git/worktrees/fix-x"), and it's grouped with that
//! repository: they're the same project. A submodule is a separate
//! repository, so it stays its own project. We only read files; git itself
//! isn't run.
//!
//! A folder that isn't inside a git repository is its own project.
//! The project's display name is its folder's name, e.g. "flockbar".

use crate::Session;
use std::path::Path;

/// The project folder for a session working in `cwd`: the nearest folder
/// at or above it that contains `.git`, or `cwd` itself if none does.
/// An empty `cwd` (folder unknown) gives an empty answer.
pub fn root(cwd: &str) -> String {
    if cwd.is_empty() {
        return String::new();
    }
    let start = Path::new(cwd);
    let found = start.ancestors().find(|dir| dir.join(".git").exists());
    if let Some(main) = found.and_then(|dir| worktree_main_repo(&dir.join(".git"))) {
        return main;
    }
    without_trailing_slash(&found.unwrap_or(start).to_string_lossy())
}

/// "C:\code\app\" -> "C:\code\app". Windows reports a program's folder
/// with a slash on the end, and the first folder `ancestors()` gives keeps
/// it, so without this a session at the top of a repository and one in a
/// subfolder would be put in two groups. The top of a disk ("/", "C:\")
/// keeps its slash.
fn without_trailing_slash(dir: &str) -> String {
    let trimmed = dir.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        dir.to_string()
    } else {
        trimmed.to_string()
    }
}

/// If `.git` is a worktree's pointer file, the main repository's folder.
/// The file holds "gitdir: <main repo>/.git/worktrees/<name>"; everything
/// before "/.git/worktrees/" is the main repository. Anything else (a real
/// `.git` folder, a submodule's "…/.git/modules/…") gives None.
fn worktree_main_repo(dot_git: &Path) -> Option<String> {
    if !dot_git.is_file() {
        return None;
    }
    main_repo_from_git_file(&std::fs::read_to_string(dot_git).ok()?)
}

/// The main repository's folder from the text of a worktree's `.git`
/// file, or None if the text isn't a worktree pointer.
pub(crate) fn main_repo_from_git_file(text: &str) -> Option<String> {
    let gitdir = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let normal = gitdir.replace('\\', "/");
    let cut = normal.find("/.git/worktrees/")?;
    Some(gitdir[..cut].to_string())
}

/// The short name shown for a project folder: its last part
/// ("/Users/sam/code/flockbar" -> "flockbar"). The whole path when there
/// is no last part (e.g. "/"), and "unknown folder" when it's empty.
pub fn name(root: &str) -> String {
    if root.is_empty() {
        return "unknown folder".into();
    }
    Path::new(root)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string())
}

/// One project and the sessions in it.
pub struct Group<'a> {
    /// The project's name, e.g. "flockbar".
    pub name: &'a str,
    /// The project's folder.
    pub dir: &'a str,
    /// Its sessions, in the order they were given.
    pub sessions: Vec<&'a Session>,
}

/// Sort sessions into projects. Projects come in the order their first
/// session appears (so with the usual newest-first list, the project with
/// the newest session comes first), and sessions keep their order inside
/// each project. Projects are told apart by folder, so two different
/// repositories that happen to share a name stay separate.
///
/// A helper agent (see helpers.rs) goes in its parent's project, even if
/// it's working in another folder, so it stays right under its parent.
pub fn group(sessions: &[Session]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group> = Vec::new();
    for s in sessions {
        let top = crate::helpers::top_level(sessions, s.pid);
        let home = sessions.iter().find(|x| x.pid == top).unwrap_or(s);
        match groups.iter_mut().find(|g| g.dir == home.project_dir) {
            Some(g) => g.sessions.push(s),
            None => groups.push(Group {
                name: &home.project,
                dir: &home.project_dir,
                sessions: vec![s],
            }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A fresh, empty folder for one test, removed when the test ends.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!(
                "flockbar-project-test-{label}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn finds_repository_with_git_folder() {
        let t = TempDir::new("dir");
        let repo = t.0.join("my-app");
        let deep = repo.join("src").join("parts");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(&deep).unwrap();
        assert_eq!(root(&s(&deep)), s(&repo));
        assert_eq!(root(&s(&repo)), s(&repo));
        assert_eq!(name(&root(&s(&deep))), "my-app");
    }

    #[test]
    fn trailing_slash_is_the_same_project() {
        // Windows reports a process's folder with a slash on the end
        // ("C:\code\app\"); it must still group with "C:\code\app\src".
        let t = TempDir::new("slash");
        let repo = t.0.join("my-app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(root(&format!("{}{sep}", s(&repo))), s(&repo));
        assert_eq!(root(&s(&repo.join("src"))), s(&repo));
        // A folder outside any repository is trimmed the same way, but the
        // top of the disk stays as it is.
        assert_eq!(root("/"), "/");
    }

    #[test]
    fn worktree_counts_as_its_main_repository() {
        let t = TempDir::new("file");
        let wt = t.0.join("my-app-wt");
        fs::create_dir_all(wt.join("docs")).unwrap();
        fs::write(wt.join(".git"), "gitdir: /code/my-app/.git/worktrees/x\n").unwrap();
        assert_eq!(root(&s(&wt.join("docs"))), "/code/my-app");
    }

    #[test]
    fn submodule_stays_its_own_project() {
        let t = TempDir::new("submodule");
        let sub = t.0.join("vendor-lib");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join(".git"), "gitdir: ../.git/modules/vendor-lib\n").unwrap();
        assert_eq!(root(&s(&sub)), s(&sub));
    }

    #[test]
    fn folder_outside_a_repository_is_its_own_project() {
        let t = TempDir::new("none");
        let plain = t.0.join("notes");
        fs::create_dir_all(&plain).unwrap();
        // Unless the temp folder itself sits in a repository, the answer is
        // the folder we started in.
        if !t.0.ancestors().any(|d| d.join(".git").exists()) {
            assert_eq!(root(&s(&plain)), s(&plain));
        }
        assert_eq!(name(&s(&plain)), "notes");
    }

    #[test]
    fn unknown_and_root_folders() {
        assert_eq!(root(""), "");
        assert_eq!(name(""), "unknown folder");
        assert_eq!(name("/"), "/");
    }
}

/// Property tests: proptest makes up hundreds of inputs and checks rules
/// that must hold for all of them. A `.git` file can hold anything (it's
/// in someone's project folder), so reading it must never crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;
    use std::fs;

    /// A folder name: no slashes, and not "." or "..".
    const PART: &str = "[A-Za-z0-9_][A-Za-z0-9 ._-]{0,10}";

    proptest! {
        #[test]
        fn name_never_panics(root in any::<String>()) {
            let _ = name(&root);
        }

        #[test]
        fn name_is_the_last_folder(parts in prop::collection::vec(PART, 1..5)) {
            let path = format!("/{}", parts.join("/"));
            prop_assert_eq!(&name(&path), parts.last().unwrap());
        }

        /// Any text after a real folder (so on Windows it can never turn
        /// into a slow network path like "\\server\share").
        #[test]
        fn root_never_panics(rest in any::<String>()) {
            let cwd = format!("{}/{rest}", std::env::temp_dir().display());
            let _ = root(&cwd);
            let _ = root(&rest.replace(['/', '\\'], "_"));
        }
    }

    proptest! {
        // Each case writes a file, so fewer cases.
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever a `.git` file holds, reading it never panics.
        #[test]
        fn any_dot_git_file_is_safe(text in any::<String>()) {
            let dir = std::env::temp_dir().join(format!("flockbar-gitfile-any-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let dot_git = dir.join(".git");
            fs::write(&dot_git, &text).unwrap();
            let _ = worktree_main_repo(&dot_git);
            let _ = fs::remove_dir_all(&dir);
        }

        /// A worktree's pointer file leads back to its main repository,
        /// written with either kind of slash.
        #[test]
        fn worktree_file_leads_to_main_repo(
            main in prop::collection::vec(PART, 1..4),
            wt in PART,
            windows: bool,
        ) {
            let sep = if windows { "\\" } else { "/" };
            let main = format!("{sep}{}", main.join(sep));
            let dir = std::env::temp_dir().join(format!("flockbar-gitfile-wt-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let dot_git = dir.join(".git");
            fs::write(&dot_git, format!("gitdir: {main}{sep}.git{sep}worktrees{sep}{wt}\n")).unwrap();
            let got = worktree_main_repo(&dot_git);
            let _ = fs::remove_dir_all(&dir);
            prop_assert_eq!(got, Some(main));
        }
    }
}
