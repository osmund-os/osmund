//! Names of devices are typed by strangers. Here they become one short line of plain text, and what a device says
//! about itself becomes one of a few kinds.

/// The longest name on the screen, in letters.
pub const MOST: usize = 40;

/// Nothing to see, or something that turns the text around it. With these a name could pass for another one.
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
        | '\u{e000}'..='\u{f8ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{ffff}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{10ffff}')
}

/// Accents that sit on the letter before them. Piled up they would cover the lines around them.
fn accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

/// One line of plain text, `most` letters at most. Empty if there is nothing to see in it.
pub fn clean(text: &str, most: usize) -> String {
    let (mut out, mut n, mut accents, mut gap) = (String::new(), 0, 0, false);
    for c in text.chars().take(2000) {
        if c.is_whitespace() || c.is_control() {
            gap = true;
            continue;
        }
        if hidden(c) {
            continue;
        }
        if accent(c) {
            accents += 1;
            if accents > 2 || out.is_empty() || gap {
                continue;
            }
            out.push(c);
            continue;
        }
        let space = gap && !out.is_empty();
        if n + 1 + usize::from(space) > most {
            out.push('…');
            break;
        }
        if space {
            out.push(' ');
            n += 1;
        }
        out.push(c);
        (n, accents, gap) = (n + 1, 0, false);
    }
    out
}

/// What a device is called on the screen.
pub fn device(name: &str) -> String {
    let n = clean(name, MOST);
    if n.is_empty() {
        "Unnamed device".into()
    } else {
        n
    }
}

/// What sort of thing it is, from its class (older Bluetooth), its appearance (newer) and BlueZ's own guess.
pub fn kind(class: u32, appearance: u32, icon: &str) -> &'static str {
    let (major, minor) = (class >> 8 & 0x1f, class >> 2 & 0x3f);
    match major {
        1 => return "computer",
        2 => return "phone",
        4 => match minor {
            // "Hands-free" is what most cars say; only some say "car"
            2 | 8 => return "car",
            1 | 6 => return "headphones",
            5 | 7 | 10 => return "speaker",
            _ => {}
        },
        5 if minor & 0x10 != 0 => return "keyboard",
        5 if minor & 0x20 != 0 => return "mouse",
        5 if matches!(minor & 0xf, 1 | 2) => return "game",
        7 if minor == 1 => return "watch",
        _ => {}
    }
    match (appearance >> 6, appearance) {
        (1, _) => "phone",
        (2, _) => "computer",
        (3, _) => "watch",
        (_, 961) => "keyboard",
        (_, 962) => "mouse",
        (_, 963 | 964) => "game",
        (0x21, _) => "speaker",
        (0x25, _) => "headphones",
        _ => match icon {
            "audio-headset" | "audio-headphones" => "headphones",
            "audio-card" => "speaker",
            "input-keyboard" => "keyboard",
            "input-mouse" | "input-tablet" => "mouse",
            "input-gaming" => "game",
            "phone" => "phone",
            "computer" => "computer",
            _ => "other",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_short_plain_line() {
        assert_eq!(device("  Kitchen \n\t speaker "), "Kitchen speaker");
        // Turned around it would read as another name
        assert_eq!(
            device("Head\u{202e}senoh\u{202c}\u{200b}p\u{2066}"),
            "Headsenohp"
        );
        for empty in ["", "\u{200b}\u{2800}", "\u{3164}", "\u{1b}\u{7}", "\u{301}"] {
            assert_eq!(device(empty), "Unnamed device", "{empty:?}");
        }
        assert_eq!(device("\u{1b}[31mred"), "[31mred");
        let long = device(&"é".repeat(5000));
        assert_eq!(long.chars().count(), MOST + 1);
        assert!(long.ends_with('…'));
        assert_eq!(device(&"a".repeat(MOST)), "a".repeat(MOST));
        let pile = format!("a{}b", "\u{301}".repeat(50));
        assert_eq!(device(&pile), "a\u{301}\u{301}b");
        assert_eq!(device("<b>Bold</b> \"q\" \\"), "<b>Bold</b> \"q\" \\");
        assert_eq!(device("Büro 🎧 東京"), "Büro 🎧 東京");
    }

    #[test]
    fn kinds() {
        for (class, appearance, icon, want) in [
            (0x0024_0404, 0, "audio-headset", "headphones"),
            (0x0024_0418, 0, "", "headphones"),
            (0x0034_0408, 0, "audio-headset", "car"),
            (0x0024_0420, 0, "", "car"),
            (0x0024_0414, 0, "audio-card", "speaker"),
            (0x0000_2540, 0, "input-keyboard", "keyboard"),
            (0x0000_25c0, 0, "input-keyboard", "keyboard"),
            (0x0000_2580, 0, "input-mouse", "mouse"),
            (0x0000_2508, 0, "input-gaming", "game"),
            (0x0000_0704, 0, "", "watch"),
            (0, 192, "", "watch"),
            (0, 961, "", "keyboard"),
            (0, 962, "", "mouse"),
            (0, 0x0941, "", "headphones"),
            (0x005a_020c, 0, "phone", "phone"),
            (0, 0, "audio-headphones", "headphones"),
            (0, 0, "", "other"),
            (0xffff_ffff, 0xffff, "x", "other"),
        ] {
            assert_eq!(
                kind(class, appearance, icon),
                want,
                "{class:x} {appearance}"
            );
        }
    }
}
