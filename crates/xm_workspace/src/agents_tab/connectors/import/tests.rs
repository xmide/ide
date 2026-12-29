use std::fs;

use gpui::TestAppContext;

use super::super::tests::Page;
use super::*;
use crate::agents::tests::remove_machine;
use crate::agents_tab::import::NOT_YET;

impl Page<'_> {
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
fn the_servers_of_a_file_are_shown_and_nothing_is_made(cx: &mut TestAppContext) {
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
