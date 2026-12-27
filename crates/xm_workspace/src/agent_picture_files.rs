//! Files of pictures that go with a prompt: dropped on the chat, or picked with a button.
//!
//! - A file is read because the user chose it, wherever it is, and only if it is a file: a pipe
//!   would be waited for. How large it is is looked at before, and what it is by its first bytes.
//! - A link is followed. What it leads to is seen over the box before it is sent, whatever the
//!   name of the link says.
//! - Then it goes the way of a pasted one (`agent_prompt_pictures.rs`): made anew, with the same
//!   limits. What is no picture is not added, and one line says so for all that were dropped.
//! - They are dropped anywhere on the chat, from another program or from the Explorer, but not
//!   while a subagent is read: the box is not there.
//! - A file that is copied in the Finder is its name in the clipboard, as GPUI has it, and that is
//!   pasted.

use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, ExternalPaths, FileDropEvent, Focusable, MouseButton,
    PathPromptOptions, SharedString, Window, canvas, div, prelude::*,
};
use xm_icons::Icon;
use xm_theme::ThemeColors;

use crate::Workspace;
use crate::agent_messages::words;
use crate::agents_panel::AgentsPanel;
use crate::explorer::DraggedEntry;
use crate::icon_button::row_button;
use crate::picture;
use crate::platform::open_at_once;

/// How large a file may be, in bytes: the largest that is decoded has as many without being
/// made smaller in any way.
const MOST_READ: u64 = 128 * 1024 * 1024;
/// How much of it says what it is.
const START: u64 = 64;
/// How many letters of its name are shown.
const NAME: usize = 40;

/// A picture as the user gave it.
pub(crate) enum Given {
    Copied(Vec<u8>),
    File(PathBuf),
}

impl Given {
    /// What it is called where it is said that it was not added.
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Copied(_) => "A picture".into(),
            Self::File(path) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                words(&name.to_string_lossy(), NAME)
            }
        }
    }

    /// Its bytes, or why there are none. It can take long, or for ever if a disk is gone.
    pub(crate) fn read(self) -> Result<Vec<u8>, String> {
        match self {
            Self::Copied(bytes) => Ok(bytes),
            Self::File(path) => read(&path),
        }
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "what is dropped or picked is a file of this machine, and agents work only there"
)]
fn read(path: &Path) -> Result<Vec<u8>, String> {
    let why = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound => "it is not there",
        ErrorKind::PermissionDenied => "xmide may not read it",
        _ => "it cannot be read",
    };
    let too_large = || format!("it has more than {} MB", MOST_READ / 1024 / 1024);
    let look = |its: fs::Metadata| match its.is_file() {
        _ if its.is_dir() => Err("it is a folder".to_owned()),
        false => Err("it is not a file".into()),
        true if its.len() > MOST_READ => Err(too_large()),
        true => Ok(()),
    };
    // Before, as to open a device can do something, and what was opened: it may be another by then.
    look(fs::metadata(path).map_err(why)?)?;
    let file = open_at_once(path).map_err(why)?;
    look(file.metadata().map_err(why)?)?;
    let mut bytes = Vec::new();
    let mut file = file.take(START);
    file.read_to_end(&mut bytes).map_err(why)?;
    picture::may_be_one(&bytes)?;
    // It may grow while it is read.
    file.set_limit(MOST_READ + 1 - START);
    file.read_to_end(&mut bytes).map_err(why)?;
    match bytes.len() as u64 > MOST_READ {
        true => Err(too_large()),
        false => Ok(bytes),
    }
}

