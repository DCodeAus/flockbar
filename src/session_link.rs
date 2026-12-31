//! Session links: `flockbar:session/<pid>`, the address a Windows
//! "waiting for you" notification opens when it's clicked.
//!
//! Why a link: on Windows a notification can't call back into the program
//! that asked for it unless that program is a packaged (Store-style) app or
//! a COM server. A normal program can do something simpler: register a
//! link type (`flockbar:`) for the current user, and give the notification
//! a link to open. Clicking the notification opens the link, Windows starts
//! `flockbar-menu.exe --open-session "flockbar:session/1234"`, and that copy
//! jumps to session 1234 and exits (see src/bin/menu/main.rs).
//!
//! Anything on the computer can open a link (a web page too, though
//! browsers ask first), so what comes in is treated as untrusted:
//! [`parse`] only accepts the exact shape below, and the only thing done
//! with the number is jumping to a session that's in the list right now.
//!
//! Built on every system so it's tested everywhere; only Windows uses it.

/// The app's identity for Windows notifications (its AppUserModelID).
/// install.ps1 registers it, with the display name "Flockbar", under
/// HKCU\Software\Classes\AppUserModelId.
pub const APP_ID: &str = "DCodeAus.Flockbar";

/// The link type install.ps1 registers under HKCU\Software\Classes.
pub const SCHEME: &str = "flockbar";

/// The tray app's command-line option that receives a link.
pub const OPEN_FLAG: &str = "--open-session";

/// The link for session `pid`, e.g. "flockbar:session/1234".
pub fn link(pid: u32) -> String {
    format!("{SCHEME}:session/{pid}")
}

/// The session number in a link made by [`link`], or None if it isn't
/// exactly that shape. The scheme may come back in capitals, and Windows
/// can add a "/" on the end, so both are allowed; nothing else is (no
/// spaces, signs, zeros before the number, extra parts or leading "//").
/// So each session has exactly one accepted link, give or take those two.
pub fn parse(text: &str) -> Option<u32> {
    let (scheme, rest) = text.split_once(':')?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let digits = rest.strip_prefix("session/")?;
    let digits = digits.strip_suffix('/').unwrap_or(digits);
    // Digits only (u32's own parser would also take a leading "+"), no
    // zero in front ("01" is refused; "0" alone fails the check below),
    // and no more than a u32 can hold.
    if digits.is_empty()
        || digits.len() > 10
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&pid| pid != 0)
}

/// The session number from the tray app's arguments (after the program
/// name): Some(Some(pid)) for `--open-session <valid link>`,
/// Some(None) for `--open-session` with anything else (do nothing and
/// exit), and None when the option isn't there (start normally).
pub fn from_args(args: &[String]) -> Option<Option<u32>> {
    match args {
        [flag, rest @ ..] if flag == OPEN_FLAG => Some(match rest {
            [link] => parse(link),
            _ => None,
        }),
        _ => None,
    }
}

/// The value `reg.exe query <key> /ve` printed for a key's default value,
/// or None if there isn't one. Its output looks like
/// `    (Default)    REG_SZ    "C:\...\flockbar-menu.exe" --open-session "%1"`
/// (the "(Default)" part is translated on other languages' Windows, so
/// only the "REG_SZ" column is relied on).
pub fn reg_default_value(output: &str) -> Option<&str> {
    output
        .lines()
        .find_map(|line| line.split_once("    REG_SZ    "))
        .map(|(_, value)| value.trim())
        .filter(|v| !v.is_empty())
}

