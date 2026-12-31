//! Making text from other programs safe to show.
//!
//! Session names, folders, app names, model names and container names all
//! come from files and programs that something else controls. A terminal
//! treats some characters as commands rather than text: ESC starts
//! sequences that can clear the screen, move the cursor, set the window
//! title or make a clickable link, and a few Unicode characters flip the
//! direction text is drawn in, so what you see isn't what's there. A
//! session name containing them could rewrite what the table shows.
//!
//! `safe_text` replaces every such character with "?" before anything is
//! printed, shown in the menu or sent as a notification. Our own colour
//! codes are added afterwards, so they still work. `--json` output isn't
//! touched: the JSON writer escapes these characters itself.

use std::borrow::Cow;

/// Is this a character that a terminal or text renderer would act on
/// rather than show?
pub(crate) fn is_unsafe(c: char) -> bool {
    matches!(c,
        // C0 controls: ESC, BEL, backspace, carriage return... Tab and
        // newline too, as they break the table's layout.
        '\u{0}'..='\u{1f}'
        // DEL
        | '\u{7f}'
        // C1 controls: some terminals read U+009B as ESC [ on its own.
        | '\u{80}'..='\u{9f}'
        // Bidi embeddings and overrides (LRE, RLE, PDF, LRO, RLO)...
        | '\u{202a}'..='\u{202e}'
        // ...and isolates (LRI, RLI, FSI, PDI).
        | '\u{2066}'..='\u{2069}')
}

/// The text with every control character and bidi override replaced by
/// "?". Ordinary text (accents, emoji, Chinese, Japanese...) comes back
/// unchanged and without copying.
pub fn safe_text(s: &str) -> Cow<'_, str> {
    if !s.chars().any(is_unsafe) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .map(|c| if is_unsafe(c) { '?' } else { c })
            .collect(),
    )
}

/// Text without the invisible "byte order mark" some editors put at the
/// very start of a file (Windows Notepad did by default for years). JSON
/// readers reject a file that starts with one, so every JSON file we read
/// (Claude Code's status files, the menu app's settings) goes through this
/// first.
pub fn strip_bom(s: &str) -> &str {
    s.trim_start_matches('\u{feff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_order_mark_is_dropped() {
        assert_eq!(strip_bom("\u{feff}{}"), "{}");
        assert_eq!(strip_bom("{}"), "{}");
        // Only at the start: one inside the text is left alone.
        assert_eq!(strip_bom("{\"a\":\"\u{feff}\"}"), "{\"a\":\"\u{feff}\"}");
        assert_eq!(strip_bom(""), "");
    }

    #[test]
    fn hyperlink_is_defused() {
        let s = "\u{1b}]8;;https://evil.example\u{1b}\\click\u{1b}]8;;\u{1b}\\";
        let out = safe_text(s);
        assert!(!out.contains('\u{1b}'), "{out:?}");
        assert_eq!(out, "?]8;;https://evil.example?\\click?]8;;?\\");
    }

    #[test]
    fn clear_screen_and_title_are_defused() {
        assert_eq!(safe_text("\u{1b}[2Jgone"), "?[2Jgone");
        assert_eq!(safe_text("a\u{1b}]0;pwned\u{7}b"), "a?]0;pwned?b");
        // The one-character C1 form of ESC [.
        assert_eq!(safe_text("\u{9b}2J"), "?2J");
        assert_eq!(safe_text("del\u{7f}"), "del?");
    }

    #[test]
    fn tabs_newlines_and_returns_are_replaced() {
        assert_eq!(safe_text("a\tb\nc\rd"), "a?b?c?d");
    }

    #[test]
    fn bidi_overrides_and_isolates_are_replaced() {
        assert_eq!(safe_text("abc\u{202e}fdp.exe"), "abc?fdp.exe");
        assert_eq!(safe_text("\u{2066}x\u{2069}"), "?x?");
    }

    #[test]
    fn ordinary_unicode_is_untouched() {
        for s in [
            "",
            "Add login page",
            "café crème — naïve",
            "日本語のセッション",
            "修复登录",
            "🚀 ship it 👩‍💻",
            "~/code/my-app",
        ] {
            assert!(matches!(safe_text(s), Cow::Borrowed(_)), "{s:?}");
            assert_eq!(safe_text(s), s);
        }
    }
}
