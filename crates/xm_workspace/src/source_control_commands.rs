//! What a provider of source control can do to a repository, to its groups and with its
//! message, as commands: in the palette with the name of the provider (Git: Fetch), and with a
//! key if the user gives one. Those on files, lines or the history need something chosen, and
//! are only where that is.
//!
//! One is done to the repository that has the keyboard in the Changes view, or to that of the
//! file at hand, or to the only one the window has. With several, and none of those, the user
//! chooses.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{Action, App, Context, Div, SharedString, Window, prelude::*};
use xm_actions::ActionRegistry;
use xm_scm::{Repository, RepositoryId};

use crate::source_control_actions::{begin, is_for, is_offered};
use crate::source_control_rows::info;
use crate::{
    ActionOn, ActionTarget, CommandPalette, PaletteEvent, ProviderAction, SourceControl,
    SourceControlPanel, Workspace,
};

/// Does what a provider can do, by its name for it.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = source_control, no_json)]
pub struct RunProviderAction {
    owner: String,
    on: ActionOn,
    id: SharedString,
}

impl RunProviderAction {
    /// The command for an action of `owner`, if there is one.
    fn of(owner: &str, action: &ProviderAction) -> Option<(String, Self)> {
        let on = match action.on {
            ActionOn::Repository => "repository",
            ActionOn::Group => "group",
            ActionOn::Message => "message",
            _ => return None,
        };
        let command = Self {
            owner: owner.to_owned(),
            on: action.on,
            id: action.id.clone(),
        };
        Some((format!("{owner}.scm.{on}.{}", action.id), command))
    }
}

/// The ids of the commands of a provider.
pub fn provider_commands(owner: &str, cx: &App) -> Vec<String> {
    let all = cx.try_global::<SourceControl>();
    let actions = all.map_or(&[][..], |it| it.actions_of(owner));
    let commands = actions.iter();
    let commands = commands.filter_map(|it| RunProviderAction::of(owner, it));
    commands.map(|(id, _)| id).collect()
}

/// Makes commands of what a provider can do. Whoever does it takes them away, by their ids
/// ([`provider_commands`]), before the provider goes.
pub fn register_provider_commands(owner: &str, cx: &mut App) {
    let all = cx.default_global::<SourceControl>();
    let name = all.provider_name(owner).unwrap_or(owner).to_owned();
    let actions = all.actions_of(owner).to_vec();
    let registry = cx.default_global::<ActionRegistry>();
    for action in actions {
        if let Some((id, command)) = RunProviderAction::of(owner, &action) {
            let title = format!("{name}: {}", action.title);
            if let Err(error) = registry.register(id, title, command) {
                eprintln!("xmide: [{owner}] {error}");
            }
        }
    }
}

/// What a command does in a repository now: the title of the action, and the groups it is for.
/// `None` if it cannot be done.
fn done_in(
    command: &RunProviderAction,
    repository: &Repository,
    all: &SourceControl,
) -> Option<(SharedString, Vec<ActionTarget>)> {
    let mut actions = all.actions_of(&command.owner).iter();
    let action = actions.find(|it| it.on == command.on && it.id == command.id)?;
    let mut targets = Vec::new();
    if action.on == ActionOn::Group {
        let groups = repository.groups.iter();
        let groups = groups.filter(|it| is_for(action, it) && !it.files.is_empty());
        targets.extend(groups.map(|it| ActionTarget {
            group: it.id.clone(),
            files: Vec::new(),
            lines: None,
            items: Vec::new(),
        }));
    }
    let has_some = action.on != ActionOn::Group || !targets.is_empty();
    // It is known what it is, and so it is shown.
    let can_be = has_some && info(repository).is_some() && is_offered(action, repository);
    can_be.then(|| (action.title.clone(), targets))
}

/// Whether a command waits for what runs in a repository: itself, or what else is done with
/// the message.
fn is_busy(command: &RunProviderAction, repository: RepositoryId, all: &SourceControl) -> bool {
    match command.on {
        ActionOn::Message => all.is_message_used(repository),
        ActionOn::Group => all.is_running_on_groups(repository, &command.id),
        _ => all.is_running(repository, &command.id),
    }
}

