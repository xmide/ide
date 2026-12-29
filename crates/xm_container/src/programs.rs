//! Programs started inside a container.
//!
//! `docker exec` gives the program its words as they are, with no shell of the user's
//! in between. A small script that `sh` runs there goes to the folder and runs them.
//!
//! Ending the `docker exec` of this side does not end the program in the container. So
//! the script notes its process group in a file of its own, and stopping the program
//! ends that group with another command in the container, as on a machine reached with
//! ssh (decision-54).

use std::path::Path;
use std::process::Command;

use xm_process::{End, Pipes, Program, Programs, StartError, is_variable, token};

use crate::Docker;

/// Goes to `$1`, notes where it runs in `$2`, and runs the rest of its words: how they
/// end is how it ends, also when all are interrupted (`trap`, which is not for the words).
/// Then the file is left: one of those it started may go on, and be ended with [`STOP`].
const RUN: &str = r#"cd -- "$1" || exit 126
file=${TMPDIR:-/tmp}/$2
shift 2
trap xmide_interrupted=1 INT
(umask 077; echo $$ > "$file")
"$@"
code=$?
[ -n "$xmide_interrupted" ] || rm -f "$file"
exit $code"#;

/// Ends by force the group noted in `$1`, or the process alone. No file: it ended by
/// itself. The signal is given with `-s`: dash takes no `--` after `-KILL`.
const STOP: &str = r#"file=${TMPDIR:-/tmp}/$1
p=$(cat "$file" 2>/dev/null) || exit 0
kill -s KILL -- "-$p" 2>/dev/null || kill -s KILL "$p" 2>/dev/null
rm -f "$file""#;

/// Interrupts the group noted in `$1`, as Ctrl-C does in a terminal.
const INTERRUPT: &str = r#"p=$(cat "${TMPDIR:-/tmp}/$1" 2>/dev/null) || exit 0
kill -s INT -- "-$p" 2>/dev/null
exit 0"#;

/// What a terminal in a container is: notes where it runs in `$1`, goes to `$2` and
/// becomes the shell `$3`, or with none the one the container names in `SHELL`, or bash
/// where it is there, or `sh`.
const OPEN: &str = r#"file=${TMPDIR:-/tmp}/$1
(umask 077; echo $$ > "$file")
cd -- "$2"
[ -n "$3" ] && exec "$3"
[ -n "$SHELL" ] && exec "$SHELL" -l
command -v bash >/dev/null 2>&1 && exec bash -l
exec sh -l"#;

/// Forgets where the terminal of `$1` ran, and hangs up on its shell if `$2` is `stop`:
/// the shell ends, and with it what ran on the terminal.
const CLOSE: &str = r#"file=${TMPDIR:-/tmp}/$1
p=$(cat "$file" 2>/dev/null) || exit 0
rm -f "$file"
[ "$2" = stop ] && kill -HUP "$p" 2>/dev/null
exit 0"#;

/// What runs on this machine for a terminal in a container. A terminal that is closed
/// here hangs up on the command, which leaves the shell in the container running, and
/// with some commands does not even end itself. So the command runs beside this, with
/// the terminal as its input all the same, and a hang-up is acted on at once: the shell
/// there is hung up on too, and then the command is ended.
///
/// A command that does not answer is waited for `$6` seconds, and as long as xmide, which
/// started this, is there, for `$7` more: until the shell there is told, it goes on. Once
/// xmide is gone nobody is left to end what was started here. All of it goes then, by force,
/// and what counts the time with it: they are one group, which this leads as it has a
/// pseudo-terminal of its own.
const TERMINAL: &str = r#"docker=$1 container=$2 file=$3 open=$4 close=$5 limit=$6 more=$(($7 * 5))
shift 7
how=end child=
forget() { "$docker" exec "$container" sh -c "$close" sh "$file" "$1" </dev/null >/dev/null 2>&1; }
hang_up() {
    trap '' HUP TERM
    how=stop
    (
        sleep "$limit"
        while [ "$more" -gt 0 ] && kill -0 "$PPID" 2>/dev/null; do
            sleep 0.2
            more=$((more - 1))
        done
        kill -s KILL -- "-$$"
    ) &
    forget stop
    [ -n "$child" ] && kill "$child" 2>/dev/null
}
trap hang_up HUP TERM
exec 3<&0
"$docker" exec -it "$container" sh -c "$open" sh "$file" "$@" <&3 &
child=$!
# Closed as it was being started: it was not told to end.
[ "$how" = stop ] && kill -s KILL -- "-$$"
wait "$child"
code=$?
# Beside this, for a hang-up to be acted on meanwhile.
[ "$how" = end ] && { forget end & wait $!; }
wait "$child" 2>/dev/null
[ "$how" = stop ] && kill -s KILL -- "-$$"
exit $code"#;

