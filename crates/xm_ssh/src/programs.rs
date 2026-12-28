//! Programs started on the machine of a connection.
//!
//! ssh takes one line, for the shell the user has on the other side. The line is always
//! `exec sh -c '...'` with the script as one quoted word, so whatever that shell is, a
//! POSIX shell reads the script; and in the script the folder, the variables, the program
//! and each argument are quoted words too: they arrive as they are.
//!
//! Ending the ssh of this side does not end a program there that ignores its closed
//! input (decision-54). So the script notes its process group in a file of its own, and
//! stopping the program ends that group with another command through the connection.

use std::path::Path;
use std::time::Duration;

use xm_process::{
    End, Patience, Pipes, Program, Programs, StartError, is_variable, run_whole, token,
};

use crate::Connection;

/// `text` as one word of a POSIX shell, whatever is in it. Also of fish, where a backslash
/// between quotes says something of the letter after it: so there is none between them.
pub fn quoted(text: &str) -> String {
    let mut word = String::from("'");
    for letter in text.chars() {
        match letter {
            '\'' | '\\' => word.extend(["'\\", letter.encode_utf8(&mut [0; 4]), "'"]),
            _ => word.push(letter),
        }
    }
    word + "'"
}

/// The line ssh is given to have `script` read by a POSIX shell there.
fn line(script: &str) -> String {
    format!("exec sh -c {}", quoted(script))
}

/// The command of this machine that is a terminal on the machine of `connection`: its
/// program and arguments, for a pseudo-terminal. It starts in `folder` there and is
/// `shell`, or with none the shell the user has there, as when they log in. ssh asks for
/// a terminal there (`-tt`), which gets the size, and each new size, of the one here;
/// when this command ends, that terminal is closed, and what runs on it is told so.
/// `None` if `folder` is not text.
pub fn terminal_command(
    connection: &Connection,
    folder: &Path,
    shell: Option<&str>,
) -> Option<(String, Vec<String>)> {
    let shell = match shell {
        Some(shell) => quoted(shell),
        None => "\"${SHELL:-sh}\" -l".to_owned(),
    };
    let script = format!("cd -- {} ; exec {shell}", quoted(folder.to_str()?));
    let mut command = connection.ssh(&["-tt"]);
    command.arg(line(&script));
    let text = |word: &std::ffi::OsStr| word.to_string_lossy().into_owned();
    let arguments = command.get_args().map(text).collect();
    Some((text(command.get_program()), arguments))
}

/// What ends by force the group noted in `file`, a word of the shell, or the process alone.
/// No file: it ended by itself. A file with nothing in it, as when the disk is full: that is
/// told, as it cannot be found.
///
/// It is done as with a program of this machine (`xm_process::kill_tree`, which says why): the
/// group is stopped first, so that none goes on because another ended before it. One kill may
/// miss a process that is just being started, except on Linux. So it is repeated, 200 times
/// without a pause, which takes some milliseconds, and then until nobody in the group runs,
/// for about a second at most.
fn stop_script(file: &str) -> String {
    // What takes time, as to ask for the system does, comes before the first signal.
    format!(
        r#"p=$(cat {file} 2>/dev/null) || exit 0
[ -n "$p" ] || exit 1
system=$(uname)
kill -s STOP -- "-$p" 2>/dev/null
if kill -s KILL -- "-$p" 2>/dev/null; then
    n=0
    [ "$system" = Linux ] && n=250
    while [ $n -lt 250 ]; do
        [ $n -lt 200 ] || sleep 0.01
        kill -s KILL -- "-$p" 2>/dev/null || [ $n -lt 200 ] || break
        n=$((n + 1))
    done
else
    kill -s KILL "$p" 2>/dev/null
fi
rm -f {file}
"#
    )
}

/// What interrupts the group noted in `file`, as Ctrl-C does in a terminal.
fn interrupt_script(file: &str) -> String {
    format!(
        r#"p=$(cat {file} 2>/dev/null) || exit 0
kill -s INT -- "-$p" 2>/dev/null
exit 0
"#
    )
}

/// How long the machine has to end a program: as long as for its other answers.
const ANSWER: Duration = Duration::from_secs(15);

/// Starts programs on the machine of a connection.
pub struct SshPrograms {
    connection: Connection,
}

