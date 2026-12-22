//! The order the user gave the panels of the rail by dragging them, kept between runs of
//! the IDE: a file of its own beside the sessions (`session.rs`), one for every folder.
//!
//! ```toml
//! panels = ["search", "explorer", "acme.notes"]
//! ```
//!
//! Panels are named by their ids. One that is not named, as that of a plugin installed
//! since, comes after those that are.

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailOrder {
    #[serde(default)]
    pub panels: Vec<String>,
}

impl RailOrder {
    /// The one written in the folder `sessions`: none if nothing was, or it cannot be read.
    pub fn load(sessions: &Path) -> Option<Self> {
        let text = fs::read_to_string(file_in(sessions)).ok()?;
        toml::from_str(&text).ok()
    }

    pub fn save(&self, sessions: &Path) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::create_dir_all(sessions)?;
        fs::write(file_in(sessions), text)
    }
}

fn file_in(sessions: &Path) -> PathBuf {
    sessions.join("rail.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_of_the_rail_is_written_and_read() {
        let folder = std::env::temp_dir().join(format!("xm-rail-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        assert_eq!(RailOrder::load(&folder), None);
        let order = RailOrder {
            panels: vec!["search".into(), "explorer".into()],
        };
        order.save(&folder).unwrap();
        assert_eq!(RailOrder::load(&folder), Some(order));
        fs::write(file_in(&folder), "panels = 3").unwrap();
        assert_eq!(RailOrder::load(&folder), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
