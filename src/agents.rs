//! Which AI coding tools we recognise, and how to spot each one in the
//! process list.
//!
//! A tool shows up in one of two ways:
//!   * as its own program, e.g. `claude` or `codex` (native installs), or
//!   * as a script run by node / bun / python, e.g.
//!     `node .../@google/gemini-cli/bundle/gemini.js` or `python .../aider`.
//!
//! The program names, npm package names and script names below come from
//! each tool's published package (checked with `npm view <pkg> bin`).
//! Tools whose name is a common word or another popular program (for
//! example `goose`, also a database tool) are only matched by their package
//! path, or left out, so unrelated programs are never listed.

use crate::procs::Proc;

#[derive(Debug, PartialEq, Eq)]
pub struct Agent {
    /// Short id used in JSON and `--agent`, e.g. "claude".
    pub id: &'static str,
    /// Friendly name for the table and menu, e.g. "Claude Code".
    pub name: &'static str,
    /// Native program names (on Windows, without ".exe").
    programs: &'static [&'static str],
    /// Text that appears in the command line when run from an npm or other
    /// package, e.g. "@openai/codex".
    packages: &'static [&'static str],
    /// Script names run by node/bun/python, e.g. "gemini" for
    /// `node /usr/local/bin/gemini`.
    scripts: &'static [&'static str],
}

pub const AGENTS: &[Agent] = &[
    Agent {
        id: "claude",
        name: "Claude Code",
        programs: &["claude"],
        packages: &["@anthropic-ai/claude-code"],
        scripts: &["claude"],
    },
    Agent {
        id: "codex",
        name: "Codex CLI",
        programs: &["codex"],
        packages: &["@openai/codex"],
        scripts: &["codex"],
    },
    Agent {
        id: "gemini",
        name: "Gemini CLI",
        programs: &[],
        packages: &["@google/gemini-cli"],
        scripts: &["gemini"],
    },
    Agent {
        id: "copilot",
        name: "Copilot CLI",
        programs: &[],
        packages: &["@github/copilot"],
        scripts: &["copilot"],
    },
    Agent {
        id: "cursor",
        name: "Cursor Agent",
        programs: &["cursor-agent"],
        packages: &["cursor-agent"],
        scripts: &["cursor-agent"],
    },
    Agent {
        id: "opencode",
        name: "opencode",
        programs: &["opencode"],
        packages: &["opencode-ai"],
        scripts: &["opencode"],
    },
    Agent {
        id: "aider",
        name: "Aider",
        programs: &[],
        packages: &[],
        scripts: &["aider"],
    },
    Agent {
        // Mistral's coding agent (PyPI: mistral-vibe). It installs the
        // commands `vibe` and `vibe-acp` (the one editors like Zed start),
        // run by Python. "vibe" alone is a common word, so it only counts
        // when Python is running a script by that name.
        id: "vibe",
        name: "Mistral Vibe",
        programs: &[],
        packages: &["mistral_vibe", "mistral-vibe"],
        scripts: &["vibe", "vibe-acp"],
    },
    Agent {
        id: "qwen",
        name: "Qwen Code",
        programs: &[],
        packages: &["@qwen-code/qwen-code"],
        scripts: &["qwen"],
    },
    Agent {
        id: "amp",
        name: "Amp",
        programs: &[],
        packages: &["@sourcegraph/amp", "@ampcode/cli"],
        scripts: &[],
    },
    Agent {
        id: "crush",
        name: "Crush",
        programs: &["crush"],
        packages: &["@charmland/crush"],
        scripts: &[],
    },
];

/// Look an agent up by its id ("claude", "codex", ...).
pub fn by_id(id: &str) -> Option<&'static Agent> {
    AGENTS.iter().find(|a| a.id.eq_ignore_ascii_case(id))
}

/// Which AI tool, if any, is this process?
pub fn identify(p: &Proc) -> Option<&'static Agent> {
    // 1. A native program with the tool's exact name. (Matching is exact
    //    and case-sensitive, so the desktop app "Claude" is not "claude".)
    if let Some(a) = AGENTS
        .iter()
        .find(|a| a.programs.contains(&p.name.as_str()))
    {
        return Some(a);
    }
    // 2. A script run by an interpreter. What it is running decides: first
    //    a package path in the script itself, then the script's name. Only
    //    if neither matches do we look for a package path anywhere in the
    //    command line (for `node --require x .../cli.js` style starts).
    //    So a Codex session given a Claude Code folder as an argument is
    //    still Codex.
    if !is_interpreter(&p.name) {
        return None;
    }
    // Windows paths use "\", npm package names use "/": compare with "/".
    // (Only after the line is split into words: a "\" before a quote is
    // part of Windows' quoting rules, see `words`.)
    let has_package = |text: &str| {
        let text = text.replace('\\', "/");
        AGENTS
            .iter()
            .find(|a| a.packages.iter().any(|pkg| text.contains(pkg)))
    };
    let script = script_path(&p.exe, &p.args);
    if let Some(a) = script.as_deref().and_then(has_package) {
        return Some(a);
    }
    if let Some(name) = script.as_deref().map(stem) {
        if let Some(a) = AGENTS.iter().find(|a| a.scripts.contains(&name)) {
            return Some(a);
        }
    }
    has_package(&p.args)
}

