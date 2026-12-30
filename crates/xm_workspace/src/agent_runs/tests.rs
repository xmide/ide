use std::sync::Arc;

use gpui::TestAppContext;
use xm_project::LocalFiles;

use super::*;
use crate::tests::{TestFolder, open_workspace};

#[gpui::test]
fn nothing_is_offered_in_a_window_of_another_machine(cx: &mut TestAppContext) {
    let folder = TestFolder::new("agent-runs-there", &["a.txt"]);
    let folder = folder.0.canonicalize().unwrap();
    let (workspace, cx) = open_workspace(cx);
    let opened = workspace.update_in(cx, |it, window, cx| {
        it.open_remote_folder(Arc::new(LocalFiles), "ana@build", &folder, window, cx)
    });
    cx.run_until_parked();
    cx.executor().block_test(opened).unwrap().unwrap();
    let told = workspace.read_with(cx, |it, cx| it.list_runs(&folder, cx));
    assert_eq!(told.unwrap_err(), ELSEWHERE);
}