/// The owner of a repository, and its id.
type Its = (Arc<str>, RepositoryId);

/// What the commands are done to, as it is when the user asks for one: a popup to choose it
/// in takes the keyboard.
#[derive(Default)]
pub(crate) struct Aim {
    /// The repository that has the keyboard in the Changes view, then that of the active tab.
    at_hand: Vec<Its>,
    /// Those of the window.
    all: Vec<Its>,
}

/// Where a command can be done.
struct Among<'a> {
    repositories: Vec<&'a Repository>,
    /// It is known to which: there is one at most.
    is_known: bool,
    /// The window has others of the provider.
    has_others: bool,
}

impl Workspace {
    pub(crate) fn provider_aim(&self, window: &Window, cx: &App) -> Aim {
        let its = |it: &Repository| (it.owner.clone(), it.id);
        let panel = self.panel_view(SourceControlPanel::ID).cloned();
        let panel = panel.and_then(|it| it.downcast::<SourceControlPanel>().ok());
        let with_keyboard = panel.and_then(|panel| {
            let panel = panel.read(cx);
            let mut all = self.repositories(cx);
            all.find(|it| panel.has_keyboard_in(it, window, cx))
        });
        let file = self.file_at_hand(cx);
        let of_file = file.and_then(|it| self.repository_of(&it, cx));
        Aim {
            at_hand: with_keyboard.into_iter().chain(of_file).map(its).collect(),
            all: self.repositories(cx).map(its).collect(),
        }
    }

