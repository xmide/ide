//! Tests that change real files under a store.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use gpui::TestAppContext;

use super::*;

/// A folder of its own for a test, deleted with it: the user's file is in it, and projects.
struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let name = format!("xm_settings-{name}-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn user(&self) -> PathBuf {
        self.0.join("user/settings.toml")
    }

    fn write(&self, file: &Path, text: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Events = Rc<RefCell<Vec<SettingsEvent>>>;

/// Settings with a size (4), a font ("Mono") and a wrap (false), and what they tell.
fn open(files: &Files, cx: &mut TestAppContext) -> (Entity<Settings>, Events) {
    let mut registry = SettingsRegistry::default();
    let size = Kind::Integer { min: 1, max: 16 };
    for (key, kind, default) in [
        ("editor.size", size, Value::Integer(4)),
        ("editor.font", Kind::Text, Value::Text("Mono".into())),
        ("wrap", Kind::Bool, Value::Bool(false)),
    ] {
        let setting = Setting {
            key: key.into(),
            kind,
            default,
            description: "For a test.".into(),
            per_language: key == "editor.size",
        };
        registry.register(setting).unwrap();
    }
    // A quick disk is always quick enough: else that is as the dice say.
    cx.executor().set_block_on_ticks(1000..=1000);
    let events = Events::default();
    let settings = cx.update(|cx| {
        let settings = Settings::init(registry, Some(files.user()), cx);
        let events = events.clone();
        let told = move |_, event: &SettingsEvent, _: &mut App| {
            events.borrow_mut().push(event.clone());
        };
        cx.subscribe(&settings, told).detach();
        settings
    });
    cx.run_until_parked();
    (settings, events)
}

/// Lets the store read its files again, and gives what it told.
fn read_again(events: &Events, cx: &mut TestAppContext) -> Vec<SettingsEvent> {
    cx.executor().advance_clock(READ_INTERVAL);
    cx.run_until_parked();
    events.take()
}

fn changed(project: Option<&Arc<Path>>, keys: &[&'static str]) -> SettingsEvent {
    SettingsEvent::Changed {
        project: project.cloned(),
        keys: keys.iter().map(|key| (*key).into()).collect(),
    }
}

#[gpui::test]
fn the_project_goes_before_the_user_and_both_before_the_default(cx: &mut TestAppContext) {
    let files = Files::new("layers");
    let (one, other) = (files.0.join("one"), files.0.join("other"));
    files.write(
        &files.user(),
        "# Mine.\nwrap = true\n[editor]\nsize = 2 # small\n",
    );
    files.write(&one.join(PROJECT_FILE), "editor.size = 8\n");
    let (settings, _) = open(&files, cx);
    let (_one, _other) = settings.update(cx, |settings, cx| {
        let one = settings.open_project(&one, cx);
        (one, settings.open_project(&other, cx))
    });

    settings.read_with(cx, |settings, _| {
        let size = |project| settings.get::<i64>("editor.size", project);
        assert_eq!(size(None), Some(2));
        assert_eq!(size(Some(&one)), Some(8));
        assert_eq!(size(Some(&other)), Some(2), "it has no file");
        assert_eq!(settings.get("wrap", Some(&one)), Some(true));
        let font = settings.get::<String>("editor.font", Some(&one));
        assert_eq!(font.as_deref(), Some("Mono"));
        assert_eq!(settings.get::<bool>("editor.size", None), None);
        assert_eq!(settings.get::<bool>("nothing", None), None);
        // What each file says by itself.
        let set = |project| {
            settings
                .set_in("editor.size", project)
                .map(Value::to_string)
        };
        assert_eq!(
            (set(None), set(Some(&one))),
            (Some("2".into()), Some("8".into()))
        );
        assert_eq!(set(Some(&other)), None);
        assert_eq!(settings.file(None), Some(&*files.user()));
        assert_eq!(
            settings.file(Some(&other)),
            Some(&*other.join(PROJECT_FILE))
        );
        assert_eq!(settings.problems().count(), 0);
    });
}

#[gpui::test]
fn what_is_wrong_is_reported_and_the_rest_counts(cx: &mut TestAppContext) {
    let files = Files::new("problems");
    let text = "color = 'red'\nwrap = true\n[editor]\nsize = 'big'\nfnt = 'A'\n";
    files.write(&files.user(), text);
    let (settings, events) = open(&files, cx);

    let problem = |key: Option<&str>, reason: &str| Problem {
        file: files.user(),
        key: key.map(str::to_owned),
        reason: reason.into(),
    };
    let wrong_size = "expected a whole number from 1 to 16, found \"big\"";
    let mut expected = [
        problem(Some("color"), "there is no such setting"),
        problem(Some("editor.fnt"), "there is no such setting"),
        problem(Some("editor.size"), wrong_size),
    ];
    let sorted = |settings: &Settings| {
        let mut all: Vec<_> = settings.problems().cloned().collect();
        all.sort_by(|a, b| a.key.cmp(&b.key));
        all
    };
    expected.sort_by(|a, b| a.key.cmp(&b.key));
    settings.read_with(cx, |settings, _| {
        assert_eq!(sorted(settings), expected);
        assert_eq!(settings.get("editor.size", None), Some(4_i64));
        assert_eq!(settings.get("wrap", None), Some(true));
    });
    // Not told again while the file stays as it is.
    assert_eq!(read_again(&events, cx), []);

    // Not TOML: what the file said before still counts.
    files.write(&files.user(), "wrap = false\n[editor\n");
    let told = read_again(&events, cx);
    let [SettingsEvent::Problems(all)] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((all.len(), &all[0].key), (1, &None));
    assert!(all[0].reason.starts_with("line 2: "), "{}", all[0].reason);
    settings.read_with(cx, |settings, _| {
        assert_eq!(settings.get("wrap", None), Some(true));
    });

    files.write(&files.user(), "wrap = false\n");
    assert_eq!(read_again(&events, cx), [changed(None, &["wrap"])]);
    settings.read_with(cx, |settings, _| assert_eq!(settings.problems().count(), 0));
}

#[gpui::test]
fn a_change_of_a_file_is_told_where_it_changes_something(cx: &mut TestAppContext) {
    let files = Files::new("changes");
    let folder = files.0.join("project");
    let file = folder.join(PROJECT_FILE);
    let (settings, events) = open(&files, cx);
    let open = |cx: &mut TestAppContext| {
        settings.update(cx, |settings, cx| settings.open_project(&folder, cx))
    };
    let project = open(cx);
    assert_eq!(read_again(&events, cx), []);

    // Neither the files nor their folders were there.
    files.write(&file, "editor.size = 8\n");
    assert_eq!(
        read_again(&events, cx),
        [changed(Some(&project), &["editor.size"])]
    );

    // The project has a size of its own: the user's is not seen there.
    files.write(&files.user(), "wrap = true\neditor.size = 2\n");
    assert_eq!(
        read_again(&events, cx),
        [
            changed(None, &["editor.size", "wrap"]),
            changed(Some(&project), &["wrap"]),
        ]
    );

    // Another comment is not another value.
    files.write(&files.user(), "wrap = true # yes\neditor.size = 2\n");
    assert_eq!(read_again(&events, cx), []);

    fs::remove_file(&file).unwrap();
    assert_eq!(
        read_again(&events, cx),
        [changed(Some(&project), &["editor.size"])]
    );

    // Two windows on one folder: it stays until both are closed.
    // (An event has the folder as well: none is kept here.)
    let again = open(cx);
    drop(project);
    files.write(&file, "wrap = false\n");
    assert_eq!(read_again(&events, cx), [changed(Some(&again), &["wrap"])]);
    drop(again);
    files.write(&file, "wrap = true\n");
    assert_eq!(read_again(&events, cx), []);
    settings.read_with(cx, |settings, _| assert_eq!(settings.files().len(), 1));

    // Opened again, it has what its file says from the start.
    files.write(&file, "editor.font = 'Other'\n");
    let project = open(cx);
    cx.run_until_parked();
    assert_eq!(events.take(), [changed(Some(&project), &["editor.font"])]);
}

#[gpui::test]
fn a_value_is_written_to_the_file_of_its_place_and_applies_at_once(cx: &mut TestAppContext) {
    let files = Files::new("set");
    let folder = files.0.join("project");
    let (settings, events) = open(&files, cx);
    let project = settings.update(cx, |settings, cx| settings.open_project(&folder, cx));
    let set = |key: &str, value: Option<Value>, place: Option<&Path>, cx: &mut TestAppContext| {
        settings.update(cx, |it, cx| it.set(key, value.as_ref(), place, cx))
    };
    let text = |file: &Path| fs::read_to_string(file).ok();
    let in_project = folder.join(PROJECT_FILE);

    // Neither file is there.
    set("wrap", Some(Value::Bool(true)), None, cx).unwrap();
    assert_eq!(text(&files.user()).as_deref(), Some("wrap = true\n"));
    let expected = [changed(None, &["wrap"]), changed(Some(&project), &["wrap"])];
    assert_eq!(events.take(), expected);
    let size = Some(Value::Integer(8));
    set("editor.size", size, Some(&folder), cx).unwrap();
    assert_eq!(text(&in_project).as_deref(), Some("[editor]\nsize = 8\n"));
    assert_eq!(events.take(), [changed(Some(&project), &["editor.size"])]);
    // Reading the files again finds nothing new.
    assert_eq!(read_again(&events, cx), []);

    let wrong = set("editor.size", Some(Value::Integer(17)), Some(&folder), cx);
    let reason = "expected a whole number from 1 to 16, found 17";
    assert_eq!(wrong, Err(reason.into()));
    assert_eq!(text(&in_project).as_deref(), Some("[editor]\nsize = 8\n"));
    set("editor.size", None, Some(&folder), cx).unwrap();
    assert_eq!(text(&in_project).as_deref(), Some("[editor]\n"));

    // Changed by hand a moment ago, and not finished.
    files.write(&files.user(), "wrap = \n");
    assert!(set("wrap", None, None, cx).is_err());
    assert_eq!(text(&files.user()).as_deref(), Some("wrap = \n"));
}

#[gpui::test]
fn a_language_can_have_its_own_value(cx: &mut TestAppContext) {
    let files = Files::new("languages");
    let folder = files.0.join("project");
    let text = "[languages]\nrust.editor = { size = 2, font = 'A' }\nc.editor.size = 'x'\n";
    files.write(&files.user(), text);
    files.write(&folder.join(PROJECT_FILE), "editor.size = 8\n");
    let (settings, events) = open(&files, cx);
    let project = settings.update(cx, |settings, cx| settings.open_project(&folder, cx));
    cx.run_until_parked();
    events.take();
    let size = |language: &str, place: Option<&Path>, cx: &mut TestAppContext| {
        settings.read_with(cx, |settings, _| {
            let own = settings.value_for_language("editor.size", language, place);
            own.map(Value::to_string)
        })
    };
    // Also where the project has one for all languages.
    assert_eq!(size("rust", None, cx), Some("2".into()));
    assert_eq!(size("rust", Some(&folder), cx), Some("2".into()));
    assert_eq!(size("go", Some(&folder), cx), None);
    // The font is one for all; what is wrong is told by its whole key.
    settings.read_with(cx, |settings, _| {
        let mut wrong: Vec<_> = settings
            .problems()
            .filter_map(|it| it.key.clone())
            .collect();
        wrong.sort();
        assert_eq!(
            wrong,
            ["languages.c.editor.size", "languages.rust.editor.font"]
        );
    });

    let text = "[languages.rust]\neditor.size = 6\n[languages.go.editor]\nsize = 1\n";
    files.write(&folder.join(PROJECT_FILE), text);
    let keys = [
        "editor.size",
        "languages.go.editor.size",
        "languages.rust.editor.size",
    ];
    assert_eq!(read_again(&events, cx), [changed(Some(&project), &keys)]);
    assert_eq!(size("rust", Some(&folder), cx), Some("6".into()));
    assert_eq!(size("rust", None, cx), Some("2".into()));
}

#[gpui::test]
fn a_plugins_settings_come_and_go_and_their_values_are_kept(cx: &mut TestAppContext) {
    let files = Files::new("plugins");
    let text = "[acme.lint]\nlevel = 'full'\ntypo = 1\n[other.tool.deep]\nx = 1\n\
                [editr]\nsize = 1\n[editor.font]\nx = 1\n";
    files.write(&files.user(), text);
    let (settings, events) = open(&files, cx);
    let reported = |settings: &Entity<Settings>, cx: &mut TestAppContext| {
        settings.read_with(cx, |settings, _| {
            let mut keys: Vec<_> = settings
                .problems()
                .filter_map(|it| it.key.clone())
                .collect();
            keys.sort();
            keys
        })
    };
    // No plugin: what may be of one is kept quiet, the rest is reported.
    assert_eq!(reported(&settings, cx), ["editor.font", "editr.size"]);

    let level = Setting {
        key: "acme.lint.level".into(),
        kind: Kind::Choice(vec!["fast".into(), "full".into()]),
        default: Value::Text("fast".into()),
        description: "How much.".into(),
        per_language: false,
    };
    let add = |settings: &Entity<Settings>, setting: Setting, cx: &mut TestAppContext| {
        settings.update(cx, |it, cx| {
            it.add_plugin("acme.lint", "Lint", vec![setting], cx)
        })
    };
    add(&settings, level.clone(), cx).unwrap();
    cx.run_until_parked();
    settings.read_with(cx, |settings, _| {
        assert_eq!(
            settings.get::<String>("acme.lint.level", None).as_deref(),
            Some("full")
        );
        let plugin = settings.registry().plugin_of("acme.lint.level");
        assert_eq!(
            plugin.map(|(id, name)| (id.as_ref(), name.as_ref())),
            Some(("acme.lint", "Lint"))
        );
    });
    assert_eq!(
        reported(&settings, cx),
        ["acme.lint.typo", "editor.font", "editr.size"]
    );
    let told = events.take();
    assert!(
        told.contains(&changed(None, &["acme.lint.level"])),
        "{told:?}"
    );
    assert!(
        matches!(told.first(), Some(SettingsEvent::Problems(_))),
        "{told:?}"
    );

    // Not of its own id, or a core one: nothing changes.
    let mut wrong = level.clone();
    wrong.key = "editor.size".into();
    assert!(add(&settings, wrong, cx).is_err());
    assert!(settings.read_with(cx, |it, _| it.registry().get("acme.lint.level").is_some()));

    // Gone: its value stays in the file and is not reported; its setting is not there.
    settings.update(cx, |it, cx| it.remove_plugin("acme.lint", cx));
    cx.run_until_parked();
    assert_eq!(reported(&settings, cx), ["editor.font", "editr.size"]);
    assert_eq!(events.take(), [changed(None, &["acme.lint.level"])]);
    settings.read_with(cx, |settings, _| {
        assert_eq!(settings.get::<String>("acme.lint.level", None), None);
        assert!(settings.registry().plugin_of("acme.lint.level").is_none());
    });
    assert!(
        fs::read_to_string(files.user())
            .unwrap()
            .contains("level = 'full'")
    );
    assert_eq!(read_again(&events, cx), []);
}

#[gpui::test]
fn a_map_has_what_each_file_says_for_a_name_and_one_name_is_written(cx: &mut TestAppContext) {
    let files = Files::new("map");
    let one = files.0.join("one");
    files.write(&files.user(), "# Mine\n[opens]\n\"*.md\" = \"text\"\n");
    files.write(&one.join(PROJECT_FILE), "nests = 1\nopens = { a = [] }\n");
    let text = |it: &str| Value::Text(it.into());
    let mut registry = SettingsRegistry::default();
    for (key, lists, default) in [
        (
            "opens",
            false,
            vec![
                ("*.md".to_owned(), text("view")),
                ("b".to_owned(), text("c")),
            ],
        ),
        ("nests", true, vec![]),
    ] {
        let setting = Setting {
            key: key.into(),
            kind: Kind::Map { lists },
            default: Value::Map(default.into_iter().collect()),
            description: "For a test.".into(),
            per_language: false,
        };
        registry.register(setting).unwrap();
    }
    let settings = cx.update(|cx| Settings::init(registry, Some(files.user()), cx));
    let events = Events::default();
    cx.update(|cx| {
        let events = events.clone();
        let told = move |_, event: &SettingsEvent, _: &mut App| {
            events.borrow_mut().push(event.clone());
        };
        cx.subscribe(&settings, told).detach();
    });
    let one = settings.update(cx, |settings, cx| settings.open_project(&one, cx));
    let opens = |project: Option<&Arc<Path>>, cx: &mut TestAppContext| {
        let map = settings.read_with(cx, |it, _| it.map("opens", project.map(|it| &**it)));
        Value::Map(map).to_string()
    };
    assert_eq!(opens(None, cx), "*.md = text; b = c");
    // What is not a map of its kind is a problem, and as if it were not written.
    let problems: Vec<_> = settings.read_with(cx, |settings, _| {
        let problems = settings.problems();
        problems
            .map(|it| (it.key.clone().unwrap(), it.reason.clone()))
            .collect()
    });
    let reasons = [
        ("nests", "expected names with a list of texts each, found 1"),
        (
            "opens",
            "expected names with a text in quotes each, found { a = [] }",
        ),
    ];
    let reasons = reasons.map(|(key, reason)| (key.to_owned(), reason.to_owned()));
    assert_eq!(problems, reasons);
    events.take();

    // One name, in the project: the user's file is as it was, and its other names count.
    let set =
        |name: &str, value: Option<&str>, project: Option<&Arc<Path>>, cx: &mut TestAppContext| {
            let value = value.map(text);
            let project = project.map(|it| &**it);
            settings.update(cx, |it, cx| {
                it.set_entry("opens", name, value.as_ref(), project, cx)
            })
        };
    assert_eq!(set("b", Some("d"), Some(&one), cx), Ok(()));
    assert_eq!(
        fs::read_to_string(one.join(PROJECT_FILE)).unwrap(),
        "nests = 1\nopens = { a = [], b = \"d\" }\n"
    );
    assert_eq!(opens(Some(&one), cx), "*.md = text; b = c", "still not one");
    events.take();
    files.write(&one.join(PROJECT_FILE), "opens = { b = \"d\" }\n");
    assert_eq!(read_again(&events, cx), [changed(Some(&one), &["opens"])]);
    assert_eq!(opens(Some(&one), cx), "*.md = text; b = d");
    assert_eq!(opens(None, cx), "*.md = text; b = c");

    // A change of the user's is one of the map in the project too; a name taken out goes
    // back to what is under it.
    assert_eq!(set("e", Some("f"), None, cx), Ok(()));
    let user = fs::read_to_string(files.user()).unwrap();
    assert_eq!(user, "# Mine\n[opens]\n\"*.md\" = \"text\"\ne = \"f\"\n");
    assert_eq!(
        events.take(),
        [changed(None, &["opens"]), changed(Some(&one), &["opens"])]
    );
    assert_eq!(set("*.md", None, None, cx), Ok(()));
    assert_eq!(opens(Some(&one), cx), "*.md = view; b = d; e = f");

    events.take();

    // Refused, with nothing written.
    let list = Value::List(vec![]);
    let refused = settings.update(cx, |it, cx| {
        it.set_entry("opens", "x", Some(&list), None, cx)
    });
    assert_eq!(
        refused.unwrap_err(),
        "expected names with a text in quotes each, found { x = [] }"
    );
    assert_eq!(
        set("", Some("x"), None, cx).unwrap_err(),
        "a name is needed"
    );
    assert_eq!(events.take(), []);
}

/// What the user's file says is taken to another, where what it does not speak of stays.
#[gpui::test]
fn the_settings_of_a_file_are_given_and_taken(cx: &mut TestAppContext) {
    let files = Files::new("transfer");
    let text = "wrap = true\n[editor]\nsize = 40\nfont = 'A'\n[languages.rust.editor]\nsize = 2\n\
                [acme.tool]\nlevel = 3\n'check.on' = 'x'\n[acme.tool.more]\non = true\n";
    files.write(&files.user(), text);
    let (settings, _) = open(&files, cx);
    let said = settings.read_with(cx, |settings, _| settings.said_by_user().unwrap());
    let said: Vec<_> = said
        .iter()
        .map(|(key, it)| format!("{key} = {it}"))
        .collect();
    // Not the size, which is too large; and those of a plugin that is not there.
    let expected = [
        "acme.tool.check.on = x",
        "acme.tool.level = 3",
        "acme.tool.more.on = true",
        "editor.font = A",
        "languages.rust.editor.size = 2",
        "wrap = true",
    ];
    assert_eq!(said, expected);

    files.write(
        &files.user(),
        "# Mine\n[editor]\nsize = 5 # big\nfont = 'B'\n",
    );
    // By whole names, or in groups.
    let new = "\"editor.font\" = 'C'\n\"languages.rust.editor.size\" = 3\n\
               \"acme.tool.level\" = 3\nother = 1\n[editor]\nsize = 40\n";
    let new = toml::from_str(new).unwrap();
    let (taken, wrong) = settings
        .update(cx, |settings, cx| settings.set_all(&new, cx))
        .unwrap();
    let mut wrong: Vec<_> = wrong.into_iter().filter_map(|it| it.key).collect();
    wrong.sort();
    assert_eq!(
        (taken, wrong),
        (3, vec!["editor.size".into(), "other".into()])
    );
    let text = fs::read_to_string(files.user()).unwrap();
    let start = "# Mine\n[editor]\nsize = 5 # big\nfont = \"C\"\n";
    assert!(text.starts_with(start), "{text}");
    let said = settings.read_with(cx, |settings, _| settings.said_by_user().unwrap());
    let said: Vec<_> = said
        .iter()
        .map(|(key, it)| format!("{key} = {it}"))
        .collect();
    let expected = [
        "acme.tool.level = 3",
        "editor.font = C",
        "editor.size = 5",
        "languages.rust.editor.size = 3",
    ];
    assert_eq!(said, expected);

    // What it says already stays as it is written.
    let text = "[editor]\nfont = 'C' # mine\n[languages]\nrust = { editor.size = 3 }\n\
                [acme]\ntool = { level = 3 }\n";
    files.write(&files.user(), text);
    let taken = settings.update(cx, |settings, cx| settings.set_all(&new, cx));
    assert_eq!(taken.unwrap().0, 3);
    assert_eq!(fs::read_to_string(files.user()).unwrap(), text);

    // A file that is not right is not written over.
    files.write(&files.user(), "wrap = \n");
    let taken = settings.update(cx, |settings, cx| settings.set_all(&new, cx));
    assert!(taken.is_err());
    assert_eq!(fs::read_to_string(files.user()).unwrap(), "wrap = \n");
}

/// The user's file can be a link to one that another program keeps in step (decision-90): it
/// is followed when it changes, and when it is written.
#[cfg(unix)]
#[gpui::test]
fn a_file_that_is_a_link_is_read_and_written_where_it_is(cx: &mut TestAppContext) {
    let files = Files::new("link");
    let kept = files.0.join("synced/settings.toml");
    files.write(&kept, "wrap = true\n");
    fs::create_dir_all(files.user().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&kept, files.user()).unwrap();
    let (settings, _) = open(&files, cx);
    let wrap = |cx: &TestAppContext| settings.read_with(cx, |it, _| it.get::<bool>("wrap", None));
    assert_eq!(wrap(cx), Some(true));

    // Put in the place of the old one, as such programs do.
    let new = files.0.join("synced/new");
    files.write(&new, "wrap = false\n");
    fs::rename(&new, &kept).unwrap();
    cx.executor().advance_clock(READ_INTERVAL);
    cx.run_until_parked();
    assert_eq!(wrap(cx), Some(false));

    settings.update(cx, |settings, cx| {
        let on = Value::Bool(true);
        settings.set("wrap", Some(&on), None, cx).unwrap();
    });
    assert_eq!(fs::read_to_string(&kept).unwrap(), "wrap = true\n");
    assert!(files.user().is_symlink());
}

/// Makes a named pipe at `path`. Who waits for somebody to write in it is let go after a while,
/// with nothing read, so that a test fails and does not hang. To be kept until its end.
#[cfg(unix)]
fn pipe_at(path: &Path) -> std::sync::mpsc::Sender<()> {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;

    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
    let (done, ended) = channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let wait = || ended.recv_timeout(Duration::from_secs(10));
        while wait() == Err(RecvTimeoutError::Timeout) {
            // To read too, which does not wait for a reader.
            let writer = std::fs::File::options().read(true).write(true).open(&path);
            std::thread::sleep(Duration::from_millis(200));
            drop(writer);
        }
    });
    done
}

