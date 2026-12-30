//! The roles of the chosen agent in the Agents tab: those of the user and those of each folder of
//! the project apart, with a search. A role opens in a form (`role_tab.rs`), and one that cannot be
//! read in its file.
//!
//! The list is gone through with up and down in its search field, and Enter opens. A new role is a
//! row of its folder too.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Div, Entity, Focusable, FontWeight, KeyDownEvent, Pixels, ScrollHandle,
    ScrollStrategy, Stateful, Subscription, UniformListScrollHandle, Window, canvas, div, point,
    prelude::*, px, uniform_list,
};
use xm_agents::{
    FolderState, Role, RoleDoubt, RoleFolder, RoleList, RoleStart, RoleUse, RoleValue,
};
use xm_editor::{Editor, EditorEvent};
use xm_theme::OneLine;

use super::{AgentsTab, Held, column, section, small};
use crate::agent_messages::words;
use crate::shown_folder::seen;
use crate::{DeclaredAgent, NoRoles, Workspace, recent_folder_label};

pub(super) const ROW_HEIGHT: f32 = 28.0;
/// How many rows are seen without scrolling the list.
const MOST_SEEN: usize = 12;
/// How many frames it can take until the page is where it goes to.
pub(super) const PLACINGS: u8 = 4;

/// A line of the list. The numbers are those of a folder, and of a role in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RoleRow {
    /// Whose the roles after it are, and where.
    Folder(String),
    /// What there is to know of a folder.
    Note(String),
    New(usize),
    Role {
        at: (usize, usize),
        name: String,
        /// When it is used, in a few words, or what is wrong with it.
        what: String,
        is_wrong: bool,
        /// Whether the agent uses it, if it does not or that is not known.
        note: Option<&'static str>,
    },
}

pub(crate) struct RolesPart {
    query: Entity<Editor>,
    /// Those of the agent that is shown, looked at while the tab is there.
    pub(super) held: Held<RoleList>,
    list: Option<Result<Arc<RoleList>, String>>,
    pub(crate) rows: Vec<RoleRow>,
    /// The row that Enter opens.
    chosen: usize,
    /// Why it is not known of some whether they are used.
    doubts: Vec<String>,
    /// The search gets the keyboard once there is a list.
    to_focus: bool,
    /// In how many of the next frames the page still goes to the search.
    to_place: u8,
    scroll: UniformListScrollHandle,
    /// The page of the agent, in which the roles are.
    pub(crate) page: ScrollHandle,
    _edited: Subscription,
}

impl RolesPart {
    pub(super) fn new(window: &mut Window, cx: &mut Context<AgentsTab>) -> Self {
        let query = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search roles");
            editor
        });
        let edited = cx.subscribe(&query, |this: &mut AgentsTab, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                // Enter opens the first of what is found.
                this.roles.go_to_first();
                this.list_roles(cx);
            }
        });
        Self {
            query,
            held: None,
            list: None,
            rows: Vec::new(),
            chosen: 0,
            doubts: Vec::new(),
            to_focus: false,
            to_place: 0,
            scroll: UniformListScrollHandle::new(),
            page: ScrollHandle::new(),
            _edited: edited,
        }
    }

    /// The next list begins at its first row: what is chosen now is not looked for in it.
    pub(super) fn go_to_first(&mut self) {
        self.rows.clear();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

/// What a folder of the project is called, which somebody else may have named.
pub(crate) fn folder_name(root: &Path) -> String {
    words(&root.file_name().unwrap_or_default().to_string_lossy(), 24)
}

/// What is said of whether a role is used, and of why that is not known.
fn use_of(its: &RoleUse, list: &RoleList, doubts: &mut Vec<String>) -> Option<&'static str> {
    match its {
        RoleUse::Used => None,
        // Some agents join both, so it is not said that only that one is used.
        RoleUse::Hidden(by) => {
            let mut folders = list.folders.iter();
            let of_project = folders.any(|it| it.root.is_some() && by.starts_with(&it.path));
            Some(match of_project {
                true => "the project's goes first",
                false => "yours goes first",
            })
        }
        RoleUse::Unclear(doubt) => Some(doubt_in_words(doubt, doubts)),
    }
}

/// What is said of one of which it is not known whether it is used. Why goes to `doubts`.
pub(crate) fn doubt_in_words(doubt: &RoleDoubt, doubts: &mut Vec<String>) -> &'static str {
    let shown = |path: &PathBuf| seen(&recent_folder_label(path));
    let doubt = match doubt {
        RoleDoubt::Same(_) => return "same name twice here",
        RoleDoubt::Wrong(path) => {
            format!("{} cannot be read, and may have the same name", shown(path))
        }
        RoleDoubt::NotWhole(path) => format!("{} was not looked at whole", shown(path)),
    };
    // One wrong file puts all that come after its folder in doubt: that is said once.
    if !doubts.contains(&doubt) {
        doubts.push(doubt);
    }
    "may not be used"
}