    /// The repositories a command can be done to now, of those there were.
    fn repositories_for<'a>(
        &'a self,
        command: &RunProviderAction,
        aim: &Aim,
        cx: &'a App,
    ) -> Among<'a> {
        let is_its = |it: &&Its| *it.0 == *command.owner;
        let at_hand = aim.at_hand.iter().find(is_its);
        let all: Vec<_> = aim.all.iter().filter(is_its).collect();
        let has_others = all.len() > 1;
        let among = at_hand.map_or(all, |it| vec![it]);
        let model = cx.try_global::<SourceControl>();
        let repositories = self.repositories(cx).filter(|repository| {
            among.iter().any(|(_, id)| *id == repository.id)
                && model.is_some_and(|it| done_in(command, repository, it).is_some())
        });
        Among {
            repositories: repositories.collect(),
            is_known: among.len() < 2,
            has_others,
        }
    }

    /// For the popup that opens: the ids of the commands of providers that nothing can be done
    /// with now, and what the others are called where it is to be said to which of several
    /// repositories they are done.
    pub(crate) fn provider_commands_here(
        &self,
        cx: &App,
    ) -> (Vec<SharedString>, HashMap<SharedString, SharedString>) {
        let (mut left_out, mut titles) = (Vec::new(), HashMap::new());
        let Some(model) = cx.try_global::<SourceControl>() else {
            return (left_out, titles);
        };
        let all = cx.try_global::<ActionRegistry>();
        for entry in all.into_iter().flat_map(|it| it.iter()) {
            let command = entry.build();
            let Some(command) = command.as_any().downcast_ref::<RunProviderAction>() else {
                continue;
            };
            let among = self.repositories_for(command, &self.palette_aim, cx);
            let mut free = among.repositories.iter();
            if free.all(|it| is_busy(command, it.id, model)) {
                left_out.push(entry.id().clone());
            } else if among.is_known && among.has_others {
                let name = name_of(among.repositories[0]);
                let title = format!("{} ({name})", entry.title());
                titles.insert(entry.id().clone(), title.into());
            }
        }
        (left_out, titles)
    }

    /// Makes `root` handle the commands of the providers. The key of one that cannot be done
    /// is left to whoever else has it.
    pub(crate) fn handle_provider_commands(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(
            cx.listener(|this, command: &RunProviderAction, window, cx| {
                let aim = this.provider_aim(window, cx);
                if !this.do_provider_command(command, &aim, window, cx) {
                    cx.propagate();
                }
            }),
        )
    }

    /// Does a command, or asks to which repository. Whether there is one it can be done to,
    /// also if it has to wait there: nothing happens then.
    pub(crate) fn do_provider_command(
        &mut self,
        command: &RunProviderAction,
        aim: &Aim,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let among = self.repositories_for(command, aim, cx);
        match &among.repositories[..] {
            [] => return false,
            [one] if among.is_known => {
                let one = one.id;
                self.run_provider_action(command, one, window, cx);
            }
            several => {
                let row = |it: &&Repository| {
                    let folder = it.root.display().to_string();
                    (it.id.0.to_string().into(), name_of(it), folder.into())
                };
                let rows = several.iter().map(row).collect();
                self.ask_repository(command.clone(), rows, window, cx);
            }
        }
        true
    }

    /// Lets the user choose the repository, each an id, its name and its folder.
    fn ask_repository(
        &mut self,
        command: RunProviderAction,
        rows: Vec<(SharedString, SharedString, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = cx.default_global::<SourceControl>();
        let mut actions = all.actions_of(&command.owner).iter();
        let action = actions.find(|it| it.on == command.on && it.id == command.id);
        let title = action.map(|it| it.title.trim_end_matches(['.', '…']).to_owned());
        let placeholder = format!("{} in which repository", title.unwrap_or_default());
        self.keep_focus_inside_tab(window, cx);
        // In the window of a dock, if it is asked there.
        let its = window.window_handle();
        let of_dock = self.dock_windows.iter().any(|(_, window)| *window == its);
        self.palette_from = of_dock.then(|| (its, window.focused(cx)));
        let picker = cx.new(|cx| CommandPalette::pick_with_details(rows, placeholder, window, cx));
        let chosen = cx.subscribe_in(&picker, window, move |this, _, event, window, cx| {
            this.close_command_palette(window, cx);
            if let PaletteEvent::Confirmed(id) = event
                && let Ok(id) = id.parse()
            {
                this.run_provider_action(&command, RepositoryId(id), window, cx);
            }
        });
        self.show_picker(picker, chosen, cx);
    }

    /// Nothing happens if it cannot be done there any more.
    fn run_provider_action(
        &mut self,
        command: &RunProviderAction,
        repository: RepositoryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = cx.default_global::<SourceControl>();
        let its = all.repositories().get(repository);
        let Some((title, targets)) = its.and_then(|it| done_in(command, it, all)) else {
            return;
        };
        // A key that is held says it many times.
        if is_busy(command, repository, all) {
            return;
        }
        if command.on == ActionOn::Message {
            return self.run_message_action(repository, &command.id, window, cx);
        }
        let what = (command.id.clone(), title);
        begin(repository, command.owner.clone(), what, targets, None, cx);
    }
}

fn name_of(repository: &Repository) -> SharedString {
    let name = info(repository).map(|it| it.name.clone());
    name.unwrap_or_default().into()
}

#[cfg(test)]
mod tests {
    use gpui::{Focusable, TestAppContext, VisualTestContext};
    use xm_actions::Keymap;
    use xm_scm::{ChangeGroup, ChangedFile, FileState, RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::SidePanelRegistry;
    use crate::activity_bar::PanelDock;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};

