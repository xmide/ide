//! What a process of a plugin asks reaches who can ask the user, and the answer goes back to it
//! (decision-107): with the real xmide as the program it is told to ask with, and as on another
//! machine, where that is a script.
#![cfg(unix)]

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use xm_plugin_host::{SidecarAsks, SidecarEvent, SidecarSpec, Sidecars};
use xm_process::ask::QuestionKind;
use xm_process::{LocalPrograms, Pipes, Program, Programs, StartError};
use xm_ssh::SshPrograms;
use xm_ssh::test_server::{Server, run as run_there};

/// See [`run`].
const LATE: &str = "late";
/// See [`run`].
const UNANSWERED: &str = "unanswered";

/// What a process asked, what it printed and the code it ended with.
type Ran = (Vec<(String, QuestionKind)>, String, Option<i32>);

/// Runs `script` and gives `answers` to what it asks. To one that is `LATE` nothing is answered
/// until nobody waits for it, and the script is given a line; to one that is `UNANSWERED`
/// neither, and no line is given; with none left the question is closed. With `there` it runs where that starts programs, as if it was another machine.
fn run(there: Option<Arc<dyn Programs>>, script: &str, answers: &[&str]) -> Ran {
    let (events, happened) = mpsc::channel();
    let mut sidecars = Sidecars::new(move |event| drop(events.send(event)));
    let (questions, asked) = mpsc::channel::<SidecarAsks>();
    let spec = SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: Vec::new(),
    };
    let asker = Path::new(env!("CARGO_BIN_EXE_xmide"));
    let names = ["CARDS_ASKPASS".to_owned(), "OTHER_ASKPASS".to_owned()];
    let on_ask = move |asks| drop(questions.send(asks));
    let process = match there {
        None => sidecars.start_asking(&spec, (asker, &names), on_ask),
        Some(there) => sidecars.start_asking_through(&there, &spec, &names, on_ask),
    };
    let process = process.unwrap();
    let mut answers = answers.iter();
    let (mut all, mut open) = (Vec::new(), Vec::new());
    let (mut first, mut no_more) = (None, None);
    // Ends when the process does.
    while let Ok(asks) = asked.recv_timeout(Duration::from_secs(30)) {
        let question = match asks {
            SidecarAsks::Question(question) => question,
            SidecarAsks::Over(id) => {
                open.retain(|(open, _)| *open != id);
                continue;
            }
            SidecarAsks::NoMore(process) => {
                assert_eq!(no_more.replace(process), None);
                continue;
            }
        };
        // All of them are of one process.
        let first = *first.get_or_insert(question.id);
        assert_eq!((question.process, no_more), (first, None));
        all.push((question.text, question.kind));
        let late = match answers.next() {
            Some(&LATE) => {
                sidecars.write(process, b"\n").unwrap();
                Some(question.reply)
            }
            Some(&UNANSWERED) => Some(question.reply),
            Some(answer) => {
                question.reply.send(Some(answer));
                None
            }
            None => None,
        };
        open.push((question.id, late));
    }
    assert!(open.is_empty(), "each question is said to be over");
    assert_eq!(no_more, first, "and that no more comes");
    let mut printed = String::new();
    loop {
        match happened.recv_timeout(Duration::from_secs(30)).unwrap() {
            SidecarEvent::Output { bytes, .. } => printed += &String::from_utf8_lossy(&bytes),
            SidecarEvent::Exited { code, .. } => return (all, printed, code),
        }
    }
}

/// This machine, and this one as if it was another.
fn both() -> [Option<Arc<dyn Programs>>; 2] {
    [None, Some(Arc::new(LocalPrograms))]
}

#[test]
fn a_process_is_answered_by_the_user_and_fails_without_an_answer() {
    for there in both() {
        is_answered(there);
    }
}

fn is_answered(there: Option<Arc<dyn Programs>>) {
    let script = r#"
        name=$("$CARDS_ASKPASS" "Username for 'the deck': ") || exit 3
        word=$("$OTHER_ASKPASS" "Password for '$name': ") || exit 4
        ls -ld "$(dirname "${XMIDE_ASKPASS_SOCKET:-$CARDS_ASKPASS}")" | cut -c1-10
        echo "$name: $word""#;
    let name = ("Username for 'the deck': ".to_owned(), QuestionKind::Text);
    let word = ("Password for 'ana': ".to_owned(), QuestionKind::Secret);
    let (asked, printed, code) = run(there.clone(), script, &["ana", "+one\u{f1} two"]);
    assert_eq!(asked, [name.clone(), word.clone()]);
    assert_eq!(
        (printed.as_str(), code),
        ("drwx------\nana: +one\u{f1} two\n", Some(0))
    );
    // The question is closed: the process is told that there is no answer.
    let (asked, printed, code) = run(there.clone(), script, &["ana"]);
    assert_eq!(asked, [name.clone(), word]);
    assert_eq!((printed.as_str(), code), ("", Some(4)));
    assert_eq!(run(there.clone(), script, &[]).2, Some(3));
}