/// The command of this machine that is a terminal in a container: its program and
/// arguments, for a pseudo-terminal. It starts in `folder` there and is `shell`, or with
/// none the shell the container names in `SHELL`, or `sh`. The command asks for a
/// terminal there (`-t`), which gets the size, and each new size, of the one here; when
/// the terminal here is closed, the shell there is hung up on. `None` if `folder` is not
/// text.
pub fn terminal_command(
    docker: &Docker,
    container: &str,
    folder: &Path,
    shell: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let file = format!("xmide-terminal-{}", token());
    let (program, times) = (docker.program.to_string_lossy(), docker.times);
    let limit = times.hang_up.as_secs_f32().to_string();
    let more = times.answer.saturating_sub(times.hang_up).as_secs();
    let more = more.to_string();
    let mut arguments = vec![
        "-c", TERMINAL, "sh", &program, container, &file, OPEN, CLOSE,
    ];
    arguments.extend([limit.as_str(), &more]);
    arguments.push(folder.to_str()?);
    arguments.extend(shell);
    let arguments = arguments.into_iter().map(str::to_owned).collect();
    Some(("sh".into(), arguments))
}

/// Starts programs inside a container that is running.
pub struct ContainerPrograms {
    docker: Docker,
    container: String,
}

impl ContainerPrograms {
    pub fn new(docker: &Docker, container: &str) -> Self {
        Self {
            docker: docker.clone(),
            container: container.into(),
        }
    }
}

