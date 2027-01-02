//! The person's choice for each app. `phone-apps`, which does the freezing, reads the same file.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::net::UnixDatagram;

use serde::{Deserialize, Serialize};

use crate::places::{replace, Places};
use crate::{Problem, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// Never frozen
    On,
    /// Frozen when out of sight, unless it is busy
    #[default]
    Normal,
    /// Frozen whenever it is out of sight, busy or not
    Frozen,
}

pub type Choices = BTreeMap<String, How>;

/// An app's own name for itself, as the compositor has it.
pub fn is_app(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-+@ ".contains(c))
}

/// What can't be read counts as no choice.
pub fn read(places: &Places) -> Choices {
    let text = fs::read_to_string(places.config.join("app-battery.json")).unwrap_or_default();
    let all: BTreeMap<String, serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
    all.into_iter()
        .filter_map(|(id, how)| Some((id, serde_json::from_value(how).ok()?)))
        .collect()
}

pub fn choose(places: &Places, app: &str, how: How) -> Result<()> {
    if !is_app(app) {
        return Err(Problem("That app is not known".into()));
    }
    let mut all = read(places);
    if how == How::Normal {
        all.remove(app);
    } else {
        all.insert(app.into(), how);
    }
    let text = serde_json::to_string(&all).unwrap_or_default() + "\n";
    fs::create_dir_all(&places.config)
        .and_then(|()| replace(&places.config.join("app-battery.json"), &text, None))
        .map_err(|_| Problem("The choice could not be saved".into()))?;
    // An app that is frozen now and may no longer be is thawed at once
    if let Ok(line) = UnixDatagram::unbound() {
        let _ = line.send_to(b"choices", places.session.join("phone-apps.sock"));
    }
    Ok(())
}