#[test]
fn a_question_is_over_when_who_asked_ends() {
    for there in both() {
        is_over(there);
    }
}

fn is_over(there: Option<Arc<dyn Programs>>) {
    // The one that asks is ended, as ssh does once the key is touched, and the process goes on.
    let script = r#"
        SSH_ASKPASS_PROMPT=none "$CARDS_ASKPASS" "Touch the key" & asker=$!
        read go; kill $asker; wait $asker 2>/dev/null
        word=$("$CARDS_ASKPASS" "Password: ") && echo "$word""#;
    let (asked, printed, code) = run(there.clone(), script, &[LATE, "one"]);
    let touch = ("Touch the key".to_owned(), QuestionKind::Nothing);
    assert_eq!(
        asked,
        [touch, ("Password: ".to_owned(), QuestionKind::Secret)]
    );
    assert_eq!((printed.as_str(), code), ("one\n", Some(0)));
    // The process ends while it is asked.
    let script = r#""$CARDS_ASKPASS" "Password: " >/dev/null 2>&1 & read go; kill $!; exit 5"#;
    assert_eq!(run(there.clone(), script, &[LATE]).2, Some(5));
    // What it started goes on after it, and is answered.
    let script =
        r#"(sleep 0.3; word=$("$CARDS_ASKPASS" "Password: "); echo "late $word") & exit 5"#;
    let (asked, printed, code) = run(there.clone(), script, &["one"]);
    assert_eq!(asked.len(), 1);
    assert_eq!((printed.as_str(), code), ("late one\n", Some(5)));
    // More than a person reads is not asked.
    let script = r#""$CARDS_ASKPASS" "$(head -c 60000 /dev/zero | tr '\0' 'a')""#;
    assert_eq!(
        run(there.clone(), script, &["yes"]),
        (Vec::new(), String::new(), Some(1))
    );
}

/// Keeps the words and the variables that programs are started with.
struct Seen(SshPrograms, Mutex<Vec<String>>);

impl Programs for Seen {
    fn start(
        &self,
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        let values = env.iter().map(|(_, value)| value);
        let words = args.iter().chain(values).cloned();
        self.1.lock().unwrap().extend(words);
        self.0.start(program, args, env, folder)
    }
}

/// Waits for `path` to be gone, on this machine, which is the other one too.
fn is_gone(path: &str) -> bool {
    let waited = std::time::Instant::now();
    while Path::new(path).exists() {
        if waited.elapsed().as_secs() > 10 {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn a_process_over_ssh_is_answered_and_the_answer_is_not_left_there() {
    let Some(server) = Server::start("process-asks") else {
        return;
    };
    let connection = server.open("test").unwrap();
    assert_eq!(run_there(&connection, "echo in").as_deref(), Ok("in"));
    let there = Arc::new(Seen(SshPrograms::new(&connection), Mutex::default()));
    // The word is looked for in the files of the folder while the process still runs.
    let script = r#"
        word=$("$CARDS_ASKPASS" "It's 'the deck'
Password: ") || exit 4
        folder=$(dirname "$CARDS_ASKPASS")
        find "$folder" -type f -exec grep -l "$word" {} +
        echo "$word"; echo "$folder""#;
    let (asked, printed, code) = run(Some(there.clone()), script, &["one $ñ' two"]);
    let text = "It's 'the deck'\nPassword: ".to_owned();
    assert_eq!(asked, [(text, QuestionKind::Secret)]);
    let (word, folder) = printed.trim_end().split_once('\n').unwrap();
    assert_eq!((word, code), ("one $ñ' two", Some(0)));
    assert!(
        folder.contains("/.xmide-ask-") && is_gone(folder),
        "{folder}"
    );
    let seen = there.1.lock().unwrap();
    assert!(seen.len() > 3 && !seen.iter().any(|it| it.contains("one $")));
    drop(seen);

    // The connection goes while the user is asked: the question goes, and nothing stays there.
    let kept = server.folder.join("kept");
    let script = format!(
        "dirname \"$CARDS_ASKPASS\" > '{}'; \"$CARDS_ASKPASS\" 'Password: '",
        kept.display()
    );
    let closing = connection.clone();
    let at = kept.clone();
    let closes = std::thread::spawn(move || {
        while std::fs::read_to_string(&at).map_or(0, |it| it.len()) == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_secs(1));
        closing.close();
    });
    let (asked, _, code) = run(Some(there), &script, &[UNANSWERED]);
    closes.join().unwrap();
    assert_eq!(asked.len(), 1);
    assert_ne!(code, Some(0));
    let folder = std::fs::read_to_string(&kept).unwrap();
    assert!(is_gone(folder.trim_end()), "{folder}");
}