/// Programs that run scripts: node (and bun/deno) for npm tools, python for
/// tools like Aider. Only for these do we look inside the command line.
fn is_interpreter(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("node") || n == "bun" || n == "deno" || n.starts_with("python")
}

/// The script an interpreter is running, as a full path: the first
/// argument after the interpreter that isn't an option.
/// `node --no-warnings /usr/local/bin/gemini -p hi` -> "/usr/local/bin/gemini".
///
/// Paths with spaces are common on Windows ("C:\Program Files\..."). A
/// quoted word counts as one word. If the interpreter's own path has a
/// space and isn't quoted, it's recognised by matching `exe` (the
/// program's full path) at the start, so its second half isn't taken for
/// the script.
fn script_path(exe: &str, args: &str) -> Option<String> {
    let rest = args
        .strip_prefix(exe)
        .filter(|r| !exe.is_empty() && exe.contains(' ') && (r.is_empty() || r.starts_with(' ')));
    let mut words = match rest {
        Some(r) => words(r),
        None => {
            let mut w = words(args);
            if !w.is_empty() {
                w.remove(0);
            }
            w
        }
    };
    let i = words.iter().position(|a| !a.starts_with('-'))?;
    Some(words.swap_remove(i))
}

/// The words of a command line, split at spaces except inside double
/// quotes, with the quotes taken off: `"C:\Program Files\a.js" -p` ->
/// ["C:\Program Files\a.js", "-p"].
///
/// Backslashes follow Windows' rules, the ones `procs::join_args` writes
/// by: backslashes are ordinary characters except just before a `"`,
/// where each pair stands for one backslash and an odd one left over
/// makes the `"` an ordinary character rather than a quote. Paths
/// ("C:\Users\sam") are unaffected, as they have no `"` in them.
pub(crate) fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut in_word) = (false, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut n = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    n += 1;
                }
                in_word = true;
                if chars.peek() == Some(&'"') {
                    word.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        chars.next();
                        word.push('"');
                    }
                } else {
                    word.extend(std::iter::repeat_n('\\', n));
                }
            }
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    out.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(word);
    }
    out
}