impl AgentsPanel {
    fn attach_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.attach(paths.into_iter().map(Given::File).collect(), cx);
    }

    /// The user goes on in the box, unless something is asked.
    pub(crate) fn dropped(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach_files(paths, cx);
        if self.question.is_none() {
            window.focus(&self.prompt.focus_handle(cx));
        }
    }

    /// Has files dropped on `chat`, and says so while they are over it.
    pub(crate) fn take_files(
        &self,
        chat: Div,
        name: &SharedString,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Div {
        let says = match self.takes_no_pictures(cx) {
            Some(_) => format!("{name} takes no pictures"),
            None => "Add pictures to your message".into(),
        };
        let says = div()
            .debug_selector(|| "agent-drop-says".into())
            .max_w_full()
            .px_3()
            .py_2()
            .rounded(xm_theme::CONTROL_RADIUS)
            .bg(colors.button_background)
            .text_color(colors.button_foreground)
            .child(says);
        // GPUI does not draw again when they leave the window.
        let leaving = canvas(
            |_, _, _| {},
            |_, (), window, _| {
                window.on_mouse_event(|_: &FileDropEvent, _, window, _| window.refresh());
            },
        );
        let over = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.accent.opacity(0.2))
            .invisible()
            // GPUI follows the pointer over it only with something like this.
            .group("agent-drop")
            .drag_over::<ExternalPaths>(|it, _, _, _| it.visible())
            .drag_over::<DraggedEntry>(|it, _, _, _| it.visible())
            .child(says);
        chat.relative()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.dropped(paths.paths().to_vec(), window, cx);
            }))
            .on_drop(cx.listener(|this, entry: &DraggedEntry, window, cx| {
                let workspace = this.workspace.upgrade();
                match workspace.and_then(|it| it.read(cx).local_path_of(entry)) {
                    Some(path) => this.dropped(vec![path], window, cx),
                    None => {
                        let why = "Not added: it is on another machine.";
                        this.say_of_pictures(Some(why.into()), cx);
                    }
                }
            }))
            .child(over)
            .child(leaving.absolute().size_0())
    }

    /// The button that picks files, in the box.
    pub(crate) fn render_add_pictures(&self, cx: &Context<Self>) -> AnyElement {
        let title = "Add Pictures\u{2026}".into();
        row_button("agent-add-pictures".into(), title, Icon::Plus, cx)
            // The keyboard stays where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| this.pick_pictures(cx)))
            .into_any_element()
    }

    /// Asks for files with the dialog of the system.
    pub(crate) fn pick_pictures(&mut self, cx: &mut Context<Self>) {
        let number = self.chat.read(cx).chat().map(|it| it.number);
        let is_box_there = number.is_some() && !self.is_reading() && !self.is_listing(cx);
        if !is_box_there || self.attached.is_picking {
            return;
        }
        if let Some(why) = self.takes_no_pictures(cx) {
            return self.say_of_pictures(Some(format!("Not added: {why}.")), cx);
        }
        self.attached.is_picking = true;
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match answer.await {
                Ok(Ok(paths)) => Ok(paths.unwrap_or_default()),
                Ok(Err(why)) => Err(format!("No file can be asked for: {why}.")),
                Err(_) => Ok(Vec::new()),
            };
            let _ = this.update(cx, |this, cx| this.picked(number, picked, cx));
        })
        .detach();
    }

    /// The dialog was answered, for the chat with this `number`. Nothing goes to another.
    pub(crate) fn picked(
        &mut self,
        number: Option<u64>,
        picked: Result<Vec<PathBuf>, String>,
        cx: &mut Context<Self>,
    ) {
        self.attached.is_picking = false;
        let is_left = self.chat.read(cx).chat().map(|it| it.number) != number;
        match picked {
            // It was cancelled.
            Ok(paths) if paths.is_empty() => {}
            _ if is_left => {
                let why = "Not added: they were picked for a chat that was left.";
                self.say_of_pictures(Some(why.into()), cx);
            }
            Ok(paths) => self.attach_files(paths, cx),
            Err(why) => self.say_of_pictures(Some(why), cx),
        }
    }
}