/// The folder of a project may be of somebody else, who can have put anything there.
#[cfg(unix)]
#[gpui::test]
fn a_projects_file_that_is_no_file_is_told_and_not_waited_for(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;

    let files = Files::new("no-file");
    let _pipe = pipe_at(&files.0.join("pipe"));
    let (settings, _) = open(&files, cx);
    for (name, leads, what) in [
        ("one", files.0.join("pipe"), "a named pipe"),
        ("two", "/dev/null".into(), "a device"),
        ("three", files.0.clone(), "a folder"),
    ] {
        let file = files.0.join(name).join(PROJECT_FILE);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        symlink(leads, &file).unwrap();
        let folder = files.0.join(name);
        let _open = settings.update(cx, |settings, cx| settings.open_project(&folder, cx));
        settings.read_with(cx, |settings, _| {
            let told: Vec<_> = settings.problems().map(|it| &*it.reason).collect();
            assert_eq!(told, [format!("it is {what}, not a file")]);
        });
    }
}

/// What was asked of a disk that answers when a test says: which file, and where its text goes.
type Asked = Rc<RefCell<Vec<(PathBuf, async_channel::Sender<FileText>)>>>;

/// From now on what is under `folder` is on a disk that answers when it is told to.
fn use_silent_disk(settings: &Entity<Settings>, folder: &Path, cx: &mut TestAppContext) -> Asked {
    let asked = Asked::default();
    let (folder, asks) = (folder.to_path_buf(), asked.clone());
    settings.update(cx, |settings, _| {
        settings.read_with(Duration::ZERO, move |file| {
            let file = file.to_path_buf();
            if !file.starts_with(&folder) {
                return Box::pin(async move { read_file(&file) });
            }
            let (answer, answered) = async_channel::bounded(1);
            asks.borrow_mut().push((file, answer));
            Box::pin(async move { answered.recv().await.unwrap_or(Ok(None)) })
        });
    });
    asked
}