/// Does `command` (the registered `flockbar:` link command) start the
/// program at `exe` the way install.ps1 writes it, that is
/// `"<exe>" --open-session "%1"`? Windows paths ignore case, and a path
/// may come with the `\\?\` prefix, so both are allowed for. If another
/// copy's command is registered, toasts aren't made clickable (they'd
/// start that other copy).
pub fn opens_this_copy(command: &str, exe: &str) -> bool {
    let plain = |p: &str| -> String {
        let p = p.trim();
        match p.strip_prefix(r"\\?\") {
            Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
            _ => p.to_string(),
        }
    };
    let Some(rest) = command.trim().strip_prefix('"') else {
        return false;
    };
    let Some((program, args)) = rest.split_once('"') else {
        return false;
    };
    let exe = plain(exe);
    !exe.is_empty()
        && plain(program).eq_ignore_ascii_case(&exe)
        && args.trim() == format!("{OPEN_FLAG} \"%1\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip() {
        assert_eq!(link(1234), "flockbar:session/1234");
        for pid in [1, 42, 22572, u32::MAX] {
            assert_eq!(parse(&link(pid)), Some(pid));
        }
    }

    #[test]
    fn accepts_what_windows_may_change() {
        assert_eq!(parse("FLOCKBAR:session/7"), Some(7));
        assert_eq!(parse("Flockbar:session/7/"), Some(7));
    }

    #[test]
    fn rejects_anything_else() {
        for bad in [
            "",
            "flockbar:",
            "flockbar:session/",
            "flockbar:session/0",
            "flockbar:session/00",
            "flockbar:session/01",
            "flockbar:session/01/",
            "FLOCKBAR:session/01/",
            "flockbar:session/0042",
            "flockbar:session/+1",
            "flockbar:session/+7",
            "flockbar:session/-7",
            "flockbar:session/ 7",
            "flockbar:session/7 ",
            "flockbar:session/7//",
            "flockbar:session/7/x",
            "flockbar:session/7&calc",
            "flockbar:session/0x10",
            "flockbar:session/4294967296",
            "flockbar:session/00000000001",
            "flockbar://session/7",
            "flockbar:Session/7",
            "flockbar:sessions/7",
            "other:session/7",
            "session/7",
            "7",
            "flockbar:session/７",
        ] {
            assert_eq!(parse(bad), None, "accepted {bad:?}");
        }
    }

    #[test]
    fn reads_the_registered_command() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Classes\\flockbar\\shell\\open\\command\r\n    (Standard)    REG_SZ    \"C:\\Tools\\flockbar-menu.exe\" --open-session \"%1\"\r\n\r\n";
        assert_eq!(
            reg_default_value(out),
            Some("\"C:\\Tools\\flockbar-menu.exe\" --open-session \"%1\"")
        );
        assert_eq!(reg_default_value("ERROR: not found"), None);
        assert_eq!(reg_default_value("    (Default)    REG_SZ    \r\n"), None);
    }

    #[test]
    fn checks_the_command_starts_this_copy() {
        let exe = r"C:\Users\sam\AppData\Local\Programs\flockbar\flockbar-menu.exe";
        let cmd = format!("\"{exe}\" --open-session \"%1\"");
        assert!(opens_this_copy(&cmd, exe));
        assert!(opens_this_copy(&cmd, &exe.to_uppercase()));
        assert!(opens_this_copy(&cmd, &format!(r"\\?\{exe}")));
        assert!(opens_this_copy(
            &format!("\"\\\\?\\{exe}\" --open-session \"%1\""),
            exe
        ));
        // Another copy, another option, no quotes, or nothing at all.
        assert!(!opens_this_copy(
            "\"D:\\Tools\\flockbar-menu.exe\" --open-session \"%1\"",
            exe
        ));
        assert!(!opens_this_copy(
            &format!("\"{exe}\" --open-session \"%1\" --x"),
            exe
        ));
        assert!(!opens_this_copy(
            &format!("{exe} --open-session \"%1\""),
            exe
        ));
        assert!(!opens_this_copy("", exe));
        assert!(!opens_this_copy(&cmd, ""));
    }

    #[test]
    fn reads_the_command_line() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(from_args(&args(&[])), None);
        assert_eq!(from_args(&args(&["--other"])), None);
        assert_eq!(
            from_args(&args(&["--open-session", "flockbar:session/9"])),
            Some(Some(9))
        );
        assert_eq!(from_args(&args(&["--open-session"])), Some(None));
        assert_eq!(
            from_args(&args(&["--open-session", "flockbar:session/x"])),
            Some(None)
        );
        assert_eq!(
            from_args(&args(&[
                "--open-session",
                "flockbar:session/9",
                "flockbar:session/8"
            ])),
            Some(None)
        );
    }
}

/// Property tests: proptest makes up thousands of inputs and checks that
/// every link made by `link` reads back, that nothing makes `parse` panic,
/// and that anything after the number (other than one "/") is refused.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn links_read_back(pid in 1..=u32::MAX) {
            prop_assert_eq!(parse(&link(pid)), Some(pid));
        }

        #[test]
        fn parse_never_panics(text in any::<String>()) {
            let _ = parse(&text);
        }

        #[test]
        fn parse_never_panics_on_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = parse(&String::from_utf8_lossy(&bytes));
        }

        #[test]
        fn junk_after_the_number_is_refused(pid in 1..=u32::MAX, junk in "[^/0-9].*|/.+") {
            let text = format!("{}{}", link(pid), junk);
            prop_assert_eq!(parse(&text), None);
        }
    }
}
