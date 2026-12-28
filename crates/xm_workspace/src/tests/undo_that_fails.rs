//! An Undo that fails, and what the edit had deleted: on another machine it is the only copy.

use std::io::ErrorKind;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use serde_json::{Value, json};

use super::*;

/// A window on files of another machine, with the keyboard in the tree of the Explorer.
struct Desk<'a> {
    workspace: Entity<Workspace>,
    fails: FailingMoves,
    lost: Arc<std::sync::atomic::AtomicBool>,
    /// Where the files are, and where they are held.
    root: PathBuf,
    held: PathBuf,
    cx: &'a mut gpui::VisualTestContext,
    _folder: TestFolder,
}

impl<'a> Desk<'a> {
    fn new(name: &str, elsewhere: bool, cx: &'a mut TestAppContext) -> Self {
        let folder = TestFolder::new(name, &["a.txt", "b.txt", "c.txt"]);
        let root = std::fs::canonicalize(&folder.0).unwrap();
        for name in ["a", "b", "c"] {
            std::fs::write(root.join(format!("{name}.txt")), name).unwrap();
        }
        let (workspace, cx) = open_workspace(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(&folder.0, window, cx).unwrap()
        });
        let explorer = explorer_of(&workspace, cx);
        explorer.update_in(cx, |explorer, window, _| explorer.focus_tree(window));
        let mut slow = SlowFiles::elsewhere(cx.executor());
        slow.elsewhere = elsewhere;
        // Of this test alone.
        let held = root.join("held");
        slow.held = Some(held.clone());
        let (fails, lost) = (slow.fails.clone(), slow.lost.clone());
        workspace.update(cx, |workspace, _| workspace.set_files(Arc::new(slow)));
        Self {
            workspace,
            fails,
            lost,
            root,
            held,
            cx,
            _folder: folder,
        }
    }

    fn uri(&self, name: &str) -> String {
        format!("file://{}", self.root.join(name).display())
    }

    fn delete(&self, name: &str) -> Value {
        json!({"kind": "delete", "uri": self.uri(name)})
    }

    /// Makes an edit of a language server. Why it was not made, if it was not.
    fn make(&mut self, changes: Value) -> Result<(), String> {
        let edit = xm_lsp::workspace_edit(json!({"documentChanges": changes})).unwrap();
        let server = crate::workspace_edit::NO_SERVER;
        let done = self.workspace.update_in(self.cx, |workspace, window, cx| {
            workspace.apply_workspace_edit(server, &edit, window, cx)
        });
        pass_time(5000, self.cx);
        futures::FutureExt::now_or_never(done).unwrap().unwrap()
    }

    /// Undo, or Redo, from the Explorer. What the user was told last.
    fn travel(&mut self, undo: bool) -> String {
        let before = told(self.cx).len();
        self.workspace.update_in(self.cx, |workspace, window, cx| {
            assert!(workspace.travel_workspace_edit(undo, window, cx));
        });
        pass_time(5000, self.cx);
        let mut told = told(self.cx);
        match told.len() > before {
            true => told.pop().unwrap(),
            false => String::new(),
        }
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(name)).ok()
    }

    /// The files that are held, once what was given up is gone.
    fn held(&self) -> Vec<PathBuf> {
        crate::finish_giving_up(std::time::Duration::from_secs(60));
        let list = |folder: &std::path::Path| {
            let listed = std::fs::read_dir(folder).into_iter().flatten().flatten();
            listed.map(|it| it.path()).collect::<Vec<_>>()
        };
        let mut held: Vec<_> = list(&self.held).iter().flat_map(|it| list(it)).collect();
        held.sort_by_key(|it| it.file_name().map(ToOwned::to_owned));
        held
    }
}

/// What is said of a thing that is held.
fn said(from: &std::path::Path, place: &std::path::Path) -> String {
    let (from, place) = (from.display(), place.display());
    format!("What was {from} is held at {place}.")
}