impl Workspace {
    /// Where an entry of the Explorer is on this machine, if it is on it.
    fn local_path_of(&self, entry: &DraggedEntry) -> Option<PathBuf> {
        let project = self.project.as_ref().filter(|_| self.files.is_local())?;
        Some(project.entry(entry.id).path().to_path_buf())
    }

    /// Whether there is a prompt they can go with.
    pub(crate) fn can_add_pictures(&self, cx: &App) -> bool {
        let chat = self.agent_chat.as_ref().and_then(|it| it.read(cx).chat());
        chat.is_some_and(|it| !it.is_listing() && it.open_subagent().is_none())
    }

    /// Shows the Agents panel, and asks for pictures to go with the prompt.
    pub fn add_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The window of the panel does not know.
        if !self.can_add_pictures(cx) {
            return;
        }
        self.in_agents_panel(|it, _, cx| it.pick_pictures(cx), window, cx);
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "the files of a test")]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::tests::TestFolder;

    /// Fails if it waits for something.
    fn read_soon(path: &Path) -> Result<usize, String> {
        let (send, read) = mpsc::channel();
        let given = Given::File(path.into());
        std::thread::spawn(move || send.send(given.read()));
        let read = read.recv_timeout(Duration::from_secs(5));
        read.expect("it waits").map(|it| it.len())
    }

    #[test]
    fn only_a_file_that_can_be_a_picture_is_read() {
        let folder = TestFolder::new("picture-files", &["inside/x"]);
        let at = |name: &str| folder.0.join(name);
        let png = [&b"\x89PNG\r\n\x1a\n"[..], &[7; 992]].concat();
        fs::write(at("a.txt"), &png).unwrap();
        assert_eq!(read_soon(&at("a.txt")), Ok(1000));
        let why = |name: &str| read_soon(&at(name)).unwrap_err();
        assert_eq!(why("none.png"), "it is not there");
        assert_eq!(why("."), "it is a folder");
        fs::write(at("b.png"), "text").unwrap();
        fs::write(at("c.png"), "").unwrap();
        for name in ["b.png", "c.png"] {
            assert_eq!(why(name), "it is not a PNG, JPEG, GIF or WebP");
        }
        // With nothing in it, but as large as that.
        let sized = |name: &str, has: &[u8], size| {
            fs::write(at(name), has).unwrap();
            let file = fs::OpenOptions::new().write(true).open(at(name));
            file.unwrap().set_len(size).unwrap();
        };
        // Nothing of it is read.
        sized("large.png", b"text", 5_000_000_000);
        assert_eq!(why("large.png"), "it has more than 128 MB");
        sized("most.png", &png, MOST_READ);
        assert_eq!(read_soon(&at("most.png")), Ok(MOST_READ as usize));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_and_a_pipe_is_not_waited_for() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let folder = TestFolder::new("picture-links", &["inside/x"]);
        let at = |name: &str| folder.0.join(name);
        fs::write(at("a.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        symlink(at("a.png"), at("inside/link")).unwrap();
        assert_eq!(read_soon(&at("inside/link")), Ok(8));
        let made = std::process::Command::new("mkfifo")
            .arg(at("pipe"))
            .status();
        assert!(made.unwrap().success());
        assert_eq!(read_soon(&at("pipe")).unwrap_err(), "it is not a file");
        // Nor if it is one only when it is opened.
        let (send, opened) = mpsc::channel();
        let pipe = at("pipe");
        std::thread::spawn(move || send.send(open_at_once(&pipe).map(|_| ())));
        let opened = opened.recv_timeout(Duration::from_secs(5));
        assert!(opened.expect("it waits").is_ok());
        let device = read_soon(Path::new("/dev/zero"));
        assert_eq!(device.unwrap_err(), "it is not a file");
        fs::set_permissions(at("a.png"), fs::Permissions::from_mode(0o000)).unwrap();
        let hidden = read_soon(&at("a.png")).unwrap_err();
        assert_eq!(hidden, "xmide may not read it");
    }
}
