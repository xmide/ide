//! What a key press is to a program in a terminal: the bytes a terminal sends for it.
//!
//! Only the keys that are not text: letters, digits and whatever the keyboard layout or an
//! input method composes reach the program as the text they give.

use gpui::Keystroke;

/// The bytes for a key press, or `None` when it is text or not for the program (anything
/// with the platform key). `application_cursor` is whether the program asked for the cursor
/// keys in their application form.
pub(crate) fn key_bytes(keystroke: &Keystroke, application_cursor: bool) -> Option<Vec<u8>> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    // How xterm numbers the modifiers held with a key; 1 is none.
    let held = 1 + modifiers.shift as u8 + 2 * modifiers.alt as u8 + 4 * modifiers.control as u8;
    let escape = |rest: &str| Some(format!("\x1b{rest}").into_bytes());
    // Cursor keys: `ESC [ A`, `ESC O A` for a program that asked, `ESC [ 1 ; 5 A` with keys held.
    let cursor = |letter: char| match (held, application_cursor) {
        (1, false) => escape(&format!("[{letter}")),
        (1, true) => escape(&format!("O{letter}")),
        _ => escape(&format!("[1;{held}{letter}")),
    };
    let numbered = |number: u8| match held {
        1 => escape(&format!("[{number}~")),
        _ => escape(&format!("[{number};{held}~")),
    };
    match key {
        "enter" if modifiers.alt => escape("\r"),
        "enter" => Some(b"\r".to_vec()),
        // Next Tab and Previous Tab, also while there is no other tab to go to.
        "tab" if modifiers.control => None,
        "tab" if modifiers.shift => escape("[Z"),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(b"\x1b".to_vec()),
        "backspace" if modifiers.alt => escape("\x7f"),
        "backspace" if modifiers.control => Some(b"\x08".to_vec()),
        "backspace" => Some(b"\x7f".to_vec()),
        // Option with an arrow moves by words in the shells, which read these as Meta-b and
        // Meta-f: what the terminals of macOS send.
        "left" if held == 3 => escape("b"),
        "right" if held == 3 => escape("f"),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => numbered(2),
        "delete" => numbered(3),
        "pageup" => numbered(5),
        "pagedown" => numbered(6),
        "f1" => escape("OP"),
        "f2" => escape("OQ"),
        "f3" => escape("OR"),
        "f4" => escape("OS"),
        "f5" => numbered(15),
        "f6" => numbered(17),
        "f7" => numbered(18),
        "f8" => numbered(19),
        "f9" => numbered(20),
        "f10" => numbered(21),
        "f11" => numbered(23),
        "f12" => numbered(24),
        "space" if modifiers.control => Some(vec![0]),
        _ if modifiers.control => {
            // Control with a letter is the letter's place in the alphabet: ctrl-c is 3.
            let &[byte] = key.as_bytes() else { return None };
            let byte = byte.to_ascii_uppercase();
            (b'@'..=b'_').contains(&byte).then(|| vec![byte & 0x1f])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(keystroke: &str, application_cursor: bool) -> Option<String> {
        let keystroke = Keystroke::parse(keystroke).expect("a keystroke");
        key_bytes(&keystroke, application_cursor).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn keys_that_are_not_text_become_what_a_terminal_sends() {
        let plain = |keystroke| bytes(keystroke, false);
        assert_eq!(plain("enter").as_deref(), Some("\r"));
        assert_eq!(plain("tab").as_deref(), Some("\t"));
        assert_eq!(plain("shift-tab").as_deref(), Some("\x1b[Z"));
        assert_eq!(plain("escape").as_deref(), Some("\x1b"));
        assert_eq!(plain("backspace").as_deref(), Some("\x7f"));
        assert_eq!(plain("alt-backspace").as_deref(), Some("\x1b\x7f"));
        assert_eq!(plain("delete").as_deref(), Some("\x1b[3~"));
        assert_eq!(plain("pageup").as_deref(), Some("\x1b[5~"));
        assert_eq!(plain("shift-pagedown").as_deref(), Some("\x1b[6;2~"));
        assert_eq!(plain("f1").as_deref(), Some("\x1bOP"));
        assert_eq!(plain("f5").as_deref(), Some("\x1b[15~"));
        assert_eq!(plain("f12").as_deref(), Some("\x1b[24~"));

        assert_eq!(plain("ctrl-c").as_deref(), Some("\x03"));
        assert_eq!(plain("ctrl-shift-d").as_deref(), Some("\x04"));
        assert_eq!(plain("ctrl-[").as_deref(), Some("\x1b"));
        assert_eq!(plain("ctrl-space").as_deref(), Some("\0"));
        assert_eq!(plain("ctrl-1"), None);
        assert_eq!(plain("ctrl-tab"), None);

        // Text is not for this function, nor are the application's own keys.
        assert_eq!(plain("a"), None);
        assert_eq!(plain("shift-a"), None);
        assert_eq!(plain("space"), None);
        assert_eq!(plain("alt-e"), None);
        assert_eq!(plain("cmd-v"), None);
        assert_eq!(plain("cmd-left"), None);
    }

    #[test]
    fn cursor_keys_follow_the_mode_the_program_asked_for() {
        assert_eq!(bytes("up", false).as_deref(), Some("\x1b[A"));
        assert_eq!(bytes("up", true).as_deref(), Some("\x1bOA"));
        assert_eq!(bytes("end", false).as_deref(), Some("\x1b[F"));
        assert_eq!(bytes("home", true).as_deref(), Some("\x1bOH"));
        // With keys held the form is the same in both modes.
        assert_eq!(bytes("ctrl-right", true).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(bytes("shift-left", false).as_deref(), Some("\x1b[1;2D"));
        assert_eq!(bytes("alt-left", false).as_deref(), Some("\x1bb"));
        assert_eq!(bytes("alt-right", true).as_deref(), Some("\x1bf"));
    }
}
