//! What a key means. The compositor sends the numbers of keys and, once, a description of the keyboard
//! (XKB text). The phone's own keyboard describes one with just the letters it is about to type.

use crate::link::ToApp;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Letter(char),
    /// By Android's number.
    Named(i32),
}

const NAMED: &[(&str, i32)] = &[
    ("Return", 66),
    ("KP_Enter", 66),
    ("BackSpace", 67),
    ("Tab", 61),
    ("Escape", 111),
    ("Delete", 112),
    ("Up", 19),
    ("Down", 20),
    ("Left", 21),
    ("Right", 22),
    ("Home", 122),
    ("End", 123),
    ("Prior", 92),
    ("Next", 93),
];

const SIGNS: &[(&str, char)] = &[
    ("space", ' '),
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("apostrophe", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("minus", '-'),
    ("period", '.'),
    ("slash", '/'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("asciicircum", '^'),
    ("underscore", '_'),
    ("grave", '`'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("asciitilde", '~'),
    ("sterling", '£'),
    ("EuroSign", '€'),
];

fn meaning(name: &str) -> Option<Key> {
    if let Some(n) = NAMED.iter().find(|n| n.0 == name) {
        return Some(Key::Named(n.1));
    }
    let mut letters = name.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        return Some(Key::Letter(c));
    }
    let hex = |h: &str| u32::from_str_radix(h, 16).ok().and_then(char::from_u32);
    let by_number = name.strip_prefix('U').and_then(hex).or_else(|| {
        // The older way to write it, with a mark in front for anything beyond Latin letters
        name.strip_prefix("0x")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(|n| char::from_u32(n & 0xff_ffff))
    });
    let latin = || {
        LATIN
            .split_whitespace()
            .position(|n| n == name)
            .and_then(|i| char::from_u32(0xc0 + i as u32))
    };
    by_number
        .or_else(latin)
        .or_else(|| SIGNS.iter().find(|s| s.0 == name).map(|s| s.1))
        .filter(|c| !c.is_control())
        .map(Key::Letter)
}

/// What is between the first brackets that hold keys, and not the number of a group.
fn list_in(s: &str) -> Option<&str> {
    let lists = s.split('[').skip(1).filter_map(|l| l.split_once(']'));
    lists
        .map(|l| l.0)
        .find(|l| !l.trim_start().starts_with("Group"))
}

/// The names of the letters from U+00C0 on, in order.
const LATIN: &str = "Agrave Aacute Acircumflex Atilde Adiaeresis Aring AE Ccedilla Egrave Eacute Ecircumflex Ediaeresis Igrave \
    Iacute Icircumflex Idiaeresis ETH Ntilde Ograve Oacute Ocircumflex Otilde Odiaeresis multiply Oslash Ugrave Uacute Ucircumflex \
    Udiaeresis Yacute THORN ssharp agrave aacute acircumflex atilde adiaeresis aring ae ccedilla egrave eacute ecircumflex ediaeresis \
    igrave iacute icircumflex idiaeresis eth ntilde ograve oacute ocircumflex otilde odiaeresis division oslash ugrave uacute \
    ucircumflex udiaeresis yacute thorn ydiaeresis";

#[derive(Default)]
pub struct Keyboard {
    /// What each key gives alone and with Shift, by the kernel's number.
    keys: HashMap<u32, [Option<Key>; 2]>,
    shift: bool,
    lock: bool,
    /// Ctrl, Alt or the logo key is held: then it is a command and not text.
    command: bool,
}

impl Keyboard {
    /// Reads the description. What is not understood is a key that does nothing.
    pub fn read(text: &str) -> Self {
        let mut numbers = HashMap::new();
        let mut keys = HashMap::new();
        let words = text.replace([';', '{', '}'], " ; ");
        // `<NAME> = 38 ;` and later `key <NAME> ; [ a, A ] ;`
        for part in words.split('<').skip(1) {
            let Some((name, rest)) = part.split_once('>') else {
                continue;
            };
            let rest = rest.trim_start();
            if let Some(n) = rest
                .strip_prefix('=')
                .and_then(|r| r.split_whitespace().next()?.parse::<u32>().ok())
            {
                numbers.insert(name.to_string(), n);
            } else if let (Some(n), Some(list)) = (numbers.get(name), list_in(rest)) {
                let mut all = list.split(',').map(|s| meaning(s.trim()));
                let first = all.next().flatten();
                // X numbers keys eight higher than the kernel does
                keys.insert(n.saturating_sub(8), [first, all.next().flatten().or(first)]);
            }
        }
        Self {
            keys,
            ..Default::default()
        }
    }

    pub fn held(&mut self, pressed: u32, locked: u32) {
        self.shift = pressed & 1 != 0;
        self.lock = locked & 2 != 0;
        self.command = pressed & (4 | 8 | 0x40) != 0;
    }

    pub fn press(&self, key: u32, down: bool) -> Option<ToApp> {
        let [plain, shifted] = self.keys.get(&key)?;
        let big = self.lock && matches!(plain, Some(Key::Letter(c)) if c.is_lowercase());
        match if self.shift != big { shifted } else { plain }.as_ref()? {
            Key::Named(code) => Some(ToApp::Key { code: *code, down }),
            Key::Letter(c) if down && !self.command => Some(ToApp::Text {
                text: c.to_string(),
            }),
            Key::Letter(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = r#"xkb_keymap {
        xkb_keycodes "x" { minimum = 8; maximum = 255; <K1> = 24; <K2> = 36; <K3> = 200; <K4> = 20; <K5> = 21; <K6> = 22; };
        xkb_types "x" { include "complete" };
        xkb_symbols "x" {
            key <K1> { [ q, Q ] }; key <K2> {[Return]}; key <K3> { [ U00E9 ] };
            key <K4> { type= "TWO_LEVEL", symbols[Group1]= [ minus, underscore ] }; key <K5> { [ 0x1000416, NoSymbol ] }; key <K6> { [ eacute, Eacute ] };
        };
    };"#;

    #[test]
    fn keys_become_letters() {
        let mut k = Keyboard::read(MAP);
        let text = |t: &str| Some(ToApp::Text { text: t.into() });
        assert_eq!((k.press(16, true), k.press(16, false)), (text("q"), None));
        assert_eq!(
            k.press(28, false),
            Some(ToApp::Key {
                code: 66,
                down: false
            })
        );
        assert_eq!(k.press(192, true), text("é"));
        assert_eq!(
            (k.press(13, true), k.press(14, true)),
            (text("Ж"), text("é"))
        );
        k.held(1, 0);
        assert_eq!(
            (k.press(16, true), k.press(12, true)),
            (text("Q"), text("_"))
        );
        k.held(0, 2);
        assert_eq!(
            (k.press(16, true), k.press(12, true)),
            (text("Q"), text("-")),
            "caps lock is for letters"
        );
        k.held(4, 0);
        assert_eq!(k.press(16, true), None, "a command is not text");
        assert_eq!(k.press(99, true), None);
    }

    #[test]
    fn nonsense_is_no_keyboard() {
        for s in ["", "<", "<a> =", "key <a> { [", "<a> = 9; key <a> { [ ] }"] {
            assert_eq!(Keyboard::read(s).press(1, true), None, "{s}");
        }
    }
}