#[gpui::test]
fn it_stays_held_when_its_name_is_taken_and_is_put_back_later(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-taken", true, cx);
    desk.make(json!([desk.delete("a.txt"), desk.delete("b.txt")]))
        .unwrap();
    std::fs::write(desk.root.join("a.txt"), "of another").unwrap();
    // As often as it is tried.
    for _ in 0..2 {
        let told = desk.travel(true);
        let held = desk.held();
        assert_eq!(held.len(), 2, "{held:?}");
        assert!(told.starts_with("Nothing was undone: "), "{told}");
        assert!(told.contains("a.txt is there already. "), "{told}");
        for (name, place) in ["a.txt", "b.txt"].into_iter().zip(&held) {
            assert!(told.contains(&said(&desk.root.join(name), place)), "{told}");
        }
        assert!(
            told.ends_with(" Undo in the Explorer tries again."),
            "{told}"
        );
        assert_eq!(desk.read("a.txt").as_deref(), Some("of another"));
    }
    std::fs::remove_file(desk.root.join("a.txt")).unwrap();
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert_eq!(desk.read("b.txt").as_deref(), Some("b"));
    assert!(desk.held().is_empty());
    // It is as any edit again.
    assert_eq!(desk.travel(false), "");
    assert_eq!((desk.read("a.txt"), desk.held().len()), (None, 2));
}

#[gpui::test]
fn no_answer_or_a_lost_connection_deletes_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-silence", true, cx);
    desk.make(json!([desk.delete("a.txt"), desk.delete("b.txt")]))
        .unwrap();
    let held = desk.held();
    // The first is not moved, and nobody says so.
    let silent = (false, Some(ErrorKind::TimedOut));
    desk.fails.lock().unwrap().push(silent);
    let told = desk.travel(true);
    assert!(
        told.contains(&said(&desk.root.join("b.txt"), &held[1])),
        "{told}"
    );
    assert_eq!(desk.held(), held);
    // Nobody can say what is there, before it or in the middle of it.
    desk.lost.store(true, Relaxed);
    let told = desk.travel(true);
    let may = format!("a.txt may be held at {}.", held[0].display());
    assert!(told.contains(&may), "{told}");
    assert_eq!(desk.held(), held);
    desk.lost.store(false, Relaxed);
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert!(desk.held().is_empty());
}

#[gpui::test]
fn a_move_that_is_done_but_not_said_to_be_is_found(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-done", true, cx);
    let done = (true, Some(ErrorKind::TimedOut));
    // When it is deleted: it is taken back, or it is said where it is.
    desk.fails.lock().unwrap().push(done);
    desk.make(json!([desk.delete("a.txt")])).unwrap_err();
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert!(desk.held().is_empty());
    let not_done = (false, Some(ErrorKind::TimedOut));
    desk.fails.lock().unwrap().extend([done, not_done]);
    let why = desk.make(json!([desk.delete("a.txt")])).unwrap_err() + ".";
    let place = desk.held().remove(0);
    assert!(
        why.contains(&said(&desk.root.join("a.txt"), &place)),
        "{why}"
    );
    // When it is put back: that is an Undo.
    desk.make(json!([desk.delete("b.txt")])).unwrap();
    desk.fails.lock().unwrap().push(done);
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("b.txt").as_deref(), Some("b"));
    // When it is deleted again.
    desk.fails.lock().unwrap().extend([done, not_done]);
    let told = desk.travel(false);
    let held = desk.held();
    let place = held.iter().find(|it| it.ends_with("b.txt")).unwrap();
    assert!(told.starts_with("Nothing was redone: "), "{told}");
    assert!(
        told.ends_with(&said(&desk.root.join("b.txt"), place)),
        "{told}"
    );
    // It stays there, though the edit is forgotten.
    assert_eq!(held.len(), 2);
}

#[gpui::test]
fn what_is_left_of_a_half_done_undo_is_put_back(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-half", true, cx);
    desk.make(json!([desk.delete("a.txt"), desk.delete("b.txt")]))
        .unwrap();
    // The last goes first: it is done, the other is not, nor is the first taken back.
    let (done, not_done) = (
        (true, Some(ErrorKind::TimedOut)),
        (false, Some(ErrorKind::TimedOut)),
    );
    desk.fails
        .lock()
        .unwrap()
        .extend([done, not_done, not_done]);
    let told = desk.travel(true);
    let held = desk.held();
    assert_eq!(held.len(), 1);
    assert!(
        told.contains(&said(&desk.root.join("a.txt"), &held[0])),
        "{told}"
    );
    let back = format!(". But {} is back. ", desk.root.join("b.txt").display());
    assert!(told.contains(&back), "{told}");
    assert_eq!(desk.read("b.txt").as_deref(), Some("b"));
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert!(desk.held().is_empty());
}