pub(crate) fn heading(folder: &RoleFolder) -> String {
    let at = seen(&recent_folder_label(&folder.path));
    match &folder.root {
        None => format!("Yours, in {at}"),
        Some(root) => {
            format!("Of the project {}, in {at}", folder_name(root))
        }
    }
}

/// What a row is about, if it can be chosen: a role by its file, or a folder for a new one. With the
/// project, as the folder of the user can be in it too.
fn key_of<'a>(row: &RoleRow, list: &'a RoleList) -> Option<(Option<&'a Path>, &'a Path)> {
    let (folder, role) = match row {
        RoleRow::New(at) => (&list.folders[*at], None),
        RoleRow::Role { at, .. } => (&list.folders[at.0], Some(at.1)),
        RoleRow::Folder(_) | RoleRow::Note(_) => return None,
    };
    let path = role.map_or(&folder.path, |nth| &folder.roles[nth].path);
    Some((folder.root.as_deref(), path))
}

/// The next row after `from`, or before it, of `count`, that can be chosen.
pub(super) fn next_row(
    count: usize,
    from: usize,
    forward: bool,
    is_one: impl Fn(usize) -> bool,
) -> Option<usize> {
    match forward {
        true => (from + 1..count).find(|at| is_one(*at)),
        false => (0..from.min(count)).rev().find(|at| is_one(*at)),
    }
}

