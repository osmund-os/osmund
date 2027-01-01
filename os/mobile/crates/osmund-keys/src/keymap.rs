//! The keys of the pretend keyboard, for programs that want keys: a US layout for what is on one, and spare
//! keys that become any other letter when it is needed.

use std::fmt::Write as _;

/// Keys by their number in the kernel, with what they give alone and with Shift
const KEYS: [(u32, char, char); 48] = [
    (2, '1', '!'),
    (3, '2', '@'),
    (4, '3', '#'),
    (5, '4', '$'),
    (6, '5', '%'),
    (7, '6', '^'),
    (8, '7', '&'),
    (9, '8', '*'),
    (10, '9', '('),
    (11, '0', ')'),
    (12, '-', '_'),
    (13, '=', '+'),
    (16, 'q', 'Q'),
    (17, 'w', 'W'),
    (18, 'e', 'E'),
    (19, 'r', 'R'),
    (20, 't', 'T'),
    (21, 'y', 'Y'),
    (22, 'u', 'U'),
    (23, 'i', 'I'),
    (24, 'o', 'O'),
    (25, 'p', 'P'),
    (26, '[', '{'),
    (27, ']', '}'),
    (30, 'a', 'A'),
    (31, 's', 'S'),
    (32, 'd', 'D'),
    (33, 'f', 'F'),
    (34, 'g', 'G'),
    (35, 'h', 'H'),
    (36, 'j', 'J'),
    (37, 'k', 'K'),
    (38, 'l', 'L'),
    (39, ';', ':'),
    (40, '\'', '"'),
    (41, '`', '~'),
    (43, '\\', '|'),
    (44, 'z', 'Z'),
    (45, 'x', 'X'),
    (46, 'c', 'C'),
    (47, 'v', 'V'),
    (48, 'b', 'B'),
    (49, 'n', 'N'),
    (50, 'm', 'M'),
    (51, ',', '<'),
    (52, '.', '>'),
    (53, '/', '?'),
    (57, ' ', ' '),
];

const NAMED: [(&str, u32, &str); 28] = [
    ("f1", 59, "F1"),
    ("f2", 60, "F2"),
    ("f3", 61, "F3"),
    ("f4", 62, "F4"),
    ("f5", 63, "F5"),
    ("f6", 64, "F6"),
    ("f7", 65, "F7"),
    ("f8", 66, "F8"),
    ("f9", 67, "F9"),
    ("f10", 68, "F10"),
    ("f11", 87, "F11"),
    ("f12", 88, "F12"),
    ("esc", 1, "Escape"),
    ("erase", 14, "BackSpace"),
    ("tab", 15, "Tab, ISO_Left_Tab"),
    ("enter", 28, "Return"),
    ("home", 102, "Home"),
    ("up", 103, "Up"),
    ("pageup", 104, "Prior"),
    ("left", 105, "Left"),
    ("right", 106, "Right"),
    ("end", 107, "End"),
    ("down", 108, "Down"),
    ("pagedown", 109, "Next"),
    ("delete", 111, "Delete"),
    ("space", 57, "space"),
    // For the assistant. The first means nothing to any program, but Firefox looks up at it; the second has
    // OSmund's terminal say what it shows (foot.ini)
    ("nothing", 240, "VoidSymbol"),
    ("look", 241, "XF86LaunchF"),
];

/// The first spare key, and how many there are
const SPARE: u32 = 184;
const SPARES: usize = 40;

pub const SHIFT: u32 = 1;
pub const CTRL: u32 = 4;
pub const ALT: u32 = 8;

#[derive(Default)]
pub struct Keymap {
    /// What the spare keys give now, the oldest replaced first
    spare: Vec<char>,
    oldest: usize,
}

impl Keymap {
    pub fn named(name: &str) -> Option<u32> {
        NAMED.iter().find(|n| n.0 == name).map(|n| n.1)
    }

    /// The key for a letter and whether it needs Shift. With `true` last, the keymap changed and has to be sent.
    pub fn key(&mut self, c: char) -> (u32, bool, bool) {
        if let Some(k) = KEYS.iter().find(|k| k.1 == c || k.2 == c) {
            return (k.0, k.1 != c, false);
        }
        if let Some(i) = self.spare.iter().position(|s| *s == c) {
            return (SPARE + i as u32, false, false);
        }
        if self.spare.len() < SPARES {
            self.spare.push(c);
            return (SPARE + self.spare.len() as u32 - 1, false, true);
        }
        let i = self.oldest;
        self.oldest = (i + 1) % SPARES;
        self.spare[i] = c;
        (SPARE + i as u32, false, true)
    }

    pub fn text(&self) -> String {
        let mut codes = String::new();
        let mut symbols = String::new();
        let mut put = |code: u32, gives: &str| {
            let _ = writeln!(codes, "<K{code}> = {};", code + 8);
            let _ = writeln!(symbols, "key <K{code}> {{ [ {gives} ] }};");
        };
        let sym = |c: char| format!("U{:04X}", c as u32);
        for (code, low, high) in KEYS.iter().filter(|k| k.1 != ' ') {
            // Letters by name, so that Ctrl with them works everywhere
            if low.is_ascii_alphanumeric() {
                put(
                    *code,
                    &format!(
                        "{low}, {}",
                        if high.is_ascii_alphabetic() {
                            high.to_string()
                        } else {
                            sym(*high)
                        }
                    ),
                );
            } else {
                put(*code, &format!("{}, {}", sym(*low), sym(*high)));
            }
        }
        for (_, code, name) in NAMED {
            put(code, name);
        }
        for (i, c) in self.spare.iter().enumerate() {
            put(SPARE + i as u32, &sym(*c));
        }
        for (code, name) in [(29, "Control_L"), (42, "Shift_L"), (56, "Alt_L")] {
            put(code, name);
        }
        format!(
            "xkb_keymap {{\nxkb_keycodes \"osmund\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
             xkb_types \"osmund\" {{ include \"complete\" }};\nxkb_compatibility \"osmund\" {{ include \"complete\" }};\n\
             xkb_symbols \"osmund\" {{\n{symbols}modifier_map Shift {{ <K42> }};\nmodifier_map Control {{ <K29> }};\n\
             modifier_map Mod1 {{ <K56> }};\n}};\n}};\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_letter_has_a_key() {
        let mut k = Keymap::default();
        assert_eq!(k.key('a'), (30, false, false));
        assert_eq!(k.key('A'), (30, true, false));
        assert_eq!(k.key('?'), (53, true, false));
        assert_eq!(k.key('\u{a3}'), (184, false, true));
        assert_eq!(k.key('\u{a3}'), (184, false, false));
        assert!(k.text().contains("<K184> = 192;") && k.text().contains("U00A3"));
        // More strange letters than spare keys: the oldest make room, and no key is past the last
        for c in ('\u{400}'..).take(100) {
            let (code, _, _) = k.key(c);
            assert!((SPARE..SPARE + SPARES as u32).contains(&code) && code + 8 <= 255);
        }
    }
}
