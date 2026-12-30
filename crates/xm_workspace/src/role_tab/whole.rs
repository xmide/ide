//! What the form of a role does with it as a whole: another one is made from it, or it is removed.

use std::io;
use std::path::Path;

use gpui::{Context, Div, PromptLevel, Window, div, prelude::*};
use xm_agents::{RoleRemoval, RoleStart, RoleWriteError};
use xm_text::Selection;

use super::{Part, RoleTab, shared};
use crate::AgentRoles;
use crate::agent_messages::words;
use crate::shown_folder::seen;

/// Moves what is at a path to the Trash.
type ToTrash = fn(&Path) -> io::Result<()>;

/// What is said in a copy of a role whose form had something else than its file.
pub(super) const FROM_THE_FILE: &str = "This is a copy of the file. What you typed in the other form and did \
                             not save is not in it.";

pub(super) struct Whole {
    /// If the system has a Trash.
    to_trash: Option<ToTrash>,
    /// What there is to know of a copy.
    pub(super) note: Option<&'static str>,
}

impl Default for Whole {
    fn default() -> Self {
        Self {
            to_trash: match cfg!(test) {
                // Never that of whoever runs the tests.
                true => None,
                false => xm_project::has_trash().then_some(xm_project::move_to_trash),
            },
            note: None,
        }
    }
}

/// The buttons of the question. Enter presses the first one, but not Cancel, which has Escape: gpui
/// can only have Enter press nothing. So it is where the role cannot be put back.
fn buttons(how: RoleRemoval) -> [&'static str; 2] {
    match how {
        RoleRemoval::ToTrash => ["Remove", "Cancel"],
        RoleRemoval::ForGood | RoleRemoval::LinkOnly => ["Cancel", "Remove"],
    }
}

impl RoleTab {
    /// Opens a form with a copy of the file, in the same folder.
    pub(super) fn duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let RoleStart::Kept(folder, role) = &self.start else {
            return;
        };
        let Some(file) = role.file.clone() else {
            return;
        };
        let (key, copy) = (self.key.clone(), RoleStart::Copy(folder.clone(), file));
        let name = self.name().to_owned();
        let note = self.is_modified(cx).then_some(FROM_THE_FILE);
        let _ = self.workspace.update(cx, |it, cx| {
            if let Some(tab) = it.open_role(&key, copy, window, cx) {
                tab.update(cx, |tab, cx| {
                    tab.whole.note = note;
                    // It has to have another name.
                    tab.given.texts.insert(Part::Name, String::new());
                    let name = format!("{name}-copy");
                    tab.write_in(Part::Name, &name, cx);
                    // Typing replaces it. Later: the field does not have the text yet.
                    let field = tab.field(Part::Name).cloned();
                    cx.defer(move |cx| {
                        let all = Selection::new(0, name.len());
                        if let Some(field) = field {
                            field.update(cx, |field, cx| field.set_selections(all.into(), cx));
                        }
                    });
                });
            }
        });
    }

    pub(super) fn render_note(&self, cx: &Context<Self>) -> Option<Div> {
        // Once it is written it is a role as any other.
        let note = self.whole.note.filter(|_| self.start.role().is_none())?;
        let color = xm_theme::colors(cx).notification_warning;
        let note = div().flex_none().text_color(color).child(note);
        Some(note.debug_selector(|| "role-note".into()))
    }

    /// Says what removing it does, and does it if the user says so.
    pub(super) fn ask_to_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (RoleStart::Kept(folder, role), false) = (&self.start, self.is_busy) else {
            return;
        };
        let (folder, role, to_trash) = (folder.clone(), role.clone(), self.whole.to_trash);
        let (its_folder, its_role) = (folder.clone(), role.clone());
        let others = AgentRoles::others(&self.key, &self.workspace, cx);
        let looking = self.roles.update(cx, |it, cx| {
            let look = move |_: &_| {
                let how = its_role.removal(&its_folder, to_trash.is_some())?;
                Ok((how, shared::removed(&others, &its_role.path, how)))
            };
            it.write(look, cx)
        });
        let is_modified = self.is_modified(cx);
        let name = words(self.name(), 40);
        let path = seen(&role.path.display().to_string());
        self._doing = cx.spawn_in(window, async move |this, cx| {
            let done = async {
                let (how, others) = looking.await?;
                let what = match how {
                    RoleRemoval::ToTrash => "goes to the Trash, from where you can put it back",
                    RoleRemoval::ForGood => {
                        "is deleted. There is no Trash here: it cannot be put back"
                    }
                    RoleRemoval::LinkOnly => {
                        "is a link: only the link is deleted, and the file it leads to stays"
                    }
                };
                let typed = match is_modified {
                    true => " What you typed here and did not save is lost.",
                    false => "",
                };
                let others = others.map_or_else(String::new, |it| format!(" {it}"));
                let detail = format!("{path} {what}.{others}{typed}");
                let question = format!("Remove the role {name}?");
                let failed = |_| RoleWriteError::Failed("the window is closed".into());
                let answer = cx
                    .update(|window, cx| {
                        let level = PromptLevel::Warning;
                        window.prompt(level, &question, Some(&detail), &buttons(how), cx)
                    })
                    .map_err(failed)?;
                let is_remove = |at: usize| buttons(how)[at] == "Remove";
                if !answer.await.is_ok_and(is_remove) {
                    return Ok(false);
                }
                let removing = this.update(cx, |this, cx| {
                    this.roles.update(cx, |it, cx| {
                        let trash = move |path: &Path| match to_trash {
                            Some(to_trash) => to_trash(path),
                            None => Err(io::Error::other("there is no Trash")),
                        };
                        it.write(move |_| role.remove(&folder, how, trash), cx)
                    })
                });
                removing.map_err(failed)?.await?;
                Ok::<_, RoleWriteError>(true)
            };
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Err(why) => this.refuse(format!("Not removed: {why}."), cx),
                Ok(false) => {}
                Ok(true) => {
                    let view = cx.entity_id();
                    let _ = this
                        .workspace
                        .update(cx, |it, cx| it.close_view(view, window, cx));
                }
            });
        });
    }
}

#[cfg(all(test, unix))]
mod tests;