impl SshPrograms {
    pub fn new(connection: &Connection) -> Self {
        Self {
            connection: connection.clone(),
        }
    }
}

impl Programs for SshPrograms {
    /// The program has the environment a command has there, with `env` on top. One that
    /// is not found there is started all the same, as far as this side knows: it ends at
    /// once with code 127 and what the shell says.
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
        let file = format!("\"${{TMPDIR:-/tmp}}/xmide-program-{}\"", token());
        let mut script = format!("cd -- {} || exit 126\n", quoted(folder));
        // Interrupted with the program, the shell still says how that one ended.
        script += "trap xmide_interrupted=1 INT\n";
        // Where it runs, for whoever stops it: the shell leads the group of all it starts.
        script += &format!("(umask 077; echo $$ > {file})\n");
        for (name, value) in env {
            script += &format!("export {name}={}\n", quoted(value));
        }
        let words: Vec<_> = std::iter::once(program)
            .chain(args.iter().map(String::as_str))
            .collect();
        let words: Vec<_> = words.into_iter().map(quoted).collect();
        // One that it started may go on after an interrupt, and has to be found to be stopped.
        script += &format!(
            "{}\ncode=$?\n[ -n \"$xmide_interrupted\" ] || rm -f {file}\nexit $code\n",
            words.join(" ")
        );
        let mut command = self.connection.ssh(&[]);
        command.arg(line(&script));

        let (connection, machine) = (
            self.connection.clone(),
            self.connection.destination().to_string(),
        );
        let (interrupt, stop) = (interrupt_script(&file), stop_script(&file));
        let there = move |end| {
            let script = match end {
                End::Interrupt => &interrupt,
                End::Kill => &stop,
            };
            let mut ssh = connection.ssh(&[]);
            ssh.arg(line(script));
            match run_whole(ssh, None, &Patience::Time(ANSWER)) {
                Ok(ended) if ended.status.success() => Ok(()),
                _ => Err(format!(
                    "It may still be running on {machine}, which could not be asked to stop it."
                )),
            }
        };
        Program::start_command(command, program, Some(Box::new(there)))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::process::Stdio;

    use super::*;
    use crate::test_server::Server;

    #[test]
    fn a_word_has_no_backslash_between_quotes() {
        assert_eq!(quoted("a b"), "'a b'");
        assert_eq!(quoted(r"it's \n"), r"'it'\''s '\\'n'");
        assert_eq!(quoted(""), "''");
    }