impl Programs for ContainerPrograms {
    /// The program has the environment of the container, with `env` on top. One that is
    /// not found there is started all the same, as far as this side knows: it ends at
    /// once with code 127 and what the shell says; a folder that is not there, with 126.
    fn start(
        &self,
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        let cannot = |reason: String| StartError {
            program: program.to_owned(),
            reason,
            not_found: false,
        };
        let Some(folder) = folder.to_str() else {
            return Err(cannot("the path of its folder is not text".into()));
        };
        if let Some((name, _)) = env.iter().find(|(name, _)| !is_variable(name)) {
            return Err(cannot(format!("{name:?} cannot be the name of a variable")));
        }
        let file = format!("xmide-program-{}", token());
        let mut command = Command::new(&self.docker.program);
        command.args(["exec", "-i"]);
        for (name, value) in env {
            command.arg("-e").arg(format!("{name}={value}"));
        }
        command.args([&self.container, "sh", "-c", RUN, "sh", folder, &file]);
        command.arg(program).args(args);

        let (docker, container) = (self.docker.clone(), self.container.clone());
        let there = move |end| {
            let script = match end {
                End::Interrupt => INTERRUPT,
                End::Kill => STOP,
            };
            // Also on the thread of the window: it may not go on for long.
            let stop = docker.script(&container, script, &[&file], false);
            match docker.ask(stop, docker.times.answer) {
                Ok(stopped) if stopped.status.success() => Ok(()),
                _ => Err(
                    "It may still be running in the container, which could not be asked to stop it."
                        .to_owned(),
                ),
            }
        };
        Program::start_command(command, program, Some(Box::new(there)))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::test_container::{DEBIAN, IMAGE, Running};

    /// Runs it to its end with `input`: what it printed, what it said, and how it ended.
    fn run(
        programs: &ContainerPrograms,
        words: &[&str],
        env: &[(&str, &str)],
        folder: &str,
        input: &str,
    ) -> (String, String, Option<i32>) {
        let args: Vec<_> = words[1..].iter().map(|it| it.to_string()).collect();
        let env: Vec<_> = env
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let started = programs.start(words[0], &args, &env, Path::new(folder));
        let (program, mut pipes) = started.unwrap();
        pipes.stdin.write_all(input.as_bytes()).unwrap();
        drop(pipes.stdin);
        let said = {
            let program = program.clone();
            std::thread::spawn(move || {
                let mut said = String::new();
                program.read_stderr(pipes.stderr, |text| said += &text);
                said
            })
        };
        let mut printed = String::new();
        pipes.stdout.read_to_string(&mut printed).unwrap();
        let exit = program.wait_for_exit();
        (printed, said.join().unwrap(), exit.code)
    }

    /// How many processes of the container have `mark` among their arguments, once
    /// `wanted` says that is enough, or after a while.
    fn running(container: &Running, mark: &str, wanted: impl Fn(usize) -> bool) -> usize {
        let waited = Instant::now();
        loop {
            // Not `pgrep`, which an image may not have. The shell that looks, and what it
            // starts, are told apart by a word among its arguments.
            let look = "for it in /proc/[0-9]*/cmdline; do \
                        tr '\\0' ' ' < \"$it\" 2>/dev/null | grep -v -- \"$1\" | \
                        grep -q -- \"$0\" && echo \"$it\"; done";
            let looked = container.run(&["sh", "-c", look, mark, "xmide-looks"]);
            let found = looked.lines().count();
            if wanted(found) || waited.elapsed() > Duration::from_secs(10) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The other tools: what asks is a script, which has to run with those of any image.
    #[test]
    fn a_program_in_a_container_asks_and_is_answered() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("asks", image) else {
                continue;
            };
            let docker = crate::test_container::command();
            let programs = ContainerPrograms::new(&docker, &container.0);
            let programs: std::sync::Arc<dyn Programs> = std::sync::Arc::new(programs);
            let script = "a=$(\"$ASK\" 'Name: ') && echo \"$a\"; \"$ASK\" 'No? ' || echo none; \
                          dirname \"$ASK\"";
            let args = ["-c".to_owned(), script.to_owned()];
            let started = xm_process::ask::start_asking_there(
                &programs,
                ("sh", &args),
                &[],
                Path::new("/"),
                &["ASK".to_owned()],
            );
            let (program, mut pipes, listener) = started.unwrap();
            let waited = Instant::now();
            let question = || loop {
                if let Some((_, text, reply)) = listener.question() {
                    return (text, reply);
                }
                assert!(
                    waited.elapsed().as_secs() < 30,
                    "nothing is asked on {image}"
                );
                std::thread::sleep(Duration::from_millis(20));
            };
            let (text, reply) = question();
            assert_eq!(text, "Name: ");
            let waiting = reply.waiting().unwrap();
            assert!(!waiting.is_over());
            reply.send(Some("ana"));
            // It is not answered.
            let (text, reply) = question();
            assert_eq!(text, "No? ");
            drop(reply);
            let mut printed = String::new();
            pipes.stdout.read_to_string(&mut printed).unwrap();
            let folder = printed.strip_prefix("ana\nnone\n").expect(&printed);
            program.read_stderr(pipes.stderr, |_| ());
            assert_eq!(program.wait_for_exit().code, Some(0));
            drop(listener);
            // What takes it away is in the container, and has to hear of it first.
            let waited = Instant::now();
            let left = || container.run(&["ls", folder.trim_end()]);
            while !left().is_empty() && waited.elapsed().as_secs() < 10 {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(left(), "", "{image}");
        }
    }

    #[test]
    fn a_program_in_a_container_has_its_streams_its_folder_its_variables_and_its_end() {
        a_program_in_a_container_has_its_streams_its_folder_its_variables_and_its_end_on(IMAGE);
    }

    #[test]
    fn a_program_in_a_container_has_its_streams_its_folder_its_variables_and_its_end_with_other_tools()
     {
        a_program_in_a_container_has_its_streams_its_folder_its_variables_and_its_end_on(DEBIAN);
    }

    fn a_program_in_a_container_has_its_streams_its_folder_its_variables_and_its_end_on(
        image: &str,
    ) {
        let Some(container) = Running::start_on("programs", image) else {
            return;
        };
        let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
        let folder = "/wo'rk $(touch made) dir";
        container.run(&["mkdir", folder]);

        let script = "read line; echo \"got $line\"; echo oops >&2; pwd; exit 7";
        let (printed, said, code) = run(&programs, &["sh", "-c", script], &[], folder, "hello\n");
        assert_eq!(printed, format!("got hello\n{folder}\n"));
        assert_eq!((said.as_str(), code), ("oops\n", Some(7)));
        // Arguments and variables arrive as they are, whatever is in them.
        let odd = ["a b", "it's", "two\nlines", "$HOME `id` \"q\"", "-n", ""];
        let words = [&["printf", "[%s]"], &odd[..]].concat();
        let (printed, _, code) = run(&programs, &words, &[], folder, "");
        assert_eq!(printed, "[a b][it's][two\nlines][$HOME `id` \"q\"][-n][]");
        assert_eq!(code, Some(0));
        let value = "x y'z\n$(touch made2)";
        let show = ["sh", "-c", "printf %s \"$ODD\""];
        let (printed, _, _) = run(&programs, &show, &[("ODD", value)], folder, "");
        assert_eq!(printed, value);
        assert_eq!(container.run(&["ls", folder]), "");
        // A variable that could not be one, a program and a folder that are not there.
        let bad = [("A B".to_owned(), String::new())];
        assert!(
            programs
                .start("true", &[], &bad, Path::new(folder))
                .is_err()
        );
        let (_, said, code) = run(&programs, &["no-such-program-here"], &[], folder, "");
        assert!(code == Some(127) && said.contains("not found"), "{said}");
        let (_, _, code) = run(&programs, &["true"], &[], "/none", "");
        assert_eq!(code, Some(126));
        // Nothing is left of where they ran.
        assert_eq!(
            container.run(&["sh", "-c", "ls /tmp | grep -c xmide-program"]),
            "0\n"
        );
    }

    #[test]
    fn stopping_a_program_in_a_container_ends_it_with_those_it_started() {
        stopping_a_program_in_a_container_ends_it_with_those_it_started_on(IMAGE);
    }

    #[test]
    fn stopping_a_program_in_a_container_ends_it_with_those_it_started_with_other_tools() {
        stopping_a_program_in_a_container_ends_it_with_those_it_started_on(DEBIAN);
    }

    fn stopping_a_program_in_a_container_ends_it_with_those_it_started_on(image: &str) {
        let Some(container) = Running::start_on("stop", image) else {
            return;
        };
        let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
        // It ignores its closed input, and starts another that does too.
        let mark = "sleep 31234.25";
        let args = ["-c".to_owned(), format!("{mark} & {mark}")];
        let (program, _pipes) = programs.start("sh", &args, &[], Path::new("/")).unwrap();
        assert!(
            running(&container, mark, |found| found >= 2) >= 2,
            "it runs there"
        );
        program.set_stopping();
        program.kill();
        let exit = program.wait_for_exit();
        assert_eq!((exit.requested, exit.error), (true, None));
        assert_eq!(running(&container, mark, |found| found == 0), 0);

        // Interrupted, it can do something first, and how it ends is known.
        let script = "trap 'echo written; exit 4' INT; echo ready; while :; do sleep 0.1; done";
        let args_of = ["-c".to_owned(), script.to_owned()];
        let started = programs.start("sh", &args_of, &[], Path::new("/"));
        let (program, mut pipes) = started.unwrap();
        let mut ready = [0; 6];
        pipes.stdout.read_exact(&mut ready).unwrap();
        program.interrupt();
        let mut printed = String::new();
        pipes.stdout.read_to_string(&mut printed).unwrap();
        assert_eq!(printed, "written\n");
        assert_eq!(program.wait_for_exit().code, Some(4));

        // One that it started and goes on is still ended with it.
        let args_of = ["-c".to_owned(), format!("{mark} & echo ready; wait")];
        let started = programs.start("sh", &args_of, &[], Path::new("/"));
        let (program, mut pipes) = started.unwrap();
        pipes.stdout.read_exact(&mut ready).unwrap();
        program.interrupt();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(running(&container, mark, |found| found == 1), 1);
        program.kill();
        assert_eq!(program.wait_for_exit().error, None);
        assert_eq!(running(&container, mark, |found| found == 0), 0);

        // The container goes first: it cannot be stopped there, and its end says so.
        let (program, _pipes) = programs.start("sh", &args, &[], Path::new("/")).unwrap();
        assert!(
            running(&container, mark, |found| found >= 2) >= 2,
            "it runs there"
        );
        drop(container);
        program.kill();
        let why = program.wait_for_exit().error.unwrap_or_default();
        assert!(
            why.starts_with("It may still be running in the container"),
            "{why}"
        );
    }

    #[test]
    fn a_terminal_in_a_container_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends() {
        a_terminal_in_a_container_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends_on(
            IMAGE,
        );
    }

    #[test]
    fn a_terminal_in_a_container_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends_with_other_tools()
     {
        a_terminal_in_a_container_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends_on(
            DEBIAN,
        );
    }

    fn a_terminal_in_a_container_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends_on(
        image: &str,
    ) {
        let Some(container) = Running::start_on("terminal", image) else {
            return;
        };
        container.run(&["mkdir", "/te'rm dir"]);
        let folder = Path::new("/te'rm dir");
        let docker = crate::test_container::command();
        let (program, arguments) =
            terminal_command(&docker, &container.0, folder, Some("/bin/sh")).unwrap();
        // The command wants a terminal of this side too: `script` gives it one.
        let mut terminal = Command::new("script");
        terminal.args(["-q", "/dev/null", &program]).args(arguments);
        terminal.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut terminal = terminal.stderr(Stdio::null()).spawn().unwrap();
        let mut input = terminal.stdin.take().unwrap();
        let mark = "sleep 41234.25";
        writeln!(input, "pwd; test -t 0 && echo on-a-terminal; {mark}").unwrap();
        // Read on a thread of its own: a terminal that says nothing fails the test.
        let (bytes, read) = std::sync::mpsc::channel();
        let mut output = terminal.stdout.take().unwrap();
        std::thread::spawn(move || {
            let mut some = [0; 1024];
            while let Ok(count @ 1..) = output.read(&mut some) {
                let _ = bytes.send(String::from_utf8_lossy(&some[..count]).into_owned());
            }
        });
        let mut seen = String::new();
        while !seen.contains("\non-a-terminal") {
            let more = read.recv_timeout(Duration::from_secs(10));
            seen += &more.unwrap_or_else(|_| panic!("the terminal said only: {seen:?}"));
        }
        // After a line break, or after the prompt of a shell that has one.
        assert!(seen.contains("/te'rm dir\r\n"), "{seen}");
        assert_eq!(running(&container, mark, |found| found == 1), 1);
        // The terminal here is closed: what ran on the one there is ended.
        terminal.kill().unwrap();
        terminal.wait().unwrap();
        assert_eq!(running(&container, mark, |found| found == 0), 0);
        assert_eq!(running(&container, "sh", |found| found == 0), 0);
        assert_eq!(container.run(&["ls", "/tmp"]), "");
    }

    #[test]
    fn the_terminal_of_a_container_is_bash_where_there_is_one() {
        for (image, shell) in [(IMAGE, "is--shell"), (DEBIAN, "is-bash-shell")] {
            let Some(container) = Running::start_on("shell", image) else {
                continue;
            };
            let docker = crate::test_container::command();
            let (program, arguments) =
                terminal_command(&docker, &container.0, Path::new("/"), None).unwrap();
            let mut terminal = Command::new("script");
            terminal.args(["-q", "/dev/null", &program]).args(arguments);
            terminal.stdin(Stdio::piped()).stdout(Stdio::piped());
            let mut terminal = terminal.stderr(Stdio::null()).spawn().unwrap();
            let mut input = terminal.stdin.take().unwrap();
            // Control-C goes to what runs there, not to the command here.
            writeln!(input, "sleep 300").unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            input.write_all(b"\x03").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            writeln!(input, "echo is-${{BASH_VERSION:+bash}}-shell; exit").unwrap();
            let mut said = String::new();
            terminal
                .stdout
                .take()
                .unwrap()
                .read_to_string(&mut said)
                .unwrap();
            terminal.wait().unwrap();
            // Not the line as it was typed, which is there too.
            assert!(said.contains(&format!("{shell}\r\n")), "{image}: {said:?}");
            // It was interrupted, or the shell would not have gone on to say which it is.
            assert!(said.contains("^C"), "{image}: {said:?}");
        }
    }
}