    #[gpui::test]
    fn what_a_provider_can_do_is_in_the_palette_for_the_repository_at_hand(
        cx: &mut TestAppContext,
    ) {
        let files = ["w/one/.deck", "w/one/a", "w/two/.deck", "w/two/b", "w/c"];
        let folder = TestFolder::new("scm-commands", &files);
        let home = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| deck_provider("acme", &home, cx));
        let action = |id: &str, on, groups: &[&str], when_offered| ProviderAction {
            id: id.to_owned().into(),
            title: format!("The {id}...").into(),
            on,
            groups: groups.iter().map(ToString::to_string).collect(),
            button: None,
            names: Vec::new(),
            opens: false,
            when_offered,
            of_file: false,
        };
        cx.update(|_, cx| {
            let actions = vec![
                action("fetch", ActionOn::Repository, &[], false),
                action("abort", ActionOn::Repository, &[], true),
                action("stage", ActionOn::Group, &["changes", "new"], false),
                action("stage", ActionOn::Files, &[], false),
                action("drop", ActionOn::Group, &["staged"], false),
                action("commit", ActionOn::Message, &[], false),
            ];
            let all = cx.global_mut::<SourceControl>();
            all.set_actions("acme", actions);
            register_provider_commands("acme", cx);
            let panels = cx.global_mut::<SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            let icon = xm_icons::Icon::GitBranch;
            panels.register(id, "Changes", icon, build).unwrap();
            let commands = provider_commands("acme", cx);
            let all = ["repository.fetch", "repository.abort", "group.stage"];
            let all = all.into_iter().chain(["group.drop", "message.commit"]);
            let all: Vec<_> = all.map(|it| format!("acme.scm.{it}")).collect();
            assert_eq!(commands, all);
            cx.update_global::<Keymap, _>(|keymap, cx| {
                let id = "acme.scm.group.stage";
                let command = cx.global::<ActionRegistry>().get(id).unwrap().build();
                keymap.bind_unused("cmd-alt-y", id, command, cx).unwrap();
            });
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        wait_until(&workspace, "both", cx, &|_| asked.borrow().len() == 2);
        asked.take();

        // What the palette has for what is typed, or what it asks; it stays open.
        let rows = |cx: &mut VisualTestContext| -> Vec<String> {
            workspace.read_with(cx, |workspace, cx| {
                let palette = workspace.command_palette.as_ref();
                let rows = palette.map(|(it, _)| it.read(cx));
                let rows = rows.into_iter().flat_map(|it| it.rows());
                rows.map(ToString::to_string).collect()
            })
        };
        let find = |text: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("cmd-shift-p");
            cx.simulate_input(text);
            rows(cx)
        };
        // Its provider said nothing of them yet.
        assert!(find("Decks: The", cx).is_empty());
        cx.simulate_keystrokes("escape");
        for (id, name, offers) in [(1, "one", vec!["abort".to_owned()]), (2, "two", Vec::new())] {
            let info = RepositoryInfo {
                name: name.into(),
                kind: RepositoryKind::Main,
                parent: None,
                head: None,
                watched: Vec::new(),
                offers,
                base: None,
                versions: Vec::new(),
                history: None,
            };
            let group = |id: &str, count| ChangeGroup {
                id: id.into(),
                label: id.into(),
                files: vec![
                    ChangedFile {
                        path: "a".into(),
                        state: FileState::Modified,
                        original_path: None,
                    };
                    count
                ],
                compare: None,
            };
            let groups = vec![group("changes", 1), group("new", 1), group("staged", 0)];
            cx.update(|_, cx| {
                let all = cx.global_mut::<SourceControl>().repositories_mut();
                assert!(all.set_info("acme", RepositoryId(id), info));
                assert!(all.set_changes("acme", RepositoryId(id), groups));
            });
        }
        let open = |name: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(home.join(name), window, cx);
            });
            cx.run_until_parked();
        };

        // That of the file, which can do less than the other. Nothing is staged.
        open("w/two/b", cx);
        let mut all = find("Decks: The", cx);
        all.sort_unstable();
        let two = ["commit", "fetch", "stage"].map(|it| format!("Decks: The {it}... (two)"));
        assert_eq!(all, two);
        cx.simulate_keystrokes("escape");
        find("Decks: The fetch", cx);
        cx.simulate_keystrokes("enter");
        // Not again while it runs.
        assert!(find("Decks: The fetch", cx).is_empty());
        cx.simulate_keystrokes("escape");
        open("w/one/a", cx);
        assert_eq!(find("Decks: The abort", cx), ["Decks: The abort... (one)"]);
        cx.simulate_keystrokes("enter");
        // By its key, for all its groups that have files; once while it runs.
        cx.simulate_keystrokes("cmd-alt-y cmd-alt-y");
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>();
            all.write_message(RepositoryId(1), "Done");
        });
        find("Decks: The commit", cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(
            asked.take(),
            [
                "run 1 fetch in 2",
                "run 2 abort in 1",
                "run 3 stage in 1 changes[] new[]",
                "run 4 commit in 1 with \"Done\"",
            ]
        );
        // Not while something is done with it.
        assert!(find("Decks: The commit", cx).is_empty());
        cx.simulate_keystrokes("escape");

        let end = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                for run in 1..20 {
                    crate::finish_repository_action("acme", crate::ActionRun(run), None, cx);
                }
            });
        };
        end(cx);

        // In the Changes view that with the keyboard, whatever file is active.
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            let view = workspace.active_panel_view(window, cx).unwrap();
            view.downcast::<SourceControlPanel>().unwrap()
        });
        cx.simulate_resize(gpui::size(gpui::px(1200.0), gpui::px(800.0)));
        let click = |name: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"));
            cx.simulate_click(at.center(), gpui::Modifiers::default());
            cx.run_until_parked();
        };
        click("source-control-message-text-2", cx);
        let commit = find("Decks: The commit", cx);
        assert_eq!(commit, ["Decks: The commit... (two)"]);
        cx.simulate_keystrokes("enter");
        click("source-control-message-text-2", cx);
        cx.simulate_keystrokes("cmd-alt-y");
        // That of the box waits while one runs with it: the key is for no one else.
        let is_taken = workspace.update_in(cx, |workspace, window, cx| {
            let command = cx.global::<ActionRegistry>().get("acme.scm.message.commit");
            let command = command.unwrap().build();
            let command = command.as_any().downcast_ref().unwrap();
            let aim = workspace.provider_aim(window, cx);
            workspace.do_provider_command(command, &aim, window, cx)
        });
        assert!(is_taken);
        end(cx);
        // And that of the row that is selected.
        cx.update(|window, cx| panel.focus_handle(cx).focus(window));
        cx.simulate_keystrokes(&["down"; 20].join(" "));
        cx.simulate_keystrokes("cmd-alt-y");
        end(cx);
        assert_eq!(
            asked.take(),
            [
                "run 5 commit in 2 with \"\"",
                "run 6 stage in 2 changes[] new[]",
                "run 7 stage in 2 changes[] new[]",
            ]
        );

        // A file of neither: the user chooses, among those where it can be done.
        open("w/c", cx);
        find("Decks: The stage", cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(rows(cx), ["one", "two"]);
        cx.simulate_input("two");
        cx.simulate_keystrokes("enter");
        find("Decks: The abort", cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(rows(cx), ["one"]);
        cx.simulate_keystrokes("escape");
        assert!(rows(cx).is_empty());
        assert_eq!(asked.take(), ["run 8 stage in 2 changes[] new[]"]);

        end(cx);

        // The same in the window of the dock with the view, where it is asked too.
        let main = cx.update(|window, _| window.window_handle());
        workspace.update_in(cx, |it, window, cx| it.pop_out_side_dock(window, cx));
        cx.run_until_parked();
        let its = workspace.read_with(cx, |it, _| it.dock_window(PanelDock::Side));
        let mut dock = VisualTestContext::from_window(its.unwrap(), cx);
        dock.run_until_parked();
        dock.simulate_keystrokes("cmd-alt-y");
        assert_eq!(rows(&mut dock), ["one", "two"]);
        dock.simulate_input("one");
        dock.simulate_keystrokes("enter");
        assert_eq!(asked.take(), ["run 9 stage in 1 changes[] new[]"]);
        let cx = &mut VisualTestContext::from_window(main, cx);
        end(cx);

        // One goes while the user looks for the command: it is still to be said to which.
        find("Decks: The stage", cx);
        std::fs::remove_file(home.join("w/one/.deck")).unwrap();
        wait_until(&workspace, "one alone", cx, &|cx| {
            workspace.read_with(cx, |it, cx| it.repositories(cx).count() == 1)
        });
        asked.take();
        cx.simulate_keystrokes("enter");
        assert_eq!(rows(cx), ["two"]);
        cx.simulate_keystrokes("escape");
        assert!(asked.take().is_empty());
        // The only one, also from a file that is not in it.
        assert_eq!(find("Decks: The stage", cx), ["Decks: The stage..."]);
        cx.simulate_keystrokes("enter");
        assert_eq!(asked.take(), ["run 10 stage in 2 changes[] new[]"]);
    }
}