/// The texts are each file's own to undo by then, and what is held is put back alone.
#[gpui::test]
fn the_second_undo_puts_back_what_is_held_and_leaves_the_texts(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-texts", true, cx);
    let write = |name: &str| {
        let start = json!({"line": 0, "character": 0});
        let edit = json!({"range": {"start": start, "end": start}, "newText": "new "});
        json!({"textDocument": {"uri": desk.uri(name), "version": null}, "edits": [edit]})
    };
    let changes = json!([write("b.txt"), write("c.txt"), desk.delete("a.txt")]);
    // One is open, and has the keyboard.
    let path = desk.root.join("c.txt");
    desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        workspace.open_file(path.clone(), window, cx)
    });
    pass_time(5000, desk.cx);
    desk.make(changes).unwrap();
    assert_eq!(desk.read("b.txt").as_deref(), Some("new b"));
    std::fs::write(desk.root.join("b.txt"), "newer b").unwrap();
    let told = desk.travel(true);
    assert!(told.contains("b.txt changed since"), "{told}");
    assert_eq!(desk.held().len(), 1);
    // In the editor it is the file's own Undo that is next.
    desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        assert!(!workspace.travel_workspace_edit(true, window, cx));
    });
    let explorer = explorer_of(&desk.workspace, desk.cx);
    explorer.update_in(desk.cx, |explorer, window, _| explorer.focus_tree(window));
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert_eq!(desk.read("b.txt").as_deref(), Some("newer b"));
    let text = desk.workspace.read_with(desk.cx, |workspace, cx| {
        let open = workspace.document_of(&path, cx).unwrap();
        open.read(cx).buffer().text()
    });
    assert_eq!(text, "new c");
    assert!(desk.held().is_empty());
}

/// Of an edit that also changes a text: as a whole once it can be, however often it could not.
#[gpui::test]
fn the_whole_is_undone_when_the_name_is_free_again(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-whole", true, cx);
    let start = json!({"line": 0, "character": 0});
    let edit = json!({"range": {"start": start, "end": start}, "newText": "new "});
    let write =
        json!({"textDocument": {"uri": desk.uri("b.txt"), "version": null}, "edits": [edit]});
    desk.make(json!([desk.delete("a.txt"), write])).unwrap();
    std::fs::write(desk.root.join("a.txt"), "of another").unwrap();
    for _ in 0..3 {
        let told = desk.travel(true);
        assert!(told.contains("a.txt is there already. "), "{told}");
    }
    std::fs::remove_file(desk.root.join("a.txt")).unwrap();
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert_eq!(desk.read("b.txt").as_deref(), Some("b"));
}

/// The edit is not made, and what it wrote over cannot go back: its name is taken.
#[gpui::test]
fn it_is_said_where_a_file_is_held_whose_name_another_got(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-over", true, cx);
    let done = (true, Some(ErrorKind::TimedOut));
    desk.fails.lock().unwrap().extend([(true, None), done]);
    let over = json!({"overwrite": true});
    let rename = json!({"kind": "rename", "oldUri": desk.uri("a.txt"), "newUri": desk.uri("b.txt"),
        "options": over});
    let why = desk.make(json!([rename])).unwrap_err();
    assert_eq!(desk.read("b.txt").as_deref(), Some("a"));
    let place = desk.held().remove(0);
    assert_eq!(std::fs::read_to_string(&place).unwrap(), "b");
    let (path, place) = (desk.root.join("b.txt"), place.display());
    let expected = format!(
        "What was {}, or a part of it, is held at {place}",
        path.display()
    );
    assert!(why.ends_with(&expected), "{why}");
}

/// The answer to the first Undo came after it was looked for.
#[gpui::test]
fn what_came_back_late_is_not_said_to_be_held(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-late", true, cx);
    desk.make(json!([desk.delete("a.txt")])).unwrap();
    let not_done = (false, Some(ErrorKind::TimedOut));
    desk.fails.lock().unwrap().push(not_done);
    assert!(desk.travel(true).contains(" is held at "));
    std::fs::rename(desk.held().remove(0), desk.root.join("a.txt")).unwrap();
    let told = desk.travel(true);
    let expected = "Nothing was undone: nothing that it deleted is held any more.";
    assert_eq!(told, expected);
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
}

#[gpui::test]
fn a_redo_that_fails_says_nothing_of_what_was_deleted(cx: &mut TestAppContext) {
    let mut desk = Desk::new("redo-fails", true, cx);
    desk.make(json!([desk.delete("a.txt")])).unwrap();
    assert_eq!(desk.travel(true), "");
    std::fs::remove_file(desk.root.join("a.txt")).unwrap();
    let told = desk.travel(false);
    let path = desk.root.join("a.txt");
    let expected = format!("Nothing was redone: {} is not there.", path.display());
    assert_eq!(told, expected);
}

