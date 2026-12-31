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
use std::collections::HashMap;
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
///
/// A line feed always ends the path (lines are split on it), so a path
/// can never contain one. A carriage return or any other control
/// character left inside the path after trimming means the file isn't a
/// real pointer, so it gives None too, rather than a folder name that
/// could break the display.
pub(crate) fn main_repo_from_git_file(text: &str) -> Option<String> {
    let gitdir = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    if gitdir.contains(char::is_control) {
        return None;
    }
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
///
/// The lookups (each session's top level, each process id's session, each
/// folder's group) are built once up front, so this takes time in line
/// with the number of sessions rather than its square.
pub fn group(sessions: &[Session]) -> Vec<Group<'_>> {
    let tree = crate::helpers::Tree::new(sessions);
    // The first session with each process id (there's only ever one on a
    // real machine; the first is kept so the answer never changes).
    let mut by_pid: HashMap<u32, &Session> = HashMap::new();
    for s in sessions {
        by_pid.entry(s.pid).or_insert(s);
    }
    let mut groups: Vec<Group> = Vec::new();
    // Where each project folder's group is in `groups`.
    let mut slot: HashMap<&str, usize> = HashMap::new();
    for s in sessions {
        let home = by_pid.get(&tree.top_level(s.pid)).copied().unwrap_or(s);
        match slot.get(home.project_dir.as_str()) {
            Some(&i) => groups[i].sessions.push(s),
            None => {
                slot.insert(&home.project_dir, groups.len());
                groups.push(Group {
                    name: &home.project,
                    dir: &home.project_dir,
                    sessions: vec![s],
                });
            }
        }
    }
    groups
}

/// The `--folder` option: keep only sessions working in one folder or a
/// folder inside it ("what's running in this repository?").
///
/// The same folder can be written more than one way. On macOS the temp
/// folder /var/... is really /private/var/..., and the system reports a
/// program's folder in that real form; on Windows the real form starts
/// with `\\?\`. So the folder is kept both as given (made absolute) and
/// in its real form, and a session matches if its folder, as reported or
/// in its real form, is inside either one.
pub struct Within {
    dirs: Vec<std::path::PathBuf>,
}

impl Within {
    /// For the folder `dir`. An error if it isn't a folder that exists, so
    /// a typo gets a message rather than an empty table.
    pub fn new(dir: &Path) -> Result<Within, String> {
        let real = std::fs::canonicalize(dir)
            .map_err(|e| format!("can't use folder '{}': {e}", dir.display()))?;
        if !real.is_dir() {
            return Err(format!("'{}' isn't a folder", dir.display()));
        }
        let mut dirs = vec![plain_form(&real)];
        if let Ok(abs) = std::path::absolute(dir) {
            if !dirs.contains(&abs) {
                dirs.push(abs);
            }
        }
        Ok(Within { dirs })
    }

    /// Is a session working in `cwd` inside the folder? Whole folder names
    /// are compared, so /code/app doesn't match /code/apple. A session
    /// whose folder is unknown (empty) never matches.
    pub fn contains(&self, cwd: &str) -> bool {
        if cwd.is_empty() {
            return false;
        }
        let given = Path::new(cwd);
        if self.dirs.iter().any(|d| given.starts_with(d)) {
            return true;
        }
        // Only look the folder up on disk when the quick check fails.
        std::fs::canonicalize(given)
            .map(|real| plain_form(&real))
            .is_ok_and(|real| self.dirs.iter().any(|d| real.starts_with(d)))
    }
}

/// A real (canonical) Windows path without its `\\?\` prefix, which the
/// system's own folder reports never have: `\\?\C:\code` is `C:\code`,
/// `\\?\UNC\server\share` is `\\server\share`. Other paths unchanged.
fn plain_form(p: &Path) -> std::path::PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}").into();
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return rest.into();
    }
    p.to_path_buf()
}

