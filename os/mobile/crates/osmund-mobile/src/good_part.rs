#![forbid(unsafe_code)]
//! What osmund-wm has already cut off a damaged screen, for the phone's shell: it may not add those margins again.
//! The phone has no `hyprctl`, so this speaks to the compositor's own sockets. Rules: core/docs/SCREEN-DAMAGE.md.

use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use osmund_core::json::Json;

const PATIENCE: Duration = Duration::from_secs(3);

/// The folder with the compositor's sockets, when that is osmund-wm.
pub fn sockets() -> Option<PathBuf> {
    let name = env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .ok()
        .filter(|n| n.starts_with("osmund_wm_") && !n.contains('/'))?;
    Some(
        PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?)
            .join("hypr")
            .join(name),
    )
}

pub fn ask(sockets: &Path, words: &str) -> Result<String, String> {
    let mut s =
        UnixStream::connect(sockets.join(".socket.sock")).map_err(|e| format!("osmund-wm: {e}"))?;
    let mut answer = String::new();
    s.set_read_timeout(Some(PATIENCE))
        .and_then(|()| s.set_write_timeout(Some(PATIENCE)))
        .and_then(|()| s.write_all(words.as_bytes()))
        .and_then(|()| s.read_to_string(&mut answer))
        .map_err(|e| format!("osmund-wm: {e}"))?;
    Ok(answer)
}

/// From `j/monitors`: `{"DSI-1":{"goodPart":{…},"panel":{…}}}`, with only the screens that are cut.
pub fn cut_of(monitors: &str) -> Result<String, String> {
    let all = Json::parse(monitors).map_err(|e| format!("osmund-wm's list of screens: {e}"))?;
    let cut = all.items().iter().filter_map(|m| {
        let both = vec![
            ("goodPart".into(), m.get("goodPart")?.clone()),
            ("panel".into(), m.get("panel")?.clone()),
        ];
        Some((m.get("name")?.as_str()?.to_string(), Json::Obj(both)))
    });
    let mut out = String::new();
    Json::Obj(cut.collect()).write(&mut out);
    Ok(out)
}

/// One line now and, with `watch`, one for every change, until the compositor or the reader goes away.
pub fn tell(sockets: &Path, watch: bool, out: &mut impl Write) -> Result<(), String> {
    // Listen before asking, so nothing that changes in between is missed
    let events = if watch {
        Some(
            UnixStream::connect(sockets.join(".socket2.sock"))
                .map_err(|e| format!("osmund-wm: {e}"))?,
        )
    } else {
        None
    };
    let mut last = String::new();
    let mut say = |out: &mut dyn Write| -> Result<(), String> {
        let now = cut_of(&ask(sockets, "j/monitors")?)?;
        if now != last {
            writeln!(out, "{now}")
                .and_then(|()| out.flush())
                .map_err(|e| e.to_string())?;
            last = now;
        }
        Ok(())
    };
    say(out)?;
    for line in events.into_iter().flat_map(|e| BufReader::new(e).lines()) {
        let line = line.map_err(|e| e.to_string())?;
        if ["safearea>>", "monitor", "configreloaded>>"]
            .iter()
            .any(|what| line.starts_with(what))
        {
            say(out)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::{fs, thread};

    const WHOLE: &str = r#"[{"name":"DSI-1","width":480,"height":1040}]"#;
    const HALF: &str = r#"[{"name":"DSI-1","width":480,"height":520,"goodPart":{"x":0,"y":520,"width":480,"height":520},"panel":{"width":480,"height":1040}}]"#;
    const TOLD: &str = r#"{"DSI-1":{"goodPart":{"x":0,"y":520,"width":480,"height":520},"panel":{"width":480,"height":1040}}}"#;

    #[test]
    fn only_cut_screens_are_told() {
        assert_eq!(cut_of(WHOLE).unwrap(), "{}");
        assert_eq!(cut_of(HALF).unwrap(), TOLD);
        assert!(cut_of("unknown request").is_err());
    }

    #[test]
    fn every_change_is_told_once() {
        let dir = env::temp_dir().join(format!("osmund-good-part-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (requests, events) = (
            UnixListener::bind(dir.join(".socket.sock")).unwrap(),
            UnixListener::bind(dir.join(".socket2.sock")).unwrap(),
        );
        let wm = thread::spawn(move || {
            let (mut e, _) = events.accept().unwrap();
            let answer = |with: &str| {
                let (mut r, _) = requests.accept().unwrap();
                let mut asked = [0; 10];
                r.read_exact(&mut asked).unwrap();
                assert_eq!(&asked, b"j/monitors");
                r.write_all(with.as_bytes()).unwrap();
            };
            answer(WHOLE);
            e.write_all(b"workspace>>2\nsafearea>>DSI-1\n").unwrap();
            answer(HALF);
            e.write_all(b"safearea>>DSI-1\n").unwrap();
            answer(HALF);
        });
        let mut out = Vec::new();
        tell(&dir, true, &mut out).unwrap();
        wm.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), format!("{{}}\n{TOLD}\n"));
    }
}