/// What a window that closes, or a history that is full, gives up.
#[gpui::test]
fn only_what_no_undo_failed_for_is_deleted_with_the_edit(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-given-up", true, cx);
    desk.make(json!([desk.delete("a.txt")])).unwrap();
    std::fs::write(desk.root.join("a.txt"), "of another").unwrap();
    desk.travel(true);
    desk.make(json!([desk.delete("b.txt")])).unwrap();
    assert_eq!(desk.held().len(), 2);
    desk.workspace
        .update(desk.cx, |workspace, _| workspace.forget_made_edits());
    let held = desk.held();
    assert_eq!(held.len(), 1);
    assert_eq!(std::fs::read_to_string(&held[0]).unwrap(), "a");

    // A window that is gone in the middle of an Undo.
    desk.make(json!([desk.delete("c.txt")])).unwrap();
    desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        assert!(workspace.travel_workspace_edit(true, window, cx));
        window.remove_window();
    });
    pass_time(5000, desk.cx);
    assert_eq!((desk.held().len(), desk.read("c.txt")), (2, None));
}

/// Here there is a Trash, which is where it goes. (In the tests it is deleted instead.)
#[gpui::test]
fn on_this_machine_it_stays_until_the_window_goes(cx: &mut TestAppContext) {
    let mut desk = Desk::new("undo-here", false, cx);
    desk.workspace.update(desk.cx, |workspace, _| {
        workspace.set_files(Arc::new(xm_project::LocalFiles))
    });
    desk.make(json!([desk.delete("a.txt")])).unwrap();
    std::fs::write(desk.root.join("a.txt"), "of another").unwrap();
    let told = desk.travel(true);
    let (_, place) = told.split_once(" is held at ").unwrap();
    let place = PathBuf::from(place.split_once(". Undo in the Explorer").unwrap().0);
    assert_eq!(std::fs::read_to_string(&place).unwrap(), "a");
    let trash = " What is not put back goes to the Trash with this window.";
    assert_eq!(told.ends_with(trash), xm_project::has_trash(), "{told}");
    std::fs::remove_file(desk.root.join("a.txt")).unwrap();
    assert_eq!(desk.travel(true), "");
    assert_eq!(desk.read("a.txt").as_deref(), Some("a"));
    assert!(!place.parent().unwrap().exists());
}

/// The files of a server of the tests, holding what is deleted in a folder of the test.
struct Holding(Arc<dyn xm_project::Files>, PathBuf);

type Answer<T> = xm_project::FileTask<std::io::Result<T>>;

impl xm_project::Files for Holding {
    fn list(&self, path: &std::path::Path) -> Answer<Vec<xm_project::Listed>> {
        self.0.list(path)
    }
    fn real_path(&self, path: &std::path::Path) -> Answer<PathBuf> {
        self.0.real_path(path)
    }
    fn read(
        &self,
        path: &std::path::Path,
        limit: u64,
    ) -> xm_project::FileTask<Result<Vec<u8>, xm_project::OpenError>> {
        self.0.read(path, limit)
    }
    fn write(&self, path: &std::path::Path, bytes: Vec<u8>) -> Answer<()> {
        self.0.write(path, bytes)
    }
    fn stamp(&self, path: &std::path::Path) -> xm_project::FileTask<Option<xm_project::FileStamp>> {
        self.0.stamp(path)
    }
    fn create(&self, path: &std::path::Path, directory: bool) -> Answer<()> {
        self.0.create(path, directory)
    }
    fn create_private(&self, path: &std::path::Path) -> Answer<()> {
        self.0.create_private(path)
    }
    fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> Answer<()> {
        self.0.rename(from, to)
    }
    fn delete_empty(&self, path: &std::path::Path) -> Answer<()> {
        self.0.delete_empty(path)
    }
    fn delete(&self, path: &std::path::Path, how: xm_project::Delete) -> Answer<()> {
        self.0.delete(path, how)
    }
    fn holding_folder(&self) -> PathBuf {
        self.1.clone()
    }
}

