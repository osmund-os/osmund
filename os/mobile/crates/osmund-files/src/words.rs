//! Sizes, dates and kinds, in the words people use.

use osmund_clock::zone::{day_of, local_name, weekday, Zone};

pub fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let mut n = bytes as f64 / 1000.0;
    for unit in ["KB", "MB", "GB"] {
        if n < 999.5 {
            return if n < 9.95 && unit != "KB" {
                format!("{n:.1} {unit}")
            } else {
                format!("{n:.0} {unit}")
            };
        }
        n /= 1000.0;
    }
    format!("{n:.1} TB")
}

pub fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// Year, month and day of a number of days since 1970.
fn date(day: i64) -> (i64, i64, i64) {
    let mut year = 1970 + day.div_euclid(366);
    while day_of(year + 1, 1, 1) <= day {
        year += 1;
    }
    let mut month = 1;
    while month < 12 && day_of(year, month + 1, 1) <= day {
        month += 1;
    }
    (year, month, day - day_of(year, month, 1) + 1)
}

/// Says when something was, seen from now.
pub struct Calendar(Zone);

impl Calendar {
    pub fn here() -> Self {
        Self(Zone::load(&local_name()).unwrap_or_else(Zone::utc))
    }

    /// The same for a time written in local time, such as 2026-12-31T22:14:00.
    pub fn written(&self, text: &str, now: i64) -> String {
        let n: Vec<i64> = text
            .split(['-', 'T', ':'])
            .filter_map(|p| p.parse().ok())
            .collect();
        let [year, month @ 1..=12, day, h, m, _] = n[..] else {
            return "some time ago".into();
        };
        let local = day_of(year, month, day) * 86400 + h * 3600 + m * 60;
        self.when(self.0.at_local(local), now)
    }

    pub fn when(&self, at: i64, now: i64) -> String {
        let (day, today) = (self.0.local(at).0, self.0.local(now).0);
        let clock = self.0.clock(at);
        match today - day {
            0 => format!("Today {clock}"),
            1 => format!("Yesterday {clock}"),
            2..=6 => format!("{} {clock}", DAYS[usize::from(weekday(day) - 1)]),
            _ => {
                let (year, month, d) = date(day);
                let name = MONTHS[(month - 1) as usize];
                if year == date(today).0 {
                    format!("{d} {name}")
                } else {
                    format!("{d} {name} {year}")
                }
            }
        }
    }
}

/// What a file is, for its picture in a list and for how it opens.
pub fn kind(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let Some((stem, ending)) = name.rsplit_once('.') else {
        return "file";
    };
    if stem.is_empty() {
        return "file";
    }
    match ending {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" => "picture",
        // Pictures this phone can't show yet
        "heic" | "heif" | "avif" | "tif" | "tiff" | "dng" => "photo",
        "wav" | "mp3" | "ogg" | "oga" | "flac" | "opus" | "aiff" | "aif" => "sound",
        "mp4" | "webm" | "ogv" | "m4v" | "m4a" | "aac" => "video",
        "mkv" | "mov" | "avi" => "film",
        "txt" | "md" | "log" | "csv" | "json" | "xml" | "ini" | "conf" | "sh" | "py" | "rs"
        | "js" | "css" | "toml" | "yaml" | "yml" | "c" | "h" | "vcf" | "srt" | "tex" => "text",
        "ics" | "ical" | "ifb" => "dates",
        "pdf" => "pdf",
        "html" | "htm" | "xhtml" | "svg" => "web",
        "zip" | "tar" | "gz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "apk" => "archive",
        _ => "file",
    }
}

/// Flea's reasons are short and in lower case. These are whole sentences.
pub fn reason(text: &str) -> String {
    let t = text.trim().trim_end_matches('.');
    match t {
        "" => "It didn't work".into(),
        "permission denied" => "You don't have permission for that".into(),
        "already exists" | "a folder or file with that name already exists" => {
            "Something here already has that name".into()
        }
        "item not found" => "It isn't there any more".into(),
        _ => {
            let mut c = t.chars();
            c.next()
                .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_dates_read_well() {
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(999), "999 bytes");
        assert_eq!(size(12_300), "12 KB");
        assert_eq!(size(2_440_000), "2.4 MB");
        assert_eq!(size(999_900), "1.0 MB");
        assert_eq!(size(81_000_000_000), "81 GB");
        let c = Calendar(Zone::utc());
        let now = day_of(2026, 12, 31) * 86400 + 50_000;
        assert_eq!(c.when(now, now), "Today 13:53");
        assert_eq!(c.when(now - 86400, now), "Yesterday 13:53");
        assert_eq!(c.when(now - 3 * 86400, now), "Monday 13:53");
        assert_eq!(c.when(day_of(2026, 2, 28) * 86400, now), "28 Feb");
        assert_eq!(c.when(day_of(2024, 2, 29) * 86400, now), "29 Feb 2024");
        assert_eq!(c.when(-1, now), "31 Dec 1969");
        assert_eq!(c.written("2026-12-31T10:05:00", now), "Today 10:05");
        assert_eq!(c.written("nonsense", now), "some time ago");
    }

    #[test]
    fn kinds_come_from_the_ending() {
        assert_eq!(kind("A.JPG"), "picture");
        assert_eq!(kind(".png"), "file");
        assert_eq!(kind("notes"), "file");
        assert_eq!(kind("a.b.pdf"), "pdf");
    }
}