impl AgentsTab {
    /// What is drawn in a part to bring it to the top of the page, or only in view, while `frames` has
    /// some left: in that many of the next frames the page still goes there.
    pub(super) fn put_in_page(
        &mut self,
        is_to_top: bool,
        frames: fn(&mut Self) -> &mut u8,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        // Where it is in the page is known once that is laid out, which can be in another way in the
        // next frame, as when the tab was made narrow while another was in view.
        (*frames(self) > 0).then(|| {
            *frames(self) -= 1;
            let this = cx.entity();
            let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                window.defer(cx, move |_, cx| {
                    this.update(cx, |this, cx| {
                        let page = &this.roles.page;
                        let (offset, most) = (page.offset(), page.max_offset().height);
                        let up = bounds.top() - page.bounds().top() - px(6.0);
                        let down = bounds.bottom() - page.bounds().bottom() + px(6.0);
                        let up = match is_to_top || up < px(0.0) {
                            true => up,
                            false => down.min(up).max(px(0.0)),
                        };
                        let to = (offset.y - up).clamp(-most, px(0.0));
                        if (to - offset.y).abs() < px(1.0) {
                            *frames(this) = 0;
                        } else {
                            page.set_offset(point(offset.x, to));
                        }
                        // Also when it is there: another part can be next.
                        cx.notify();
                    });
                });
            };
            canvas(place, |_, (), _, _| {}).absolute().size_full()
        })
    }

    /// Makes the rows, from what was found and what is searched.
    pub(super) fn list_roles(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let part = &mut self.roles;
        let held = part.held.as_ref();
        let found = held.and_then(|it| it.1.read(cx).found().cloned());
        let list = found.map(|found| {
            found.map_err(|why| match why {
                NoRoles::Elsewhere(why) => why,
                NoRoles::Gone | NoRoles::HasNone => "The agent has no roles any more.".into(),
            })
        });
        let list_before = std::mem::replace(&mut part.list, list);
        let rows_before = std::mem::take(&mut part.rows);
        part.doubts.clear();
        let Some(Ok(list)) = &part.list else {
            return;
        };
        let keys = held.and_then(|it| self.agents.read(cx).agent(&it.0)?.roles.clone());
        let query = part.query.read(cx).buffer().text().to_lowercase();
        let what = |role: &Role| {
            let key = keys.as_ref()?.keys.description.as_ref()?;
            match role.file.as_ref()?.value(key)? {
                RoleValue::Text(text) => Some(words(text, 160)),
                _ => None,
            }
        };
        // In each folder of the project it can be another one that is used.
        let mut roots: Vec<_> = list
            .folders
            .iter()
            .filter_map(|it| it.root.clone())
            .collect();
        roots.dedup();
        let roots = match roots.is_empty() {
            true => vec![None],
            false => roots.into_iter().map(Some).collect(),
        };
        let uses = roots.iter().flat_map(|root| list.of_root(root.as_deref()));
        let notes: HashMap<_, _> = uses
            .filter_map(|(_, role, its)| {
                Some((&*role.path, use_of(&its?, list, &mut part.doubts)?))
            })
            .collect();
        for (at, folder) in list.folders.iter().enumerate() {
            let mut rows = Vec::new();
            for (nth, role) in folder.roles.iter().enumerate() {
                let is_wrong = role.problem.is_some() || role.file.is_none();
                let name = match &role.id {
                    Some(id) => words(id, 60),
                    None => {
                        let inside = role.path.strip_prefix(&folder.path);
                        let inside = inside.unwrap_or(&role.path).to_string_lossy();
                        words(&inside, 60)
                    }
                };
                let what = match &role.problem {
                    Some(why) => seen(&why.to_string()),
                    None => what(role).unwrap_or_default(),
                };
                let text = format!("{name} {what}").to_lowercase();
                if !query.split_whitespace().all(|word| text.contains(word)) {
                    continue;
                }
                rows.push(RoleRow::Role {
                    at: (at, nth),
                    name,
                    what,
                    is_wrong,
                    note: notes.get(&*role.path).copied(),
                });
            }
            let note = match &folder.state {
                FolderState::Wrong(why) => Some(format!("Not looked in: {}", seen(why))),
                FolderState::InPart(why) => Some(format!("There may be more: {}", seen(why))),
                FolderState::NotThere => Some("It is not there yet: a new role makes it".into()),
                FolderState::Looked => None,
            };
            let is_searched = !query.trim().is_empty();
            if rows.is_empty() && is_searched {
                continue;
            }
            part.rows.push(RoleRow::Folder(heading(folder)));
            part.rows.extend(note.map(RoleRow::Note));
            let is_wrong = matches!(folder.state, FolderState::Wrong(_));
            let new = (!is_wrong && !is_searched).then_some(RoleRow::New(at));
            part.rows.extend(rows.into_iter().chain(new));
        }
        // The same also when others came or went over it, or else the nearest that is still there: the
        // next, or the one before.
        let keys: Vec<_> = part.rows.iter().map(|row| key_of(row, list)).collect();
        let stayed = list_before.as_ref().and_then(|before| {
            let before = before.as_ref().ok()?;
            let (over, rest) = rows_before.split_at(part.chosen.min(rows_before.len()));
            let its = rest.iter().chain(over.iter().rev());
            let mut its = its.filter_map(|row| key_of(row, before));
            its.find_map(|key| keys.iter().position(|it| *it == Some(key)))
        });
        // Enter opens it, so it does not leave the view when others come or go over it.
        if let Some(at) = stayed.filter(|at| *at != part.chosen) {
            part.scroll.scroll_to_item(at, ScrollStrategy::Top);
        }
        let first = || keys.iter().position(Option::is_some);
        part.chosen = stayed.or_else(first).unwrap_or(0);
    }

    fn step_role(&mut self, forward: bool, cx: &mut Context<Self>) {
        let part = &mut self.roles;
        let is_one = |at: usize| matches!(part.rows[at], RoleRow::New(_) | RoleRow::Role { .. });
        if let Some(next) = next_row(part.rows.len(), part.chosen, forward, is_one) {
            part.chosen = next;
            part.scroll.scroll_to_item(next, ScrollStrategy::Top);
            cx.notify();
        }
    }

    fn open_role_row(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let part = &self.roles;
        let (Some(row), Some(Ok(list)), Some(held)) = (part.rows.get(at), &part.list, &part.held)
        else {
            return;
        };
        let start = match row {
            RoleRow::New(folder) => RoleStart::New(list.folders[*folder].clone()),
            RoleRow::Role { at, is_wrong, .. } => {
                let folder = &list.folders[at.0];
                let role = folder.roles[at.1].clone();
                if *is_wrong {
                    let open = |it: &mut Workspace, cx: &mut Context<_>| {
                        it.open_file(&role.path, window, cx);
                    };
                    let _ = self.workspace.update(cx, open);
                    return;
                }
                RoleStart::Kept(folder.clone(), role)
            }
            RoleRow::Folder(_) | RoleRow::Note(_) => return,
        };
        let key = held.0.clone();
        let open = |it: &mut Workspace, cx: &mut Context<_>| it.open_role(&key, start, window, cx);
        let _ = self.workspace.update(cx, open);
    }

    /// The row that is shown as the one Enter opens: none while the keys go to another list.
    pub(super) fn lit_role(&self, window: &Window, cx: &App) -> Option<usize> {
        let is_elsewhere =
            self.instructions.focus.is_focused(window) || self.skills.has_keys(window, cx);
        (!is_elsewhere).then_some(self.roles.chosen)
    }

    fn render_role_row(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let row = self.roles.rows.get(index)?;
        let is_chosen = self.lit_role(window, cx) == Some(index);
        let line = |is_chosen: bool| {
            xm_theme::popup_row(is_chosen, cx)
                .id(("agents-role", index))
                .h(px(ROW_HEIGHT))
                .w_full()
                .gap_2()
        };
        let open = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
            this.roles.chosen = index;
            this.open_role_row(index, window, cx);
        });
        Some(match row {
            RoleRow::Folder(whose) => line(false)
                .cursor_default()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(colors.text_muted)
                .child(div().min_w_0().one_line(whose.clone())),
            RoleRow::Note(note) => line(false)
                .cursor_default()
                .text_color(colors.text_muted)
                .child(div().min_w_0().one_line(note.clone())),
            RoleRow::New(folder) => {
                let folder = *folder;
                line(is_chosen)
                    .debug_selector(move || format!("agents-role-new-{folder}"))
                    .text_color(colors.accent)
                    .child("New Role...")
                    .on_click(open)
            }
            RoleRow::Role {
                name,
                what,
                is_wrong,
                note,
                ..
            } => {
                let selector = format!("agents-role-{name}");
                let color = match is_wrong {
                    true => colors.notification_error,
                    false => colors.text_muted,
                };
                let its = div().flex_1().min_w_0();
                let its = its.text_size(px(12.0)).text_color(color);
                line(is_chosen)
                    .debug_selector(move || selector)
                    .child(
                        div()
                            .flex_none()
                            .max_w(gpui::relative(0.5))
                            .one_line(name.clone()),
                    )
                    .child(its.one_line(what.clone()))
                    .children(note.map(|note| small(cx).flex_none().child(note)))
                    .on_click(open)
            }
        })
    }

    /// How high a list of `count` rows is: in a low window with the search over it, as the page does
    /// not go along with the keys.
    pub(super) fn list_height(&self, count: usize) -> Pixels {
        let page = self.roles.page.bounds().size.height - px(ROW_HEIGHT * 4.0);
        let most = ((page / px(ROW_HEIGHT)) as usize).clamp(2, MOST_SEEN);
        px(ROW_HEIGHT * count.min(most) as f32)
    }

    /// The roles of `agent`, if its plugin says where they are.
    pub(super) fn render_roles(
        &mut self,
        agent: &DeclaredAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        agent.roles.as_ref()?;
        let held = self.roles.held.as_ref();
        held.filter(|it| it.0 == agent.key)?;
        let all = section(
            "Roles",
            "What the agent can start others as. There may be more that are not here, as its own.",
            cx,
        );
        let list = match self.roles.list.clone() {
            None => return Some(all.child(small(cx).child("Looking for them..."))),
            Some(Err(why)) => return Some(all.child(small(cx).child(why))),
            Some(Ok(list)) => list,
        };
        if std::mem::take(&mut self.roles.to_focus) {
            let search = self.roles.query.focus_handle(cx);
            window.defer(cx, move |window, _| search.focus(window));
            self.roles.to_place = PLACINGS;
        }
        let to_top = self.put_in_page(true, |it| &mut it.roles.to_place, cx);
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_role(true, cx),
                    "up" => this.step_role(false, cx),
                    "enter" => this.open_role_row(this.roles.chosen, window, cx),
                    _ => {}
                }
            };
        let search = xm_theme::field(cx)
            .debug_selector(|| "agents-roles-search".into())
            .on_key_down(cx.listener(keys))
            .child(self.roles.query.clone());
        let count = self.roles.rows.len();
        let nothing = (count == 0).then(|| small(cx).child("No roles found"));
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
            let rows = range.filter_map(|at| this.render_role_row(at, window, cx));
            rows.collect::<Vec<_>>()
        });
        let rows = uniform_list("agents-roles", count, rows)
            .track_scroll(self.roles.scroll.clone())
            .h(self.list_height(count));
        let doubts = self.roles.doubts.iter().take(3).map(|why| {
            div()
                .debug_selector(|| "agents-roles-doubt".into())
                .text_color(xm_theme::colors(cx).notification_warning)
                .child(format!("Some roles may not be used: {why}."))
        });
        // Whole, as the rows cut what they have.
        let chosen = match self.roles.rows.get(self.roles.chosen) {
            Some(RoleRow::Role {
                at,
                is_wrong: true,
                what,
                ..
            }) => {
                let path = &list.folders[at.0].roles[at.1].path;
                let path = seen(&recent_folder_label(path));
                Some(small(cx).child(format!("{path} {what}. It opens as a text.")))
            }
            _ => None,
        };
        Some(
            all.child(search.relative().children(to_top))
                .children(nothing)
                .child(rows)
                .children(chosen)
                .child(column(4.0).children(doubts)),
        )
    }
}

impl Workspace {
    /// Agents: Search Roles. Goes to the Agents tab, and to the search over the roles of the agent
    /// that is chosen there.
    pub fn search_agent_roles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        let tab = self.agents_tab.as_ref().and_then(|it| it.upgrade());
        if let Some(tab) = tab {
            tab.update(cx, |tab, cx| {
                tab.roles.to_focus = true;
                cx.notify();
            });
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
