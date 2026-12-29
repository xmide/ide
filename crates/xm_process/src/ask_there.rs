//! Questions of a process of another machine, where there is no xmide to ask with.
//!
//! What asks there is a script in a folder that only this user can reach. It writes its question
//! in the folder and waits at a named pipe for the answer, which is never on a disk. Three
//! programs are started there, each through [`Programs`], so on any machine a folder can be on,
//! with nothing but `sh` and what comes with it:
//!
//! - the process, by [`PROCESS`], which makes the folder and the script before, and names it in
//!   the variables;
//! - [`LISTENER`], beside it, which prints the questions as they come, and that who asked ended.
//!   It ends when its input does, also when the connection is lost, and the folder goes with it;
//! - [`ANSWER`], for each answer, which copies its input to the pipe. So what the user types goes
//!   as what is typed to any program there: it is not in the arguments nor the environment of
//!   one, where others could read it.
//!
//! The folder has a name chosen here, for the three to find it without waiting for one another. It
//! is in the user's home folder and never where others can write: they can see its name among
//! the arguments, and could make one in its place. Where there is no home folder to run a script
//! from, the variables are not set, and the process fails as it does with nobody to ask.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use super::LONGEST;
use crate::{Pipes, Program, Programs, StartError, is_variable, token};

/// Asks: the question is its argument. It fails if nobody hears it within ten seconds, if there
/// is no answer, and once the folder or the listener is gone. Given its own name it does nothing.
const ASK: &str = r#"#!/bin/sh
[ "$1" = "$0" ] && exit 0
d=${0%/*} a=${0%/*}/a.$$ n=0
until [ -s "$d/heard" ]; do
    [ $n -lt 100 ] && [ -d "$d" ] || exit 1
    sleep 0.1 2>/dev/null || { sleep 1; n=$((n + 9)); }
    n=$((n + 1))
done
read -r listener < "$d/heard" || exit 1
umask 077
mkfifo "$a" || exit 1
printf '%s\n%s' "$SSH_ASKPASS_PROMPT" "$1" > "$d/q.$$" || exit 1
kill -0 "$listener" && echo "asks $$" > "$d/q" || exit 1
cat "$a" & c=$!
(
    while [ -p "$a" ] && kill -0 "$listener"; do sleep 0.2 || sleep 1; done
    kill $c
) >/dev/null 2>&1 & w=$!
trap 'kill $c $w 2>/dev/null; exit 1' HUP INT TERM
wait $c
kill $w 2>/dev/null
[ -e "$d/ok.$$" ]
"#;

/// Runs the words from `$4`, with the variables that `$2` names set to the script `$3`, in the
/// folder of the name `$1`. That is left to the listener, if there is one or it still comes: what
/// the process started may go on, and ask. Those that a machine that was turned off left there go
/// first, after a day.
const PROCESS: &str = r#"gone() { ! { read -r listener < "$d/heard" && kill -0 "$listener"; } 2>/dev/null; }
for d in "$HOME"/.xmide-ask-*; do
    [ -n "$(find "$d" -prune -mtime +0 2>/dev/null)" ] && gone && rm -rf "$d"
done
d=$HOME/.xmide-ask-$1 names=$2 ask=$3
shift 3
if [ -n "$HOME" ] && (umask 077 && mkdir "$d" && printf '%s' "$ask" > "$d/ask" &&
    chmod 700 "$d/ask" && "$d/ask" "$d/ask" && mkfifo "$d/q") 2>/dev/null; then
    for name in $names; do export "$name=$d/ask"; done
fi
trap i=1 INT
"$@"
code=$?
if [ -s "$d/heard" ]; then
    gone && rm -rf "$d"
else
    (sleep 12; gone && rm -rf "$d") </dev/null >/dev/null 2>&1 &
fi
exit $code"#;

/// Prints the questions in the folder of the name `$1`: `asks`, a number, the hint and the text
/// on lines of their own, up to a zero; and `over` with the number when who asked ended, which
/// may leave what it started waiting at its pipe.
const LISTENER: &str = r#"d=$HOME/.xmide-ask-$1
exec 4<&0
nap() { sleep 0.2 2>/dev/null || sleep 1; }
(
    cat <&4
    # What is made in it just then keeps it there: who asks may go on after the process.
    for n in 1 2 3 4 5; do rm -rf "$d" && break; nap; done
    kill $$
) >/dev/null 2>&1 &
n=0
until [ -p "$d/q" ]; do
    [ $n -lt 50 ] || exit 1
    n=$((n + 1))
    nap
done
exec 3<>"$d/q"
echo $$ > "$d/heard"
while read -r what id <&3; do
    case $what in
    asks)
        echo "asks $id"
        cat "$d/q.$id"
        printf '\0'
        rm -f "$d/q.$id"
        (
            while kill -0 "$id"; do nap; done
            echo "over $id" >&3
        ) >/dev/null 2>&1 &
        ;;
    over)
        [ -p "$d/a.$id" ] && : <>"$d/a.$id"
        rm -f "$d/a.$id" "$d/ok.$id"
        printf 'over %s\0' "$id"
        ;;
    esac
done"#;

/// Gives its input to who asked as `$2`, in the folder of the name `$1`, or with `$3` other than
/// `yes` nothing, which is no answer. Fails only if it cannot be done, not if who asked is gone.
/// What it opens may be a file that this makes, if the pipe goes just then: nothing is
/// written in one.
const ANSWER: &str = r#"d=$HOME/.xmide-ask-$1
a=$d/a.$2
[ -p "$a" ] || exit 0
[ "$3" = yes ] && : > "$d/ok.$2"
# It waits here for the other end, which may be gone just now.
(while [ -p "$a" ]; do sleep 0.2 || sleep 1; done; kill $$) </dev/null >/dev/null 2>&1 & w=$!
exec 3>"$a" || exit 0
if [ -f "$a" ]; then
    rm -f "$a" "$d/ok.$2"
elif [ "$3" = yes ]; then
    cat >&3
fi
kill $w 2>/dev/null
exit 0"#;

/// What a shell says of a program that was ended, as [`ANSWER`] is when who asked is gone.
const ENDED: i32 = 128 + 15;

/// The script `script`, run by `sh` with `words`.
fn sh(script: &str, words: &[&str]) -> Vec<String> {
    let first = ["-c", script, "sh"].into_iter();
    first
        .chain(words.iter().copied())
        .map(str::to_owned)
        .collect()
}

/// Hears what a process of another machine asks, while it is there.
pub struct ListenerThere {
    questions: Receiver<(String, String, super::Reply)>,
    input: Input,
}

/// The input of the listener. Closed, it ends, and with it whatever waits for an answer.
type Input = Arc<Mutex<Option<ChildStdin>>>;

fn close(input: &Input) {
    input.lock().unwrap_or_else(PoisonError::into_inner).take();
}

impl Drop for ListenerThere {
    fn drop(&mut self) {
        close(&self.input);
    }
}

/// The home folder that the process is given, if it is another: it has to be that of the three.
type Home = Vec<(String, String)>;

/// The way back to a question of another machine.
#[derive(Clone)]
pub(super) struct Reply {
    programs: Arc<dyn Programs>,
    token: Arc<str>,
    home: Arc<Home>,
    input: Input,
    /// The number of who asked.
    id: String,
    is_over: Arc<AtomicBool>,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ReplyThere").field(&self.id).finish()
    }
}

/// Starts a program as `programs` does, that may ask the user something: each of the variables
/// `ask_with` names what it is to ask with. What it asks comes to the listener.
///
/// # Errors
/// If one of the two programs cannot be started, and for a name that no variable can have.
pub fn start_asking_there(
    programs: &Arc<dyn Programs>,
    (program, args): (&str, &[String]),
    env: &[(String, String)],
    folder: &Path,
    ask_with: &[String],
) -> Result<(Program, Pipes, ListenerThere), StartError> {
    if let Some(name) = ask_with.iter().find(|it| !is_variable(it)) {
        return Err(StartError {
            program: program.to_owned(),
            reason: format!("{name:?} cannot be the name of a variable"),
            not_found: false,
        });
    }
    let (send, questions) = mpsc::channel();
    let token: Arc<str> = token().into();
    let home: Home = env
        .iter()
        .filter(|(name, _)| name == "HOME")
        .cloned()
        .collect();
    let listener = sh(LISTENER, &[&token]);
    let (listener, listens) = programs.start("sh", &listener, &home, Path::new("/"))?;
    let mut words = sh(PROCESS, &[&token, &ask_with.join(" "), ASK, program]);
    words.extend(args.iter().cloned());
    let started = programs.start("sh", &words, env, folder);
    let input: Input = Arc::new(Mutex::new(Some(listens.stdin)));
    let heard = ListenerThere {
        questions,
        input: input.clone(),
    };

    let (programs, home) = (programs.clone(), Arc::new(home));
    let (mut output, errors) = (listens.stdout, listens.stderr);
    let of_errors = listener.clone();
    // What it says goes nowhere: without it nothing is asked, and the process fails.
    thread::spawn(move || of_errors.read_stderr(errors, |_| ()));
    thread::spawn(move || {
        let open: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::default();
        let end = |ends: &dyn Fn(&str) -> bool| {
            let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
            open.retain(|(id, is_over)| {
                is_over.fetch_or(ends(id), Ordering::Release);
                !ends(id)
            });
        };
        let _ = each_message(&mut output, |message, is_whole| {
            let (first, rest) = message.split_once('\n').unwrap_or((message, ""));
            let Some((what, id)) = first.split_once(' ') else {
                return;
            };
            if what == "over" {
                return end(&|open| open == id);
            }
            let is_over = Arc::new(AtomicBool::new(false));
            let reply = Reply {
                programs: programs.clone(),
                token: token.clone(),
                home: home.clone(),
                input: input.clone(),
                id: id.to_owned(),
                is_over: is_over.clone(),
            };
            let reply = super::Reply::there(reply);
            // One that is longer is not asked: nobody would read it. Dropped, it has its answer.
            if let Some((hint, text)) = rest.split_once('\n').filter(|_| is_whole) {
                let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
                open.push((id.to_owned(), is_over));
                let _ = send.send((hint.to_owned(), text.to_owned(), reply));
            }
        });
        end(&|_| true);
        listener.wait_for_exit();
    });
    // Without it the listener ends, as its input is closed.
    let (started, pipes) = started?;
    Ok((started, pipes, heard))
}

/// Gives `take` each message of `output`, which end with a zero, and whether it is whole: of a
/// longer one only the start is kept.
fn each_message(output: &mut impl Read, mut take: impl FnMut(&str, bool)) -> io::Result<()> {
    let longest = LONGEST as usize;
    let (mut chunk, mut message) = ([0; 4096], Vec::new());
    loop {
        let read = match output.read(&mut chunk)? {
            0 => return Ok(()),
            read => &chunk[..read],
        };
        let mut pieces = read.split(|byte| *byte == 0).peekable();
        while let Some(piece) = pieces.next() {
            message.extend_from_slice(piece);
            message.truncate(longest + 1);
            // The last piece has no end yet.
            if pieces.peek().is_some() {
                let is_whole = message.len() <= longest;
                take(&String::from_utf8_lossy(&message), is_whole);
                message.clear();
            }
        }
    }
}

impl ListenerThere {
    /// A question that is waiting, if there is one: its hint and its text.
    pub fn question(&self) -> Option<(String, String, super::Reply)> {
        self.questions.try_recv().ok()
    }
}

impl Reply {
    /// Returns at once: it takes a trip.
    pub(super) fn send(self, answer: Option<&str>) {
        if self.is_over() {
            return;
        }
        let answer = answer.map(|it| format!("{it}\n"));
        thread::spawn(move || {
            let how = if answer.is_some() { "yes" } else { "no" };
            let words = sh(ANSWER, &[&self.token, &self.id, how]);
            let started = self
                .programs
                .start("sh", &words, &self.home, Path::new("/"));
            let Ok((program, mut pipes)) = started else {
                return close(&self.input);
            };
            if let Some(answer) = answer {
                let _ = pipes.stdin.write_all(answer.as_bytes());
            }
            drop(pipes.stdin);
            program.read_stderr(pipes.stderr, |_| ());
            // Who asked would wait for ever for an answer that nobody can give any more.
            if !matches!(program.wait_for_exit().code, None | Some(0 | ENDED)) {
                close(&self.input);
            }
        });
    }

    /// Whether who asked ended, or nobody hears it any more.
    pub(super) fn is_over(&self) -> bool {
        self.is_over.load(Ordering::Acquire)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::LocalPrograms;

    /// This machine as another one, whose tools are first looked for here.
    struct There(String);

    impl Programs for There {
        fn start(
            &self,
            program: &str,
            args: &[String],
            env: &[(String, String)],
            folder: &Path,
        ) -> Result<(Program, Pipes), StartError> {
            let path = format!("{}:{}", self.0, std::env::var("PATH").unwrap());
            let env = [env, &[("PATH".to_owned(), path)]].concat();
            LocalPrograms.start(program, args, &env, folder)
        }
    }

    fn until(what: &str, is_so: impl Fn() -> bool) {
        let started = Instant::now();
        while !is_so() {
            assert!(started.elapsed().as_secs() < 30, "timed out: {what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// What the process started asks at the very moment the folder goes, after the process: its
    /// pipe is made once what was in the folder is gone and the folder is not.
    #[test]
    fn the_folder_goes_also_if_something_is_made_in_it_as_it_goes() {
        let home = std::env::temp_dir().join(format!("xmide-asks-{}", token()));
        let tools = home.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let at = tools.display();
        let tool = |name: &str, script: String| {
            let path = tools.join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        };
        tool(
            "mkfifo",
            format!(
                "PATH=${{PATH#*:}}
                case $1 in */a.*)
                    : > '{at}/asks'
                    until [ -e '{at}/goes' ]; do sleep 0.05; done;;
                esac
                mkfifo \"$1\" || exit
                [ ! -e '{at}/goes' ] || : > '{at}/made'"
            ),
        );
        // The first time it does what it does anyway, in that order, and fails as it does.
        tool(
            "rm",
            format!(
                "PATH=${{PATH#*:}}
                if [ \"$1\" = -rf ] && mkdir '{at}/first' 2>/dev/null; then
                    rm -f \"$2\"/*
                    : > '{at}/goes'
                    until [ -e '{at}/made' ]; do sleep 0.05; done
                    rmdir \"$2\" 2>/dev/null; exit
                fi
                exec rm \"$@\""
            ),
        );
        let programs: Arc<dyn Programs> = Arc::new(There(at.to_string()));
        let script = format!(
            "\"$ASK\" late >/dev/null 2>&1 &
            until [ -e '{at}/asks' ]; do sleep 0.05; done"
        );
        let env = [("HOME".to_owned(), home.display().to_string())];
        let args = ["-c".to_owned(), script];
        let names = ["ASK".to_owned()];
        let started = start_asking_there(&programs, ("sh", &args), &env, &home, &names);
        let (program, _pipes, listener) = started.unwrap();
        assert_eq!(program.wait_for_exit().code, Some(0));
        let is_there = || {
            let mut all = fs::read_dir(&home).unwrap().flatten();
            all.any(|it| it.file_name().to_string_lossy().starts_with(".xmide-ask-"))
        };
        assert!(is_there());
        drop(listener);
        until("what is made as it goes", || tools.join("made").exists());
        until("the folder goes", || !is_there());
        fs::remove_dir_all(&home).unwrap();
    }
}