/// Deletes `a.txt` of the folder `work` there, fails to undo it, and undoes it.
fn fails_and_is_undone(
    name: &str,
    files: Arc<dyn xm_project::Files>,
    work: &str,
    cx: &mut TestAppContext,
) {
    use futures::executor::block_on;
    let mut desk = Desk::new(name, true, cx);
    desk.root = work.into();
    desk.held = desk.root.join("held");
    let file = desk.root.join("a.txt");
    let there: Arc<dyn xm_project::Files> = Arc::new(Holding(files.clone(), desk.held.clone()));
    desk.workspace
        .update(desk.cx, |workspace, _| workspace.set_files(there));
    let is_there = |path: &std::path::Path| block_on(files.real_path(path)).is_ok();
    let edit = json!({"documentChanges": [desk.delete("a.txt")]});
    let edit = xm_lsp::workspace_edit(edit).unwrap();
    let server = crate::workspace_edit::NO_SERVER;
    let _done = desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        workspace.apply_workspace_edit(server, &edit, window, cx)
    });
    let workspace = desk.workspace.clone();
    let remembered = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, _| !workspace.made_edits.is_empty())
    };
    wait_until(&workspace, "the edit", desk.cx, &remembered);
    assert!(!is_there(&file));

    block_on(files.write(&file, b"of another".to_vec())).unwrap();
    let undo = |cx: &mut gpui::VisualTestContext| {
        workspace.update_in(cx, |workspace, window, cx| {
            assert!(workspace.travel_workspace_edit(true, window, cx));
        });
        wait_until(&workspace, "the Undo", cx, &remembered);
    };
    undo(desk.cx);
    let told = told(desk.cx).pop().unwrap();
    let (_, place) = told.split_once(" is held at ").unwrap();
    let place = PathBuf::from(place.split_once(". Undo in the Explorer").unwrap().0);
    assert!(place.starts_with(&desk.held) && is_there(&place), "{told}");
    let read = |path| block_on(files.read(path, 100)).unwrap();
    assert_eq!(read(&place), b"there");
    block_on(files.delete(&file, xm_project::Delete::ForGood)).unwrap();
    undo(desk.cx);
    assert_eq!(read(&file), b"there");
    assert!(!is_there(place.parent().unwrap()));
}

#[gpui::test]
fn over_ssh_it_is_held_and_tried_again(cx: &mut TestAppContext) {
    let Some(server) = xm_ssh::test_server::Server::start("undo") else {
        return;
    };
    let work = server.folder.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("a.txt"), "there").unwrap();
    let connection = server.open("test").unwrap();
    let files = Arc::new(xm_ssh::SftpFiles::open(&connection).unwrap());
    fails_and_is_undone("undo-ssh", files, work.to_str().unwrap(), cx);
}

#[gpui::test]
fn in_a_container_it_is_held_and_tried_again(cx: &mut TestAppContext) {
    let Some(container) = xm_container::test_container::Running::start("undo") else {
        return;
    };
    container.run(&["sh", "-c", "mkdir /work; printf there > /work/a.txt"]);
    let docker = xm_container::test_container::command();
    let files = Arc::new(docker.files(&container.0).unwrap());
    fails_and_is_undone("undo-container", files, "/work", cx);
}

/// The server of the tests can make no folder that is closed to others.
#[gpui::test]
fn over_ftp_nothing_is_deleted_that_cannot_be_held(cx: &mut TestAppContext) {
    use xm_ftp::test_server::{PASSWORD, TestServer, USER};
    let Some(server) = TestServer::start("undo", false) else {
        return;
    };
    let mut desk = Desk::new("undo-ftp", true, cx);
    std::fs::write(server.files.join("a.txt"), "there").unwrap();
    let at = xm_ftp::Server {
        host: "127.0.0.1".into(),
        port: server.port,
        user: USER.into(),
        security: xm_ftp::Security::PlainFtp,
    };
    let files = Arc::new(xm_ftp::FtpFiles::open(&at, PASSWORD, None).unwrap());
    desk.workspace
        .update(desk.cx, |workspace, _| workspace.set_files(files));
    desk.root = "/".into();
    let edit = json!({"documentChanges": [desk.delete("a.txt")]});
    let edit = xm_lsp::workspace_edit(edit).unwrap();
    let mut done = desk.workspace.update_in(desk.cx, |workspace, window, cx| {
        workspace.apply_workspace_edit(crate::workspace_edit::NO_SERVER, &edit, window, cx)
    });
    let answer = std::cell::RefCell::new(None);
    let done = std::cell::RefCell::new(&mut done);
    wait_until(&desk.workspace.clone(), "the edit", desk.cx, &|_| {
        let told = done.borrow_mut().try_recv().unwrap();
        *answer.borrow_mut() = told;
        answer.borrow().is_some()
    });
    let why = answer.take().unwrap().unwrap_err();
    assert!(!why.contains("held at"), "{why}");
    let text = std::fs::read_to_string(server.files.join("a.txt")).unwrap();
    assert_eq!(text, "there");
}