/// A script's name without its folders or its ending (".js", ".py" etc.):
/// "/usr/local/lib/codex.js" -> "codex".
fn stem(path: &str) -> &str {
    let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
    [".js", ".mjs", ".cjs", ".ts", ".py", ".exe"]
        .iter()
        .find_map(|ext| base.strip_suffix(ext))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::fake;

    fn id(exe: &str, args: &str) -> Option<&'static str> {
        identify(&fake(2, 1, exe, args)).map(|a| a.id)
    }

    #[test]
    fn native_programs() {
        assert_eq!(id("claude", "claude"), Some("claude"));
        assert_eq!(id("/opt/homebrew/bin/codex", "codex"), Some("codex"));
        assert_eq!(id("opencode", "opencode"), Some("opencode"));
        assert_eq!(id("cursor-agent", "cursor-agent"), Some("cursor"));
        // The desktop app and its helpers are not sessions.
        assert_eq!(
            id("/Applications/Claude.app/Contents/MacOS/Claude", ""),
            None
        );
        assert_eq!(id("zsh", "-zsh"), None);
    }

    #[test]
    fn npm_and_python_scripts() {
        assert_eq!(
            id(
                "node",
                "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js"
            ),
            Some("claude")
        );
        assert_eq!(
            id(
                "node",
                "node /usr/local/lib/node_modules/@openai/codex/bin/codex.js"
            ),
            Some("codex")
        );
        assert_eq!(
            id("node", "node --no-warnings=DEP0040 /usr/local/bin/gemini"),
            Some("gemini")
        );
        assert_eq!(
            id("node", "node /x/node_modules/@github/copilot/npm-loader.js"),
            Some("copilot")
        );
        assert_eq!(
            id(
                "node",
                r"node C:\Users\sam\AppData\Roaming\npm\node_modules\@qwen-code\qwen-code\cli-entry.js"
            ),
            Some("qwen")
        );
        assert_eq!(
            id(
                "node",
                "node /x/node_modules/@qwen-code/qwen-code/cli-entry.js"
            ),
            Some("qwen")
        );
        assert_eq!(
            id("node", "node /x/node_modules/@sourcegraph/amp/dist/main.js"),
            Some("amp")
        );
        assert_eq!(
            id(
                "Python",
                "/usr/bin/python3 /Users/sam/.local/bin/aider --model x"
            ),
            Some("aider")
        );
        assert_eq!(
            id("python3.12", "python3.12 /home/sam/.local/bin/aider"),
            Some("aider")
        );
        assert_eq!(
            id("Python", "/Users/sam/.local/share/uv/tools/mistral-vibe/bin/python /Users/sam/.local/bin/vibe"),
            Some("vibe")
        );
        assert_eq!(
            id("python3", "python3 /usr/local/bin/vibe-acp"),
            Some("vibe")
        );
        // A different program called vibe, not run by Python, doesn't count.
        assert_eq!(id("vibe", "vibe --play"), None);
        assert_eq!(
            id("node", r"node C:\Users\sam\AppData\Roaming\npm\claude"),
            Some("claude")
        );
    }

    #[test]
    fn the_script_being_run_decides() {
        // Codex, given a Claude Code folder as an argument, is still Codex.
        assert_eq!(
            id(
                "node",
                "node /usr/local/lib/node_modules/@openai/codex/bin/codex.js --cd /src/@anthropic-ai/claude-code"
            ),
            Some("codex")
        );
        assert_eq!(
            id(
                "node",
                "node /usr/local/bin/codex exec --add-dir /x/node_modules/@anthropic-ai/claude-code"
            ),
            Some("codex")
        );
        // And the other way round.
        assert_eq!(
            id(
                "node",
                "node /x/node_modules/@anthropic-ai/claude-code/cli.js --add-dir /x/@openai/codex"
            ),
            Some("claude")
        );
        // When the script isn't one we know, a package anywhere still
        // counts (here after an option that takes a value).
        assert_eq!(
            id(
                "node",
                "node --require /x/preload.js /x/node_modules/@openai/codex/dist/main.js"
            ),
            Some("codex")
        );
        assert_eq!(
            id(
                "node",
                "node -r /x/node_modules/@google/gemini-cli/hook.js app.js"
            ),
            Some("gemini")
        );
    }

    /// Windows paths with spaces, quoted (as Flockbar writes Windows
    /// command lines) or not.
    #[test]
    fn windows_paths_with_spaces() {
        let win = |exe: &str, args: &str| identify(&fake(2, 1, exe, args)).map(|a| a.id);
        let node = r"C:\Program Files\nodejs\node.exe";
        assert_eq!(
            win(
                node,
                r#""C:\Program Files\nodejs\node.exe" "C:\Users\Sam Lee\AppData\Roaming\npm\gemini" -p hi"#
            ),
            Some("gemini")
        );
        assert_eq!(
            win(
                node,
                r#""C:\Program Files\nodejs\node.exe" "C:\Users\Sam Lee\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js" --cd "D:\src\@anthropic-ai\claude-code""#
            ),
            Some("codex")
        );
        // Not quoted: the interpreter's own path is recognised by its
        // full path, so "Files\nodejs\node.exe" isn't taken for the script.
        assert_eq!(
            win(
                node,
                r"C:\Program Files\nodejs\node.exe C:\Tools\npm\claude --resume"
            ),
            Some("claude")
        );
        assert_eq!(
            win(
                node,
                r"C:\Program Files\nodejs\node.exe C:\Tools\app\server.js"
            ),
            None
        );
    }

    #[test]
    fn crush_from_its_npm_package() {
        assert_eq!(
            id(
                "node",
                "node /usr/local/lib/node_modules/@charmland/crush/bin/crush.js"
            ),
            Some("crush")
        );
        assert_eq!(
            id(
                "node",
                r"node C:\Users\sam\AppData\Roaming\npm\node_modules\@charmland\crush\run.js"
            ),
            Some("crush")
        );
        // Its own program, too.
        assert_eq!(id("/opt/homebrew/bin/crush", "crush"), Some("crush"));
    }

    #[test]
    fn windows_quoting_rules() {
        assert_eq!(words(r#"a\"b"#), [r#"a"b"#]);
        assert_eq!(words(r#""a\\" b"#), [r"a\", "b"]);
        assert_eq!(words(r#""say \"hi\"" x"#), [r#"say "hi""#, "x"]);
        assert_eq!(words(r"C:\Users\sam\x.js"), [r"C:\Users\sam\x.js"]);
        assert_eq!(words(r"a\\b"), [r"a\\b"]);
    }

    #[test]
    fn script_paths_and_words() {
        assert_eq!(
            words(r#"node "C:/Program Files/a.js" -p "two words" x"#),
            ["node", "C:/Program Files/a.js", "-p", "two words", "x"]
        );
        assert_eq!(words(r#"a "" b"#), ["a", "", "b"]);
        assert!(words("   ").is_empty());
        assert_eq!(
            script_path("node", "node --no-warnings /usr/local/bin/gemini -p hi").as_deref(),
            Some("/usr/local/bin/gemini")
        );
        assert_eq!(
            script_path(
                "C:/Program Files/nodejs/node.exe",
                "C:/Program Files/nodejs/node.exe C:/x/cli.js"
            )
            .as_deref(),
            Some("C:/x/cli.js")
        );
        assert_eq!(script_path("node", "node --version"), None);
        assert_eq!(stem("C:/x/codex.js"), "codex");
        assert_eq!(stem("aider"), "aider");
    }

    #[test]
    fn ordinary_programs_are_ignored() {
        assert_eq!(id("node", "node server.js"), None);
        assert_eq!(id("node", "node /srv/app/index.js --port 3000"), None);
        assert_eq!(id("python3", "python3 manage.py runserver"), None);
        // A script named like a tool but not run by an interpreter.
        assert_eq!(id("bash", "bash /usr/local/bin/gemini"), None);
        // "amp" alone is too common a word to match.
        assert_eq!(id("node", "node /usr/local/bin/amp"), None);
    }

    #[test]
    fn lookups() {
        assert_eq!(by_id("Codex").map(|a| a.name), Some("Codex CLI"));
        assert!(by_id("nope").is_none());
    }
}

/// Property tests: proptest makes up hundreds of processes (random names
/// and command lines, and well-formed ones for each tool) and checks that
/// recognising them never panics, and that every tool is found by each
/// way it can show up.
#[cfg(test)]
mod props {
    use super::*;
    use crate::procs::fake;
    use proptest::prelude::*;

    /// Any one tool from the AGENTS table.
    fn any_agent() -> impl Strategy<Value = &'static Agent> {
        (0..AGENTS.len()).prop_map(|i| &AGENTS[i])
    }

    proptest! {
        #[test]
        fn identify_never_panics(name in any::<String>(), args in any::<String>()) {
            let mut p = fake(2, 1, "x", &args);
            p.name = name;
            let _ = identify(&p);
            let _ = script_path("x", &args);
            let _ = words(&args);
        }

        /// A tool's own program is found by its name, wherever it lives.
        #[test]
        fn native_programs_are_found(a in any_agent(), folder in "(/[a-z]{1,6}){0,3}", args in "[a-z -]{0,20}") {
            for prog in a.programs {
                let found = identify(&fake(2, 1, &format!("{folder}/{prog}"), &format!("{prog} {args}")));
                prop_assert_eq!(found.map(|f| f.id), Some(a.id));
            }
        }

        /// A tool run from its npm or Python package is found by the package
        /// path, under any interpreter and in any install folder.
        #[test]
        fn packages_are_found(
            a in any_agent(),
            interp in prop_oneof![Just("node"), Just("bun"), Just("python3"), Just("node22")],
            folder in "(/[a-z_]{1,8}){0,3}",
            windows: bool,
        ) {
            for pkg in a.packages {
                let mut path = format!("{folder}/node_modules/{pkg}/cli.js");
                if windows {
                    path = path.replace('/', "\\");
                }
                let found = identify(&fake(2, 1, interp, &format!("{interp} {path}")));
                prop_assert_eq!(found.map(|f| f.id), Some(a.id));
            }
        }

        /// Programs that aren't interpreters are only matched by exact
        /// name: a random program is never taken for a tool unless it has
        /// a tool's program name.
        #[test]
        fn other_programs_only_match_by_exact_name(name in "[A-Za-z0-9-]{1,14}", args in any::<String>()) {
            let p = {
                let mut p = fake(2, 1, "x", &args);
                p.name = name.clone();
                p
            };
            if !is_interpreter(&name) {
                let want = AGENTS.iter().find(|a| a.programs.contains(&name.as_str())).map(|a| a.id);
                prop_assert_eq!(identify(&p).map(|a| a.id), want);
            }
        }
    }
}