    /// Runs it to its end with `input`: what it printed, what it said, and how it ended.
    fn run(
        programs: &SshPrograms,
        program: &str,
        args: &[&str],
        env: &[(&str, &str)],
        folder: &Path,
        input: &str,
    ) -> (String, String, Option<i32>) {
        let args: Vec<_> = args.iter().map(|it| it.to_string()).collect();
        let env: Vec<_> = env
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let (program, mut pipes) = programs.start(program, &args, &env, folder).unwrap();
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

    #[test]
    fn a_program_there_has_its_streams_its_folder_its_variables_and_its_end() {
        let Some(server) = Server::start("programs") else {
            return;
        };
        let connection = server.open("test").unwrap();
        let programs = SshPrograms::new(&connection);
        let folder = server.folder.join("wo'rk $(touch made) dir");
        std::fs::create_dir_all(&folder).unwrap();

        // Input, output, errors and the exit code.
        let script = "read line; echo \"got $line\"; echo oops >&2; pwd; exit 7";
        let (printed, said, code) = run(&programs, "sh", &["-c", script], &[], &folder, "hello\n");
        assert_eq!(printed, format!("got hello\n{}\n", folder.display()));
        assert_eq!((said.as_str(), code), ("oops\n", Some(7)));
        // Arguments and variables arrive as they are, whatever is in them.
        let odd = ["a b", "it's", "two\nlines", "$HOME `id` \"q\"", "-n", ""];
        let (printed, _, code) = run(
            &programs,
            "printf",
            &[&["[%s]"], &odd[..]].concat(),
            &[],
            &folder,
            "",
        );
        assert_eq!(printed, "[a b][it's][two\nlines][$HOME `id` \"q\"][-n][]");
        assert_eq!(code, Some(0));
        let value = "x y'z\n$(touch made2)";
        let (printed, _, _) = run(
            &programs,
            "sh",
            &["-c", "printf %s \"$ODD\""],
            &[("ODD", value)],
            &folder,
            "",
        );
        assert_eq!(printed, value);
        assert!(!folder.join("made").exists() && !folder.join("made2").exists());
        // A variable that could not be one, a program and a folder that are not there.
        let bad = [("A B".to_owned(), String::new())];
        assert!(programs.start("true", &[], &bad, &folder).is_err());
        let (_, said, code) = run(&programs, "no-such-program-here", &[], &[], &folder, "");
        assert!(code == Some(127) && said.contains("not found"), "{said}");
        let (_, _, code) = run(&programs, "true", &[], &[], &server.folder.join("none"), "");
        assert_eq!(code, Some(126));
    }

    #[test]
    fn a_terminal_there_starts_in_the_folder_and_takes_what_runs_on_it_when_it_ends() {
        let Some(server) = Server::start("terminal") else {
            return;
        };
        let connection = server.open("test").unwrap();
        let folder = server.folder.join("te'rm dir");
        std::fs::create_dir_all(&folder).unwrap();
        let (program, arguments) = terminal_command(&connection, &folder, Some("/bin/sh")).unwrap();
        let mark = format!("sleep 4{:05}.25", std::process::id() % 100_000);
        let mut ssh = std::process::Command::new(program);
        ssh.args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut ssh = ssh.stderr(Stdio::null()).spawn().unwrap();
        let mut input = ssh.stdin.take().unwrap();
        // What the shell there prints comes back: it is in the folder, on a terminal.
        writeln!(input, "pwd; test -t 0 && echo on-a-terminal; {mark}").unwrap();
        // Read on a thread of its own: a terminal that says nothing fails the test.
        let (lines, read) = std::sync::mpsc::channel();
        let mut output = std::io::BufReader::new(ssh.stdout.take().unwrap());
        std::thread::spawn(move || {
            let mut line = String::new();
            while std::io::BufRead::read_line(&mut output, &mut line).is_ok_and(|read| read > 0) {
                let _ = lines.send(std::mem::take(&mut line));
            }
        });
        let mut seen = String::new();
        while !seen.contains("on-a-terminal\n") {
            let line = read.recv_timeout(std::time::Duration::from_secs(10));
            seen += &line.unwrap_or_else(|_| panic!("the terminal said only: {seen:?}"));
        }
        assert!(seen.contains(&format!("{}\n", folder.display())), "{seen}");
        let waited = std::time::Instant::now();
        while running(&mark) == 0 && waited.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(running(&mark), 1);
        // The terminal here is closed: what ran on the one there is ended.
        ssh.kill().unwrap();
        ssh.wait().unwrap();
        while running(&mark) > 0 && waited.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(running(&mark), 0);
    }

    /// The processes of this machine, which is also the other one, with `mark` among
    /// their arguments.
    fn running(mark: &str) -> usize {
        let found = std::process::Command::new("pgrep")
            .args(["-f", mark])
            .output()
            .unwrap();
        String::from_utf8_lossy(&found.stdout).lines().count()
    }

    #[test]
    fn stopping_a_program_there_ends_it_with_those_it_started() {
        let Some(server) = Server::start("stop") else {
            return;
        };
        let connection = server.open("test").unwrap();
        let programs = SshPrograms::new(&connection);
        // A time to sleep that nothing else on this machine sleeps is how they are told.
        let mark = format!("sleep 3{:05}.25", std::process::id() % 100_000);
        // It ignores its closed input, and starts another that does too.
        let script = format!("{mark} & {mark}");
        let args = ["-c".to_owned(), script];
        let started = |programs: &SshPrograms| {
            let (program, pipes) = programs.start("sh", &args, &[], &server.folder).unwrap();
            let waited = std::time::Instant::now();
            while running(&mark) < 2 && waited.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(running(&mark) >= 2, "it runs there");
            (program, pipes)
        };
        let (program, _pipes) = started(&programs);
        program.set_stopping();
        program.kill();
        let exit = program.wait_for_exit();
        assert_eq!((exit.requested, exit.error), (true, None));
        assert_eq!(running(&mark), 0);

        // Interrupted, it can do something first, and how it ends is known.
        let script = "trap 'echo written; exit 4' INT; echo ready; while :; do sleep 0.1; done";
        let args_of = ["-c".to_owned(), script.to_owned()];
        let started_one = programs.start("sh", &args_of, &[], &server.folder);
        let (program, mut pipes) = started_one.unwrap();
        let mut ready = [0; 6];
        pipes.stdout.read_exact(&mut ready).unwrap();
        program.interrupt();
        let mut printed = String::new();
        pipes.stdout.read_to_string(&mut printed).unwrap();
        assert_eq!(printed, "written\n");
        assert_eq!(program.wait_for_exit().code, Some(4));

        // One that it started and goes on is still ended with it.
        let args_of = ["-c".to_owned(), format!("{mark} & echo ready; wait")];
        let started_one = programs.start("sh", &args_of, &[], &server.folder);
        let (program, mut pipes) = started_one.unwrap();
        pipes.stdout.read_exact(&mut ready).unwrap();
        program.interrupt();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(running(&mark) >= 1, "it goes on there");
        program.kill();
        assert_eq!(program.wait_for_exit().error, None);
        assert_eq!(running(&mark), 0);

        // The connection goes first: it cannot be stopped there, and its end says so.
        let (program, _pipes) = started(&programs);
        connection.close();
        program.kill();
        let exit = program.wait_for_exit();
        let why = exit.error.unwrap_or_default();
        assert!(why.starts_with("It may still be running on test"), "{why}");
        // Nothing of the test is left behind.
        let _ = std::process::Command::new("pkill")
            .args(["-f", &mark])
            .status();
    }

    #[test]
    fn nothing_is_done_there_because_another_of_them_ended_first() {
        let Some(server) = Server::start("first") else {
            return;
        };
        let connection = server.open("test").unwrap();
        // As the test of `xm_process::kill_tree`: a shell that sees the end of what it waits
        // for says so, and goes on with its script. Without the stop, one of ten runs shows it.
        let script = "i=0; while [ $i -lt 40 ]; do \
                      (sleep 0.2; sleep 30; echo late) & i=$((i+1)); done; \
                      sleep 0.4; echo started; wait";
        let stop_some = || {
            let programs = SshPrograms::new(&connection);
            let args = ["-c".to_owned(), format!("exec 2>&1; {script}")];
            for _ in 0..4 {
                let (program, mut pipes) =
                    programs.start("sh", &args, &[], &server.folder).unwrap();
                let mut printed = [0; 8];
                pipes.stdout.read_exact(&mut printed).unwrap();
                program.kill();
                let mut more = String::new();
                pipes.stdout.read_to_string(&mut more).unwrap();
                assert_eq!((&printed, more.as_str()), (b"started\n", ""));
                program.read_stderr(pipes.stderr, |_| ());
                assert_eq!(program.wait_for_exit().error, None);
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(stop_some);
            }
        });
    }