#[cfg(test)]
mod tests {
    #[test]
    fn within_matches_the_folder_and_inside_it_only() {
        let base = std::env::temp_dir().join(format!("flockbar-within-{}", std::process::id()));
        let work = base.join("work");
        let deeper = work.join("src").join("parts");
        let sibling = base.join("workshop");
        std::fs::create_dir_all(&deeper).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        let w = Within::new(&work).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        assert!(w.contains(&s(&work)));
        assert!(w.contains(&s(&deeper)));
        // Its real form too (on macOS, /private/var/... for /var/...).
        assert!(w.contains(&s(&std::fs::canonicalize(&deeper).unwrap())));
        assert!(
            !w.contains(&s(&sibling)),
            "a folder whose name only starts the same"
        );
        assert!(!w.contains(&s(&base)));
        assert!(!w.contains(""));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn within_refuses_a_missing_folder() {
        let missing = std::env::temp_dir().join("flockbar-within-no-such-folder-x9");
        assert!(Within::new(&missing).is_err());
    }

    #[test]
    fn plain_form_drops_the_windows_long_path_prefix() {
        assert_eq!(plain_form(Path::new(r"\\?\C:\code")), Path::new(r"C:\code"));
        assert_eq!(
            plain_form(Path::new(r"\\?\UNC\server\share")),
            Path::new(r"\\server\share")
        );
        assert_eq!(plain_form(Path::new("/code/app")), Path::new("/code/app"));
    }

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

    /// Found by fuzzing: a carriage return (or other control character)
    /// inside the path came through, because only line feeds split lines.
    /// A path like that can't be a real one, so the file is ignored, the
    /// same as a pointer file whose path runs over two lines.
    #[test]
    fn worktree_path_with_a_control_character_is_ignored() {
        let crash = "gitdir: C:\\\r\0ot\\a.gftr:: \\/Cworktrees\x0ffipp\\.git\\worktrees\\x\r";
        assert_eq!(main_repo_from_git_file(crash), None);
        assert_eq!(
            main_repo_from_git_file("gitdir: /code/my\rapp/.git/worktrees/x"),
            None
        );
        assert_eq!(
            main_repo_from_git_file("gitdir: /code/my\u{1b}app/.git/worktrees/x"),
            None
        );
        // Windows line endings, and spaces around the path, are still fine.
        assert_eq!(
            main_repo_from_git_file("gitdir: C:\\code\\app\\.git\\worktrees\\x \r\n"),
            Some("C:\\code\\app".into())
        );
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

    /// The way grouping used to work, before its lookups were built once:
    /// kept here so the faster version can be checked against it.
    fn group_before(sessions: &[Session]) -> Vec<Group<'_>> {
        let mut groups: Vec<Group> = Vec::new();
        for s in sessions {
            let top = top_level_before(sessions, s.pid);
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

    /// helpers::top_level as it used to be (a fresh table every call).
    fn top_level_before(sessions: &[Session], pid: u32) -> u32 {
        let parent: std::collections::HashMap<u32, Option<u32>> =
            sessions.iter().map(|s| (s.pid, s.parent_pid)).collect();
        let mut cur = pid;
        for _ in 0..sessions.len() {
            match parent.get(&cur).copied().flatten() {
                Some(p) if parent.contains_key(&p) && p != cur => cur = p,
                _ => break,
            }
        }
        cur
    }

    /// Random session lists. Process ids come from a small range, so the
    /// lists have helpers, helpers of helpers, parents that are missing,
    /// sessions that name themselves as parent, loops of parents and even
    /// repeated ids: every odd case the old and new code must agree on.
    fn sessions() -> impl Strategy<Value = Vec<Session>> {
        prop::collection::vec((0u32..12, prop::option::of(0u32..12), 0usize..3), 0..16).prop_map(
            |rows| {
                rows.into_iter()
                    .map(|(pid, parent, dir)| {
                        let dir = ["", "/a", "/b"][dir];
                        Session {
                            project: name(dir),
                            project_dir: dir.to_string(),
                            ..crate::helpers::tests::session(pid, parent)
                        }
                    })
                    .collect()
            },
        )
    }

    proptest! {
        /// Grouping gives exactly what it gave before: the same projects in
        /// the same order, holding the very same sessions in the same order.
        #[test]
        fn group_matches_the_old_way(list in sessions()) {
            let new = group(&list);
            let old = group_before(&list);
            prop_assert_eq!(new.len(), old.len());
            for (n, o) in new.iter().zip(&old) {
                prop_assert_eq!(n.name, o.name);
                prop_assert_eq!(n.dir, o.dir);
                prop_assert_eq!(n.sessions.len(), o.sessions.len());
                for (a, b) in n.sessions.iter().zip(&o.sessions) {
                    prop_assert!(std::ptr::eq(*a, *b));
                }
            }
        }

        /// Every process id's top level (including ids not in the list)
        /// is the same through a Tree, the free function and the old way.
        #[test]
        fn top_level_matches_the_old_way(list in sessions()) {
            let tree = crate::helpers::Tree::new(&list);
            for pid in 0..14 {
                let old = top_level_before(&list, pid);
                prop_assert_eq!(tree.top_level(pid), old);
                prop_assert_eq!(crate::helpers::top_level(&list, pid), old);
            }
        }
    }
}
