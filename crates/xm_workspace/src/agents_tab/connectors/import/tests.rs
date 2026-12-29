use std::fs;

use gpui::TestAppContext;

use super::super::tests::{Page, program};
use super::*;
use crate::agents::tests::remove_machine;
use crate::agents_tab::import::NOT_YET;
use crate::agents_tab::tests::click;

impl Page<'_> {
    /// Shows a file with these `servers`, as the user does who chooses it.
    fn show(&mut self, servers: &str) -> PathBuf {
        let file = self.folder.join("servers.json");
        fs::write(&file, format!(r#"{{"mcpServers": {servers}}}"#)).unwrap();
        self.show_file(&file);
        file
    }

    fn show_file(&mut self, file: &std::path::Path) {
        let file = file.to_path_buf();
        self.cx.dispatch_action(crate::OpenConnectors);
        self.cx.run_until_parked();
        let show = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
            tab.show_connectors_of(file, window, cx);
        };
        self.tab.update_in(self.cx, show);
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(NOT_YET);
    }

    fn from<T>(&mut self, read: impl FnOnce(&FromFile) -> T) -> Option<T> {
        let read = |tab: &AgentsTab, _: &_| tab.connectors.from_file.as_ref().map(read);
        self.tab.read_with(self.cx, read)
    }
}

#[gpui::test]
fn one_that_cannot_be_taken_as_it_is_says_why(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-not", &[program("git-hub", &[])], cx);
    page.show(
        r#"{
            "Git_Hub": {"command": "a"},
            "a-b": {"command": "a", "args": ["X:${A}"], "env": {"A": "1"}},
            "a_b": {"command": "a"},
            "fill": {"command": "${HOME}/a"},
            "wrong": {}
        }"#,
    );
    let why = |page: &mut Page, index| {
        let kept = page
            .tab
            .read_with(page.cx, |it, _| it.connectors.kept.clone().unwrap());
        page.from(|it| it.why_not(index, &kept)).unwrap()
    };
    assert_eq!(
        why(&mut page, 0).unwrap(),
        "there is a connector called git-hub already"
    );
    assert_eq!(why(&mut page, 1), None);
    assert!(why(&mut page, 2).unwrap().contains("this name too"));
    assert!(why(&mut page, 3).unwrap().contains("${HOME}"));
    assert!(page.is_drawn("connectors-import-0-why-not"));
    assert!(page.is_drawn("connectors-import-4-refused"));
    assert!(page.is_drawn("agents-import-connectors-1-stay-names"));
    assert!(!page.is_drawn("agents-import-connectors-2-stay"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn those_of_a_project_are_for_its_folder_unless_the_user_says_otherwise(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-folder", &[], cx);
    let project = page.folder.join("project");
    fs::create_dir_all(&project).unwrap();
    let file = project.join(".mcp.json");
    fs::write(
        &file,
        r#"{"mcpServers": {"a": {"command": "a"}, "b": {"command": "a"}}}"#,
    )
    .unwrap();
    page.show_file(&file);
    let its = page.from(|it| it.folder.clone()).unwrap();
    assert!(its.as_ref().is_some_and(|it| it.ends_with("project")));
    click("connectors-import-folder-0", page.cx);
    assert_eq!(page.from(|it| it.folder.clone()), Some(None));
    page.cx.simulate_keystrokes("down down");
    assert_eq!(page.from(|it| it.place.marked), Some(Some(1)));
    // Nothing is made by looking at them.
    assert!(page.names().is_empty() && page.is_drawn("connectors-import-1-name"));
    page.cx.simulate_keystrokes("escape");
    assert!(page.from(|_| ()).is_none() && page.is_drawn("agents-connector-new"));
    remove_machine(&page.folder);
}

#[gpui::test]
fn a_file_that_is_no_list_says_so_and_the_dialog_is_asked_for_first(cx: &mut TestAppContext) {
    let mut page = Page::new("connectors-import-wrong", &[], cx);
    let file = page.folder.join("wrong.json");
    fs::write(&file, "hush").unwrap();
    page.show_file(&file);
    assert!(page.is_drawn("connectors-import-problem"));
    page.cx.simulate_keystrokes("escape");
    // Tab goes to both buttons and back. Nothing is read before a file was chosen.
    page.cx.simulate_keystrokes("tab tab");
    let focused = |tab: &mut AgentsTab, window: &mut Window, _: &mut Context<_>| {
        let part = &tab.connectors;
        let [new, import] = &part.buttons;
        [&part.focus, new, import].map(|it| it.is_focused(window))
    };
    assert_eq!(page.tab.update_in(page.cx, focused), [false, false, true]);
    page.cx.simulate_keystrokes("shift-tab");
    assert_eq!(page.tab.update_in(page.cx, focused), [false, true, false]);
    // A file that comes once the user went elsewhere is not shown.
    page.tab
        .update(page.cx, |tab, _| tab.connectors.is_open = false);
    let show = |tab: &mut AgentsTab, window: &mut Window, cx: &mut Context<_>| {
        tab.show_connectors_of(file, window, cx);
    };
    page.tab.update_in(page.cx, show);
    assert!(page.from(|_| ()).is_none());
    remove_machine(&page.folder);
}
