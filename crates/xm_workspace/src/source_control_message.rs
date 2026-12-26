//! The message box of each repository in the Source Control view, under its row: what the user
//! writes for what is done with it, as a commit, and the button that does it (decision-99).
//!
//! The text is the model's ([`SourceControl::message`]): what is typed goes there, and what a
//! provider or another window sets there comes here. The rows of the view are all as high, so
//! a box takes as many as it needs and is drawn over them; it goes with them as they scroll.

use std::collections::HashMap;

use gpui::{
    Action, AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, MouseButton,
    SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_editor::{Editor, EditorEvent, RemoveSecondaryCursors, Underline};
use xm_icons::{Icon, icon};
use xm_scm::RepositoryId;
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_theme::OneLine;

use crate::source_control_panel::{ROW_HEIGHT, SourceControlPanel};
use crate::source_control_rows::{Row, RowKind, shown};
use crate::{ContextMenuItem, RunMainMessageAction, SourceControl};

/// How many lines of a message are shown; with more it scrolls.
const MOST_LINES: usize = 8;
/// What a box has besides the lines, in pixels: the border and the room around the text, the
/// button and what is around it.
const AROUND_TEXT: f32 = 10.0;
const BUTTON: f32 = 24.0;
const GAP: f32 = 4.0;

const FIRST_LINE_KEY: &str = "scm.message_first_line";
const FIRST_LINE: i64 = 72;

pub(crate) fn register_setting(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: FIRST_LINE_KEY.into(),
        kind: Kind::Integer { min: 0, max: 1000 },
        default: Value::Integer(FIRST_LINE),
        description:
            "How many letters the first line of the message of a commit may have: what is \
                      beyond is underlined, for many tools cut it there. With 0 none is."
                .into(),
        per_language: false,
    })
}

/// What of the first line of `text` is beyond `most` letters.
fn beyond(text: &str, most: usize) -> Option<std::ops::Range<usize>> {
    let line = text.split('\n').next().unwrap_or_default();
    let (at, _) = line.char_indices().nth(most).filter(|_| most > 0)?;
    Some(at..line.len())
}

/// Does one of the actions of the menu of a box.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = source_control, no_json)]
pub(crate) struct RunMessageAction {
    pub(crate) repository: u64,
    pub(crate) id: SharedString,
}

struct MessageBox {
    repository: RepositoryId,
    editor: Entity<Editor>,
    /// How many rows of the view it takes.
    rows: usize,
    _changed: [Subscription; 2],
}

/// Those of the view: one for each repository that is shown and has something to do with a
/// message, also if it is closed.
#[derive(Default)]
pub(crate) struct MessageBoxes {
    all: Vec<MessageBox>,
    /// Goes up when one takes more rows or less, comes or goes.
    pub(crate) version: u64,
}

impl MessageBoxes {
    /// How many rows each takes.
    pub(crate) fn rows(&self) -> HashMap<RepositoryId, usize> {
        self.all.iter().map(|it| (it.repository, it.rows)).collect()
    }

    fn editor(&self, repository: RepositoryId) -> Option<&Entity<Editor>> {
        let its = self.all.iter().find(|it| it.repository == repository);
        its.map(|it| &it.editor)
    }

    /// The repository of the one that has the keyboard, if one has.
    pub(crate) fn repository_focused(&self, window: &Window, cx: &App) -> Option<RepositoryId> {
        let mut all = self.all.iter();
        let its = all.find(|it| it.editor.focus_handle(cx).is_focused(window));
        its.map(|it| it.repository)
    }

    /// That of the one that has the keyboard, if one has.
    pub(crate) fn focused(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let mut all = self.all.iter().map(|it| it.editor.focus_handle(cx));
        all.find(|it| it.is_focused(window))
    }
}

impl SourceControlPanel {
    /// What the keys that apply only while a message is written are bound in.
    pub const MESSAGE_KEY_CONTEXT: &'static str = "SourceControlMessage";

