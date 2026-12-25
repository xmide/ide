//! What a process of a plugin asks reaches who can ask the user, and the answer goes back to it
//! (decision-107): with the real xmide as the program it is told to ask with.
#![cfg(unix)]

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use xm_plugin_host::{SidecarAsks, SidecarEvent, SidecarSpec, Sidecars};
use xm_process::ask::QuestionKind;

/// See [`run`].
const LATE: &str = "late";

/// What a process asked, what it printed and the code it ended with.
type Ran = (Vec<(String, QuestionKind)>, String, Option<i32>);

/// Runs `script` and gives `answers` to what it asks. To one that is `LATE` nothing is answered
/// until nobody waits for it, and the script is given a line; with none left the question is
/// closed.
fn run(script: &str, answers: &[&str]) -> Ran {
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
    let process = sidecars
        .start_asking(&spec, (asker, &names), on_ask)
        .unwrap();
    let mut answers = answers.iter();
    let (mut all, mut open) = (Vec::new(), Vec::new());
    // Ends when the process does.
    while let Ok(asks) = asked.recv_timeout(Duration::from_secs(30)) {
        let question = match asks {
            SidecarAsks::Question(question) => question,
            SidecarAsks::Over(id) => {
                open.retain(|(open, _)| *open != id);
                continue;
            }
        };
        all.push((question.text, question.kind));
        let late = match answers.next() {
            Some(&LATE) => {
                sidecars.write(process, b"\n").unwrap();
                Some(question.reply)
            }
            Some(answer) => {
                question.reply.send(Some(answer));
                None
            }
            None => None,
        };
        open.push((question.id, late));
    }
    assert!(open.is_empty(), "each question is said to be over");
    let mut printed = String::new();
    loop {
        match happened.recv_timeout(Duration::from_secs(30)).unwrap() {
            SidecarEvent::Output { bytes, .. } => printed += &String::from_utf8_lossy(&bytes),
            SidecarEvent::Exited { code, .. } => return (all, printed, code),
        }
    }
}

#[test]
fn a_process_is_answered_by_the_user_and_fails_without_an_answer() {
    let script = r#"
        name=$("$CARDS_ASKPASS" "Username for 'the deck': ") || exit 3
        word=$("$OTHER_ASKPASS" "Password for '$name': ") || exit 4
        test -S "$XMIDE_ASKPASS_SOCKET" && ls -ld "$(dirname "$XMIDE_ASKPASS_SOCKET")" | cut -c1-10
        echo "$name: $word""#;
    let name = ("Username for 'the deck': ".to_owned(), QuestionKind::Text);
    let word = ("Password for 'ana': ".to_owned(), QuestionKind::Secret);
    let (asked, printed, code) = run(script, &["ana", "+one\u{f1} two"]);
    assert_eq!(asked, [name.clone(), word.clone()]);
    assert_eq!(
        (printed.as_str(), code),
        ("drwx------\nana: +one\u{f1} two\n", Some(0))
    );
    // The question is closed: the process is told that there is no answer.
    let (asked, printed, code) = run(script, &["ana"]);
    assert_eq!(asked, [name.clone(), word]);
    assert_eq!((printed.as_str(), code), ("", Some(4)));
    assert_eq!(run(script, &[]).2, Some(3));
}

#[test]
fn a_question_is_over_when_who_asked_ends() {
    // The one that asks is ended, as ssh does once the key is touched, and the process goes on.
    let script = r#"
        SSH_ASKPASS_PROMPT=none "$CARDS_ASKPASS" "Touch the key" & asker=$!
        read go; kill $asker; wait $asker 2>/dev/null
        word=$("$CARDS_ASKPASS" "Password: ") && echo "$word""#;
    let (asked, printed, code) = run(script, &[LATE, "one"]);
    let touch = ("Touch the key".to_owned(), QuestionKind::Nothing);
    assert_eq!(
        asked,
        [touch, ("Password: ".to_owned(), QuestionKind::Secret)]
    );
    assert_eq!((printed.as_str(), code), ("one\n", Some(0)));
    // The process ends while it is asked.
    let script = r#""$CARDS_ASKPASS" "Password: " >/dev/null 2>&1 & read go; kill $!; exit 5"#;
    assert_eq!(run(script, &[LATE]).2, Some(5));
    // More than a person reads is not asked.
    let script = r#""$CARDS_ASKPASS" "$(head -c 60000 /dev/zero | tr '\0' 'a')""#;
    assert_eq!(run(script, &["yes"]), (Vec::new(), String::new(), Some(1)));
}
