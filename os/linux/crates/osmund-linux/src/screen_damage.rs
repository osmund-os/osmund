//! The good part of a damaged screen as JSON, for `osmund-screen-damage`. The calculation is osmund-core's.

use osmund_core::screen_damage::{PartLimits, ScreenDamageFile};

pub fn part_json(file: &str, output: &str, w: u32, h: u32) -> Result<String, String> {
    let p = ScreenDamageFile::from_json(file)?.good_part(output, w, h, PartLimits::DESKTOP);
    let kept: Vec<String> = p
        .kept
        .iter()
        .map(|k| {
            let r = k.rect;
            format!(r#"{{"kind":"{}","x":{},"y":{},"width":{},"height":{}}}"#, k.kind.as_str(), r.x, r.y, r.w, r.h)
        })
        .collect();
    Ok(format!(
        r#"{{"rect":{{"x":{},"y":{},"width":{},"height":{}}},"insets":{{"top":{},"bottom":{},"left":{},"right":{}}},"kept":[{}],"clamped":{}}}"#,
        p.rect.x, p.rect.y, p.rect.w, p.rect.h, p.insets.top, p.insets.bottom, p.insets.left, p.insets.right, kept.join(","), p.clamped
    ))
}

#[cfg(test)]
mod tests {
    use super::part_json;

    #[test]
    fn a_strip_and_a_spot() {
        let file = r#"{"displays":[{"output":"eDP-1","dead_zones":[{"x":0,"y":0,"width":150,"height":960},{"x":700,"y":500,"width":20,"height":20}]}]}"#;
        let got = part_json(file, "eDP-1", 1536, 960).unwrap();
        assert!(got.contains(r#""rect":{"x":150,"y":0,"width":1386,"height":960}"#), "{got}");
        assert!(got.contains(r#""kind":"spot""#) && got.ends_with(r#""clamped":false}"#), "{got}");
        assert!(part_json("[]", "eDP-1", 1, 1).is_err());
    }
}