    #[test]
    fn stopping_a_program_there_ends_what_it_is_just_starting() {
        let Some(server) = Server::start("starting") else {
            return;
        };
        let connection = server.open("test").unwrap();
        let programs = SshPrograms::new(&connection);
        let mark = format!("sleep 5{:05}.25", std::process::id() % 100_000);
        // Busy starting others when it is stopped. A single kill misses one of them on macOS
        // in three to six of ten times.
        let script = format!("echo started; for i in $(seq 300); do {mark} & done; wait");
        let mut left = Vec::new();
        for _ in 0..10 {
            let args = ["-c".to_owned(), script.clone()];
            let (program, mut pipes) = programs.start("sh", &args, &[], &server.folder).unwrap();
            pipes.stdout.read_exact(&mut [0; 8]).unwrap();
            program.kill();
            program.read_stderr(pipes.stderr, |_| ());
            assert_eq!(program.wait_for_exit().error, None);
            // One that was killed may take a moment to go; one that was missed stays.
            let waited = std::time::Instant::now();
            while running(&mark) > 0 && waited.elapsed().as_secs() < 1 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            left.push(running(&mark));
            let _ = std::process::Command::new("pkill")
                .args(["-KILL", "-f", &mark])
                .status();
        }
        assert_eq!(left, [0; 10]);
    }
}