fn answer(asked: &Asked, number: usize, text: &str, cx: &mut TestAppContext) {
    let to = asked.borrow()[number].1.clone();
    to.try_send(Ok(Some(text.into()))).unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn a_disk_that_does_not_answer_holds_up_nothing_and_is_asked_once(cx: &mut TestAppContext) {
    let files = Files::new("silent");
    let folder = files.0.join("project");
    files.write(&files.user(), "editor.size = 2\n");
    let (settings, events) = open(&files, cx);
    let asked = use_silent_disk(&settings, &folder, cx);
    let project = settings.update(cx, |settings, cx| settings.open_project(&folder, cx));
    let state = |cx: &mut TestAppContext| {
        settings.update(cx, |settings, cx| {
            let size = settings.get::<i64>("editor.size", Some(&folder));
            let awaited = settings.is_awaited(&folder, cx);
            (size, settings.is_known(&folder), awaited)
        })
    };
    assert_eq!(state(cx), (Some(2), false, true));

    // The user's file is read all the same.
    files.write(&files.user(), "editor.size = 3\n");
    let both = [None, Some(&project)].map(|it| changed(it, &["editor.size"]));
    assert_eq!(read_again(&events, cx), both);
    for _ in 0..20 {
        assert_eq!(read_again(&events, cx), []);
    }
    // It is asked once, and what waits for it does not for ever.
    assert_eq!(asked.borrow().len(), 1);
    assert_eq!(state(cx), (Some(3), false, false));

    // It counts when it comes. What is wrong in it is told once.
    answer(&asked, 0, "editor.size = 8\nwrap = 1\n", cx);
    let told = events.take();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(matches!(&told[0], SettingsEvent::Problems(all) if all.len() == 1));
    assert_eq!(told[1], changed(Some(&project), &["editor.size"]));
    assert_eq!(state(cx), (Some(8), true, false));
    assert_eq!(read_again(&events, cx), []);
    answer(&asked, 1, "editor.size = 8\nwrap = 1\n", cx);
    assert_eq!(events.take(), []);
}

#[gpui::test]
fn what_comes_late_does_not_go_over_what_is_newer(cx: &mut TestAppContext) {
    let files = Files::new("late");
    let folder = files.0.join("project");
    let file = folder.join(PROJECT_FILE);
    files.write(&file, "editor.size = 2\n");
    let (settings, events) = open(&files, cx);
    let asked = use_silent_disk(&settings, &folder, cx);
    let open = |cx: &mut TestAppContext| {
        settings.update(cx, |settings, cx| settings.open_project(&folder, cx))
    };
    let size = |cx: &mut TestAppContext| {
        settings.read_with(cx, |it, _| it.get::<i64>("editor.size", Some(&folder)))
    };
    let project = open(cx);
    // The user changes it while it is read.
    settings
        .update(cx, |settings, cx| {
            let five = Value::Integer(5);
            settings.set("editor.size", Some(&five), Some(&folder), cx)
        })
        .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "editor.size = 5\n");
    answer(&asked, 0, "editor.size = 2\n", cx);
    assert_eq!(size(cx), Some(5));

    // Closed while it is read, and opened again: that was for the one before.
    read_again(&events, cx);
    drop(project);
    let _project = open(cx);
    assert_eq!(asked.borrow().len(), 3);
    assert_eq!(size(cx), Some(4));
    answer(&asked, 2, "editor.size = 7\n", cx);
    answer(&asked, 1, "editor.size = 6\n", cx);
    assert_eq!(size(cx), Some(7));
}