    /// Has the boxes that there are to be, each with its text and as high as that is.
    pub(crate) fn sync_messages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.with_repositories(cx, |all, layout| {
            let model = cx.try_global::<SourceControl>();
            let ids = shown(all, &layout.hidden).into_iter();
            let ids = ids.map(|(at, _)| all[at].id);
            let with_box = ids.filter_map(|id| {
                let title = model?.message_actions(id).next()?.title.clone();
                Some((id, title, model?.message(id).to_owned()))
            });
            with_box.collect::<Vec<_>>()
        });
        let wanted = wanted.unwrap_or_default();
        let count = self.messages.all.len();
        let is_wanted = |it: &MessageBox| wanted.iter().any(|(id, ..)| *id == it.repository);
        let had_keyboard = self.messages.focused(window, cx).is_some();
        self.messages.all.retain(is_wanted);
        if had_keyboard && self.messages.focused(window, cx).is_none() {
            self.focus_handle(cx).focus(window);
        }
        let mut has_changed = self.messages.all.len() != count;
        let keys = cx.try_global::<Keymap>();
        let keys = keys.and_then(|it| it.keystrokes_for("workspace.run_main_message_action"));
        let keys = keys.map(|it| display_keystrokes(it));
        let workspace = self.workspace.upgrade();
        let project = workspace.and_then(|it| it.read(cx).settings_project.clone());
        let most: Option<i64> =
            Settings::global(cx).and_then(|it| it.read(cx).get(FIRST_LINE_KEY, project.as_deref()));
        let most = usize::try_from(most.unwrap_or(FIRST_LINE)).unwrap_or(0);
        let color = xm_theme::colors(cx).notification_warning;
        for (repository, title, text) in wanted {
            if self.messages.editor(repository).is_none() {
                let its = self.new_message(repository, window, cx);
                self.messages.all.push(its);
            }
            let mut all = self.messages.all.iter_mut();
            let its = all.find(|it| it.repository == repository);
            let its = its.expect("made above if it was not there");
            let hint = match &keys {
                Some(keys) => format!("Message ({keys}: {title})"),
                None => "Message".into(),
            };
            let rows = its.editor.update(cx, |editor, cx| {
                editor.set_placeholder(hint);
                if editor.buffer().text() != text {
                    let document = editor.document().clone();
                    document.update(cx, |document, cx| match its.rows {
                        // It is new: there is nothing to go back to.
                        0 => document.reload(&text, cx),
                        _ => {
                            let all = 0..document.buffer().len();
                            document.replace(&[(all, &text)], cx);
                        }
                    });
                }
                let long = beyond(&text, most).map(|range| Underline { range, color });
                editor.set_underlines(long.into_iter().collect(), cx);
                let lines = editor.rows_drawn(window).clamp(1, MOST_LINES);
                let text = lines as f32 * f32::from(editor.options().line_height);
                let others = AROUND_TEXT + BUTTON + 3.0 * GAP;
                let rows = ((text + others) / f32::from(ROW_HEIGHT)).ceil();
                editor.set_height(ROW_HEIGHT * rows - px(others));
                rows as usize
            });
            has_changed |= its.rows != rows;
            its.rows = rows;
        }
        if has_changed {
            self.messages.version += 1;
        }
    }

    /// Does something with the message, once the user was asked about what is not saved.
    pub(crate) fn run_message_action(
        &self,
        repository: RepositoryId,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.run_message_action(repository, id, window, cx);
        });
    }

    fn new_message(
        &self,
        repository: RepositoryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MessageBox {
        let editor = cx.new(|cx| Editor::text_box(window, cx));
        let typed = cx.subscribe(&editor, move |_, editor, event: &EditorEvent, cx| {
            if *event != EditorEvent::Edited {
                return;
            }
            let text = editor.read(cx).buffer().text();
            let model = cx.default_global::<SourceControl>();
            if model.message(repository) != text {
                model.write_message(repository, &text);
            }
        });
        MessageBox {
            repository,
            // It may be higher now, also for being drawn at another width.
            _changed: [typed, cx.observe(&editor, |_, _, cx| cx.notify())],
            editor,
            rows: 0,
        }
    }

    /// The boxes in view, each where the rows that it is over are.
    pub(crate) fn render_messages(
        &self,
        rows: &[Row],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let first = rows.iter().enumerate();
        let first = first.filter(|(_, row)| row.kind == RowKind::Message(0));
        let places = self.with_repositories(cx, |all, _| {
            let places = first.map(|(at, row)| (at, row.depth, all[row.repository].id));
            places.collect::<Vec<_>>()
        });
        let places = places.unwrap_or_default();
        for its in &self.messages.all {
            // Its repository was closed: what has the keyboard has to be drawn.
            let is_shown = places.iter().any(|(.., id)| *id == its.repository);
            if !is_shown && its.editor.focus_handle(cx).is_focused(window) {
                self.focus_handle(cx).focus(window);
            }
        }
        let list = self.scroll_handle.0.borrow().base_handle.clone();
        let (scrolled, height) = (list.offset().y, list.bounds().size.height);
        let mut drawn = Vec::new();
        for (index, depth, repository) in places {
            let mut all = self.messages.all.iter();
            let Some(its) = all.find(|it| it.repository == repository) else {
                continue;
            };
            let top = ROW_HEIGHT * index as f32 + scrolled;
            let its_height = ROW_HEIGHT * its.rows as f32;
            let is_in_view = top + its_height > px(0.0) && (top < height || height == px(0.0));
            if is_in_view || its.editor.focus_handle(cx).is_focused(window) {
                let left = px(8.0 + 12.0 * depth as f32);
                let its = self.render_message(its, window, cx);
                let its = its.absolute().top(top).h(its_height).left(left).right_2();
                drawn.push(its.into_any_element());
            }
        }
        if !self.messages.all.is_empty() {
            // The list may be of another height as it is laid out, or go somewhere else: to a
            // row, or back from its end.
            let id = cx.entity_id();
            let check = move |_, _: &mut Window, cx: &mut App| {
                if (list.offset().y, list.bounds().size.height) != (scrolled, height) {
                    cx.defer(move |cx| cx.notify(id));
                }
            };
            drawn.push(canvas(check, |_, _, _, _| {}).into_any_element());
        }
        drawn
    }

    fn render_message(
        &self,
        its: &MessageBox,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let colors = xm_theme::colors(cx);
        let repository = its.repository;
        let model = cx.try_global::<SourceControl>();
        let actions = model
            .into_iter()
            .flat_map(|it| it.message_actions(repository));
        let actions = actions.map(|it| (it.id.clone(), it.title.clone()));
        let actions: Vec<_> = actions.collect();
        let is_used = model.is_some_and(|it| it.is_message_used(repository));
        let has_keyboard = its.editor.focus_handle(cx).is_focused(window);
        let name = |what: &str| format!("source-control-message-{what}-{}", repository.0);

        let field = div()
            .debug_selector(|| name("text"))
            .key_context(Self::MESSAGE_KEY_CONTEXT)
            .flex_1()
            .min_h_0()
            .px_2()
            .py(px(4.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(match has_keyboard {
                true => colors.accent,
                false => colors.surface_border,
            })
            .bg(colors.input_background)
            .child(its.editor.clone());
        let field = field.on_action(cx.listener(|this, _: &RemoveSecondaryCursors, window, cx| {
            // Escape, with only one cursor: back to the rows.
            this.focus_handle(cx).focus(window);
        }));
        let main = actions.first().cloned();
        let field = field.on_action(cx.listener({
            let main = main.clone();
            move |this, _: &RunMainMessageAction, window, cx| {
                if let Some((id, _)) = &main {
                    this.run_message_action(repository, id, window, cx);
                }
            }
        }));

        let part = |what: &str| {
            let name = name(what);
            let part = div().id(SharedString::from(name.clone()));
            let part = part.debug_selector(|| name).h_full().flex();
            let part = part.items_center().justify_center();
            match is_used {
                true => part.opacity(0.5),
                false => part.cursor_pointer().hover(|it| it.opacity(0.85)),
            }
        };
        let run = main.map(|(id, title)| {
            let run = part("run").flex_1().min_w_0().px_2();
            let title = div().flex_1().min_w_0().text_center().one_line(title);
            run.child(title)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.run_message_action(repository, &id, window, cx);
                }))
        });
        let others = (actions.len() > 1).then(|| {
            let mark = icon(Icon::ChevronDown, px(14.0), colors.button_foreground);
            let others = part("more").w(px(24.0)).flex_none().border_l_1();
            let others = others.border_color(colors.button_foreground.opacity(0.3));
            let actions = actions[1..].to_vec();
            others
                .child(mark)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let items = actions.iter().filter(|_| !is_used).map(|(id, title)| {
                        let (repository, id) = (repository.0, id.clone());
                        ContextMenuItem::new(title.clone(), RunMessageAction { repository, id })
                    });
                    this.show_menu(items.collect(), event.position(), window, cx);
                }))
        });
        let buttons = div()
            .flex_none()
            .h(px(BUTTON))
            .flex()
            .rounded(px(5.0))
            .overflow_hidden()
            .bg(colors.button_background)
            .text_color(colors.button_foreground)
            .children(run)
            .children(others);
        let stop = |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .py(px(GAP))
            .cursor_default()
            // A press here is not of the view, which would take the keyboard.
            .on_mouse_down(MouseButton::Left, stop)
            .on_mouse_down(MouseButton::Right, stop)
            .child(field)
            .child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use xm_scm::{ChangeGroup, ChangedFile, FileState, RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};
    use crate::{ActionOn, ActionRun, ProviderAction, SidePanelRegistry};

    /// What `acme` says of a repository.
    fn say(id: u64, offers: &[&str], cx: &mut VisualTestContext) {
        let info = RepositoryInfo {
            name: format!("r{id}"),
            kind: RepositoryKind::Main,
            parent: None,
            head: None,
            watched: Vec::new(),
            offers: offers.iter().map(ToString::to_string).collect(),
            base: None,
            versions: Vec::new(),
            history: None,
        };
        let file = |path: &str| ChangedFile {
            path: path.into(),
            state: FileState::Modified,
            original_path: None,
        };
        let group = ChangeGroup {
            id: "changes".into(),
            label: "Changes".into(),
            files: vec![file("a"), file("b")],
            compare: None,
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_info("acme", RepositoryId(id), info));
            assert!(all.set_changes("acme", RepositoryId(id), vec![group]));
        });
    }

    #[gpui::test]
    fn a_message_is_written_and_something_is_done_with_it(cx: &mut TestAppContext) {
        let folder = TestFolder::new("message-box", &["w/one/.deck", "w/two/.deck"]);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| {
            cx.bind_keys([gpui::KeyBinding::new(
                "cmd-enter",
                RunMainMessageAction,
                Some(SourceControlPanel::MESSAGE_KEY_CONTEXT),
            )]);
            let panels = cx.global_mut::<SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            panels
                .register(id, "Changes", Icon::GitBranch, build)
                .unwrap();
            let asked = deck_provider("acme", &home, cx);
            let action = |id: &str, title: &str, on, when_offered| ProviderAction {
                id: id.to_owned().into(),
                title: title.to_owned().into(),
                on,
                groups: Vec::new(),
                button: None,
                names: Vec::new(),
                opens: false,
                when_offered,
                of_file: false,
            };
            let actions = vec![
                action("pull", "Pull", ActionOn::Repository, false),
                action("go-on", "Continue", ActionOn::Message, true),
                action("commit", "Commit", ActionOn::Message, false),
                action("amend", "Amend", ActionOn::Message, false),
            ];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
            asked
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        wait_until(&workspace, "both", cx, &|_| asked.borrow().len() == 2);
        say(1, &[], cx);
        say(2, &["go-on"], cx);
        cx.run_until_parked();
        asked.take();
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let view = workspace.active_panel_view(window, cx).unwrap();
            view.downcast::<SourceControlPanel>().unwrap()
        });
        let click = |name: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"));
            cx.simulate_click(at.center(), Modifiers::default());
            cx.run_until_parked();
        };
        let written = |id: u64, cx: &mut VisualTestContext| {
            cx.read(|cx| {
                cx.global::<SourceControl>()
                    .message(RepositoryId(id))
                    .to_owned()
            })
        };
        // The rows that the first box takes, and all of them but those.
        let rows = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            panel.read_with(cx, |panel, cx| {
                let rows = panel.row_texts(cx).into_iter();
                let (boxes, others): (Vec<_>, Vec<_>) =
                    rows.partition(|it| it.contains("message "));
                let of_first = panel.messages.all[0].rows;
                assert_eq!(
                    boxes.len(),
                    panel.messages.all.iter().map(|it| it.rows).sum::<usize>()
                );
                let others = others.iter().map(|it| it.trim().to_owned());
                (of_first, others.collect::<Vec<_>>())
            })
        };
        let all = [
            "r1",
            "Changes 2",
            "M a",
            "M b",
            "r2",
            "Changes 2",
            "M a",
            "M b",
        ];
        let (low, others) = rows(cx);
        assert_eq!(others, all);

        // It grows with what is typed, whose keys are not those of the view.
        click("source-control-message-text-1", cx);
        cx.simulate_input("First");
        cx.simulate_keystrokes("enter enter");
        cx.simulate_input("More");
        cx.simulate_keystrokes("up up left");
        assert_eq!(written(1, cx), "First\n\nMore");
        let (high, others) = rows(cx);
        assert!(high > low, "{high} {low}");
        assert_eq!(others, all);
        // Up to a point.
        cx.simulate_input(&"\n".repeat(50));
        let (highest, _) = rows(cx);
        assert!(highest < 14, "{highest}");
        cx.update(|_, cx| {
            let model = cx.global_mut::<SourceControl>();
            model.set_message("acme", RepositoryId(1), "First", None);
        });
        assert_eq!(rows(cx).0, low);

        // Where the first line gets too long is shown.
        assert_eq!(beyond("eñe\nlonger", 3), None);
        assert_eq!(beyond("eñes y\nlonger", 3), Some(4..7));
        assert_eq!(beyond("eñes", 0), None);
        let long = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            panel.read_with(cx, |it, cx| {
                let its = it.messages.all[0].editor.read(cx).underlines();
                let its = its.iter().map(|it| (it.range.start, it.range.end));
                its.collect::<Vec<_>>()
            })
        };
        assert!(long(cx).is_empty());
        cx.simulate_input(&"n".repeat(70));
        assert_eq!(long(cx), [(72, 75)]);
        cx.simulate_keystrokes("backspace backspace backspace");
        assert!(long(cx).is_empty());

        // What is pasted has the line breaks of the box; as much as fits is in view.
        let scrolled = |cx: &mut VisualTestContext| {
            panel.read_with(cx, |it, cx| it.messages.all[0].editor.read(cx).scrolled().y)
        };
        cx.simulate_keystrokes("cmd-a");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("a\r\nb\rc".into()));
        cx.dispatch_action(xm_editor::Paste);
        cx.run_until_parked();
        assert_eq!(written(1, cx), "a\nb\nc");
        assert_eq!(scrolled(cx), px(0.0));
        cx.update(|_, cx| {
            let model = cx.global_mut::<SourceControl>();
            model.set_message("acme", RepositoryId(1), "First", Some("a\r\nb\nc"));
        });
        assert_eq!((rows(cx).0, written(1, cx)), (low, "First".into()));

        // The main action, once until it ends; and the button of the other box is another.
        cx.simulate_keystrokes("cmd-enter cmd-enter");
        click("source-control-message-run-1", cx);
        click("source-control-message-run-2", cx);
        let expected = [
            r#"run 1 commit in 1 with "First""#,
            r#"run 2 go-on in 2 with """#,
        ];
        assert_eq!(asked.take(), expected);
        cx.update(|_, cx| {
            crate::finish_repository_action("acme", ActionRun(1), None, cx);
        });
        // The others are in a menu.
        click("source-control-message-more-1", cx);
        let labels = panel.read_with(cx, |panel, cx| panel.menu_labels(cx));
        assert_eq!(labels.unwrap(), ["Amend"]);
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(asked.take(), [r#"run 3 amend in 1 with "First""#]);
        cx.update(|_, cx| {
            crate::finish_repository_action("acme", ActionRun(3), None, cx);
        });
        // With the pointer too, where the menu hangs over the editors.
        click("source-control-message-more-1", cx);
        cx.run_until_parked();
        let item = cx.debug_bounds("menu-item-0").unwrap();
        let view = cx.debug_bounds("source-control-row-0").unwrap().right();
        let over = gpui::point(item.right() - px(2.0), item.center().y);
        assert!(over.x > view + px(50.0), "{item:?} beside {view:?}");
        cx.simulate_click(over, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(asked.take(), [r#"run 4 amend in 1 with "First""#]);

        // Those whose box is drawn.
        let boxes = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            panel.read_with(cx, |panel, cx| {
                let rows = panel.rows(cx);
                let first = rows.iter().filter(|row| row.kind == RowKind::Message(0));
                let its = |all: &[&xm_scm::Repository], _: &_| -> Vec<u64> {
                    first.map(|row| all[row.repository].id.0).collect()
                };
                panel.with_repositories(cx, its).unwrap()
            })
        };
        // The arrows go over the boxes.
        click("source-control-row-0", cx);
        let selected = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let rows = panel.read_with(cx, |panel, cx| panel.row_texts(cx));
            rows.iter()
                .find_map(|it| it.trim().strip_prefix("> ").map(ToOwned::to_owned))
        };
        cx.simulate_keystrokes("right down");
        assert_eq!(selected(cx).unwrap(), "Changes 2");
        cx.simulate_keystrokes("up");
        assert_eq!(selected(cx).unwrap(), "r1");
        // One that is closed has none, and it is there again as it was; the keyboard is not lost.
        click("source-control-message-text-1", cx);
        panel.update(cx, |panel, cx| {
            let rows = panel.rows(cx);
            panel.set_open(&rows[0], false, cx);
        });
        assert_eq!(boxes(cx), [2]);
        let has_keyboard =
            panel.update_in(cx, |it, window, cx| it.focus_handle(cx).is_focused(window));
        assert!(has_keyboard);
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        click("source-control-message-text-1", cx);
        cx.simulate_keystrokes("cmd-down");
        cx.simulate_input("!");
        assert_eq!(written(1, cx), "First!");
        // Escape goes back to the rows.
        let has_keyboard = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            panel.update_in(cx, |it, window, cx| it.focus_handle(cx).is_focused(window))
        };
        assert!(!has_keyboard(cx));
        cx.dispatch_action(RemoveSecondaryCursors);
        assert!(has_keyboard(cx));
        // The row that was selected is gone: what is over it is, and not a message.
        cx.simulate_keystrokes("up down down");
        assert_eq!(selected(cx).unwrap(), "M a");
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_changes("acme", RepositoryId(1), Vec::new()));
        });
        assert_eq!(selected(cx).unwrap(), "r2");
        click("source-control-message-text-1", cx);

        // Where nothing is done with a message there is no box; it had the keyboard.
        cx.update(|_, cx| {
            cx.global_mut::<SourceControl>()
                .set_actions("acme", Vec::new())
        });
        assert!(boxes(cx).is_empty());
        assert!(has_keyboard(cx));
    }

    #[gpui::test]
    fn a_box_goes_with_the_rows_as_they_scroll(cx: &mut TestAppContext) {
        let folder = TestFolder::new("message-scroll", &["w/.deck"]);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| {
            let panels = cx.global_mut::<SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            panels
                .register(id, "Changes", Icon::GitBranch, build)
                .unwrap();
            let asked = deck_provider("acme", &home, cx);
            let commit = ProviderAction {
                id: "commit".into(),
                title: "Commit".into(),
                on: ActionOn::Message,
                groups: Vec::new(),
                button: None,
                names: Vec::new(),
                opens: false,
                when_offered: false,
                of_file: false,
            };
            let model = cx.global_mut::<SourceControl>();
            model.set_actions("acme", vec![commit]);
            asked
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        cx.simulate_resize(gpui::size(px(1200.0), px(500.0)));
        wait_until(&workspace, "it", cx, &|_| !asked.borrow().is_empty());
        say(1, &[], cx);
        let files = (0..100).map(|at| ChangedFile {
            path: format!("f{at:03}"),
            state: FileState::Modified,
            original_path: None,
        });
        let group = ChangeGroup {
            id: "changes".into(),
            label: "Changes".into(),
            files: files.collect(),
            compare: None,
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_changes("acme", RepositoryId(1), vec![group]));
        });
        cx.run_until_parked();
        let place = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let of = |name, cx: &mut VisualTestContext| cx.debug_bounds(name).unwrap().top();
            of("source-control-message-text-1", cx) - of("source-control-row-0", cx)
        };
        let first = place(cx);
        assert!(first > px(0.0));
        let at = cx.debug_bounds("source-control-row-0").unwrap().center();
        cx.simulate_click(at, Modifiers::default());
        // Out of view and back with the keys, which move the list as it is drawn.
        for _ in 0..60 {
            cx.simulate_keystrokes("down");
        }
        cx.run_until_parked();
        for _ in 0..60 {
            cx.simulate_keystrokes("up");
        }
        assert_eq!(place(cx), first);
        let at = cx
            .debug_bounds("source-control-message-text-1")
            .unwrap()
            .center();
        cx.simulate_click(at, Modifiers::default());
        cx.simulate_input("here");
        let written = cx.read(|cx| {
            cx.global::<SourceControl>()
                .message(RepositoryId(1))
                .to_owned()
        });
        assert_eq!(written, "here");
    }
}
