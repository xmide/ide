//! Where the window used last was, kept between runs of the IDE: a file of its own beside
//! the sessions (`session.rs`). The first window of a run opens there.
//!
//! ```toml
//! screen = "37d8832a-2d66-02ca-b9f7-8f30a301b230"
//! x = 120.0
//! y = 80.0
//! width = 1200.0
//! height = 800.0
//! ```
//!
//! The place is counted from the corner of the screen the window was on, which is named as
//! the system names it. A window is not put where it cannot be seen: see
//! [`WindowPlace::fitted`] and [`WindowPlace::centred`].

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// The screen it was on, if the system gave it a name that lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// It filled the screen; the rest is what it goes back to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_screen: bool,
}

impl WindowPlace {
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

    /// The size it has in a screen of size `screen`: no bigger than the screen, and no
    /// smaller than `least` where the screen allows.
    fn size_in(&self, screen: (f32, f32), least: (f32, f32)) -> (f32, f32) {
        let within = |size: f32, least: f32, screen: f32| match size.is_finite() {
            true => size.max(least).min(screen),
            false => least.min(screen),
        };
        (
            within(self.width, least.0, screen.0),
            within(self.height, least.1, screen.1),
        )
    }

    /// This place in the screen it was on, which is of size `screen` now: wholly inside it.
    pub fn fitted(&self, screen: (f32, f32), least: (f32, f32)) -> Self {
        let (width, height) = self.size_in(screen, least);
        let inside = |at: f32, room: f32| match at.is_finite() {
            true => at.clamp(0.0, room.max(0.0)),
            false => 0.0,
        };
        Self {
            x: inside(self.x, screen.0 - width),
            y: inside(self.y, screen.1 - height),
            width,
            height,
            ..self.clone()
        }
    }

    /// This size in the middle of another screen, of size `screen`: for when the screen it
    /// was on is not there.
    pub fn centred(&self, screen: (f32, f32), least: (f32, f32)) -> Self {
        let (width, height) = self.size_in(screen, least);
        Self {
            x: (screen.0 - width) / 2.0,
            y: (screen.1 - height) / 2.0,
            width,
            height,
            ..self.clone()
        }
    }
}

fn file_in(sessions: &Path) -> PathBuf {
    sessions.join("window.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f32, y: f32, width: f32, height: f32) -> WindowPlace {
        WindowPlace {
            screen: Some("left".into()),
            x,
            y,
            width,
            height,
            full_screen: false,
        }
    }

    #[test]
    fn a_window_place_is_written_and_read() {
        let sessions = std::env::temp_dir().join(format!("xmide-place-{}", std::process::id()));
        let _ = fs::remove_dir_all(&sessions);
        assert_eq!(WindowPlace::load(&sessions), None);
        let saved = WindowPlace {
            full_screen: true,
            ..place(120.0, 80.0, 1200.0, 800.0)
        };
        saved.save(&sessions).unwrap();
        assert_eq!(WindowPlace::load(&sessions), Some(saved));
        // What cannot be read is as nothing.
        fs::write(file_in(&sessions), "x = \"left\"").unwrap();
        assert_eq!(WindowPlace::load(&sessions), None);
        fs::remove_dir_all(&sessions).unwrap();
    }

    #[test]
    fn a_window_is_put_wholly_inside_its_screen() {
        let (screen, least) = ((1440.0, 900.0), (480.0, 320.0));
        let rect = |it: WindowPlace| (it.x, it.y, it.width, it.height);
        // Inside already: as it was.
        let inside = place(100.0, 50.0, 800.0, 600.0);
        assert_eq!(inside.fitted(screen, least), inside);
        // Past the right and the bottom, or before the left and the top: brought in.
        let past = place(1000.0, 700.0, 800.0, 600.0).fitted(screen, least);
        assert_eq!(rect(past), (640.0, 300.0, 800.0, 600.0));
        let before = place(-300.0, -40.0, 800.0, 600.0).fitted(screen, least);
        assert_eq!(rect(before), (0.0, 0.0, 800.0, 600.0));
        // Bigger than the screen, which is smaller now, or too small to use.
        let big = place(10.0, 10.0, 2560.0, 1440.0).fitted(screen, least);
        assert_eq!(rect(big), (0.0, 0.0, 1440.0, 900.0));
        let small = place(10.0, 10.0, 20.0, 10.0).fitted(screen, least);
        assert_eq!(rect(small), (10.0, 10.0, 480.0, 320.0));
        let broken = place(f32::NAN, f32::INFINITY, f32::NAN, 600.0).fitted(screen, least);
        assert_eq!(rect(broken), (0.0, 0.0, 480.0, 600.0));

        // Its screen gone: the same size in the middle of the other, or what fits of it.
        let moved = place(3000.0, 200.0, 800.0, 600.0).centred(screen, least);
        assert_eq!(rect(moved), (320.0, 150.0, 800.0, 600.0));
        let moved = place(3000.0, 200.0, 2000.0, 600.0).centred(screen, least);
        assert_eq!(rect(moved), (0.0, 150.0, 1440.0, 600.0));
    }
}