#[gpui::test]
fn nothing_is_written_while_the_disk_still_has_something_to_write(cx: &mut TestAppContext) {
    let files = Files::new("still-writing");
    files.write(&files.user(), "wrap = false\n");
    let (settings, _) = open(&files, cx);
    let set = |cx: &mut TestAppContext| {
        settings.update(cx, |it, cx| {
            it.set("wrap", Some(&Value::Bool(true)), None, cx)
        })
    };
    let writing = settings.read_with(cx, |it, _| it.user.as_ref().unwrap().writing.clone());
    assert_eq!(set(cx), Err("the disk does not answer".into()));
    assert_eq!(fs::read_to_string(files.user()).unwrap(), "wrap = false\n");
    drop(writing);
    assert_eq!(set(cx), Ok(()));
    assert_eq!(set(cx), Ok(()));
    assert_eq!(fs::read_to_string(files.user()).unwrap(), "wrap = true\n");

    // What does not end is not waited for.
    let (end, ended) = mpsc::channel::<()>();
    let late = within(Duration::from_millis(20), move || ended.recv().is_ok());
    assert_eq!(late, None);
    drop(end);
    assert_eq!(within(Duration::from_secs(10), || 1), Some(1));
}

#[test]
fn a_late_write_does_not_go_over_what_is_newer() {
    let files = Files::new("write-over");
    let (file, old) = (files.user(), Some("wrap = false\n".to_owned()));
    let write = |until| write_over(&file, &old, "wrap = true\n", until).is_ok();
    let soon = Instant::now() + Duration::from_secs(60);
    files.write(&file, "wrap = false\n");
    assert!(!write(Instant::now() - Duration::from_millis(1)));
    files.write(&file, "size = 1\n");
    assert!(!write(soon));
    assert_eq!(fs::read_to_string(&file).unwrap(), "size = 1\n");
    files.write(&file, "wrap = false\n");
    assert!(write(soon));
    assert_eq!(fs::read_to_string(&file).unwrap(), "wrap = true\n");
}

#[gpui::test]
fn what_a_file_that_cannot_be_read_says_is_not_known(cx: &mut TestAppContext) {
    let files = Files::new("unread");
    let folder = files.0.join("project");
    let file = folder.join(PROJECT_FILE);
    fs::create_dir_all(&file).unwrap();
    let (settings, events) = open(&files, cx);
    let _project = settings.update(cx, |it, cx| it.open_project(&folder, cx));
    let state = |cx: &mut TestAppContext| {
        settings.read_with(cx, |it, cx| {
            (it.is_known(&folder), it.is_awaited(&folder, cx))
        })
    };
    assert_eq!(state(cx), (false, false));
    fs::remove_dir(&file).unwrap();
    read_again(&events, cx);
    assert_eq!(state(cx), (true, false));
    // What it said is known still when it cannot be read any more.
    fs::create_dir_all(&file).unwrap();
    read_again(&events, cx);
    assert_eq!(state(cx), (true, false));
}
