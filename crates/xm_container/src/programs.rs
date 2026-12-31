//! Programs started inside a container.
//!
//! `docker exec` gives the program its words as they are, with no shell of the user's
//! in between. A small script that `sh` runs there goes to the folder and runs them.
//!
//! Ending the `docker exec` of this side does not end the program in the container. So
//! the script notes its process group in a file of its own, and stopping the program
//! ends that group with another command in the container, as on a machine reached with
//! ssh (decision-54). Where it cannot have a group, those it started are looked for.

use std::path::Path;
use std::process::Command;

use xm_process::{End, Pipes, Program, Programs, StartError, is_variable, token};

use crate::Docker;

/// Becomes `$1`, which is [`RUN`], with the rest of its words, so that all it starts can be
/// found: in a group of its own. Some runtimes start it in one, and some in none that the
/// container knows of; then `setsid` makes one. This leads no group then, so `setsid` does not
/// start another process for it: number, streams and end stay the same.
///
/// Where there is no `setsid` it is `alone`, and what it starts is known by its parent, or, as
/// that may have ended, by the variable `XMIDE_PROGRAM`, which only then is there.
///
/// The number of a process is given to another once it has ended. So the time at which this
/// one started, the 22nd field of its `stat`, goes with it. And that of the first process: in a
/// container that was started again the numbers are given from the start again, to others.
/// Without a `/proc` neither is known, and whether it leads a group is asked with signal 0, which
/// is none: dash wants the `--` before the group, and that of busybox fails with it.
const START: &str = r#"run=$1 group= since=- first=-
shift
first() { first=${20}; }
read -r stat 2>/dev/null < /proc/1/stat && first ${stat##*) }
about() { group=$3 since=${20}; }
read -r stat 2>/dev/null < "/proc/$$/stat" && about ${stat##*) }
[ -z "$group" ] && { kill -s 0 -- "-$$" || kill -s 0 "-$$"; } 2>/dev/null && group=$$
where="$$ $since $first"
[ "$group" = $$ ] && exec sh -c "$run" sh "group $where" "$@"
command -v setsid >/dev/null && exec setsid sh -c "$run" sh "group $where" "$@"
export XMIDE_PROGRAM="$2"
exec sh -c "$run" sh "alone $where" "$@""#;

/// Goes to `$2`, notes in `$3` where it runs, which is `$1`, and runs the rest of its words:
/// how they end is how it ends, also when all are interrupted (`trap`, which is not for the
/// words). Then the file is left: one of those it started may go on, and be ended with [`END`].
/// If that came first, nothing is run.
///
/// The file is in the first place that can be written. A container that is read only may have
/// no other than `/dev/shm`, which is in memory and there for the programs of all users, as `/tmp`.
const RUN: &str = r#"cd -- "$2" || exit 126
where=$1 name=$3
shift 3
trap xmide_interrupted=1 INT
for place in "${TMPDIR:-/tmp}" /tmp /dev/shm; do
    file=$place/$name
    (umask 077; echo "$where" > "$file") 2>/dev/null && break
    rm -f "$file" 2>/dev/null
done
if [ -e "$file.stop" ] || [ -n "$xmide_interrupted" ]; then
    rm -f "$file" "$file.stop"
    exit 130
fi
"$@"
code=$?
[ -n "$xmide_interrupted" ] || rm -f "$file"
exit $code"#;

/// Gives the signal `$2`, `KILL` or `INT`, as Ctrl-C does in a terminal, to what is noted in
/// `$1` and all that it started. `$3` is the `TMPDIR` that the program was given, if it was. The
/// signal is given with `-s`: dash takes no `--` after `-KILL`.
///
/// With nothing noted it ended by itself, or is just starting: that is told by a file, which
/// [`RUN`] looks for once it has noted itself, so that one of the two sees the other. Nobody
/// may come for it: then this ends with [`IS_TOLD`], and [`FORGET`] takes it away. Not something
/// that this leaves behind: its parent would be the first process of the container, and few of
/// those take note of the end of what they did not start.
///
/// Where nothing can be written neither can be noted. Then it is looked for (`seek`): as long as
/// [`RUN`] is there, the words it was started with say what would be in the file. They are only
/// taken from the process that they name, so whoever has such words can only have itself ended.
/// It may be just starting, and is looked for a few times.
///
/// If it cannot be ended this ends with [`IS_LEFT`]: it cannot be looked for, or it is `alone` and
/// there is no `/proc`. Then not even what is noted is ended: that is [`RUN`], and without it the
/// program would go on all the same, with nobody to say so.
///
/// Those of one that is `alone` are looked for until there is no other. Each is held first, and
/// starts nothing more. Never is it the first process of the container, nor one that has
/// got the number since, nor one without `$1` among its words, as [`RUN`] has it: where one is
/// noted other users may write too.
const END: &str = r#"exec 2>/dev/null
name=$1 signal=$2 tmp=${3:-${TMPDIR:-/tmp}}
noted() {
    for place in "$tmp" /tmp /dev/shm; do
        file=$place/$name
        # Without the end of its line it is not all there.
        read -r how p since first < "$file" || continue
        case $how in group | alone) ;; *) continue ;; esac
        case $p in '' | *[!0-9]* | 0* | 1) continue ;; esac
        return 0
    done
    return 1
}
tell() {
    for place in "$tmp" /tmp /dev/shm; do
        told=$place/$name.stop
        (set -C; : > "$told") || [ -e "$told" ] && return 0
    done
    return 1
}
seek() {
    for again in 1 2 3; do
        [ "$again" = 1 ] || sleep 1
        named=" $(grep -ls "$name" /proc/[0-9]*/cmdline | tr -dc '0-9\n' | tr '\n' ' ')"
        # This one is among them, or none can be found here.
        case $named in *" $$ "*) ;; *) exit 4 ;; esac
        for it in $named; do
            [ "$it" = 1 ] && continue
            words=$(tr '\0' '\n' < "/proc/$it/cmdline" |
                grep -xE "(group|alone) $it [0-9]+ [0-9]+") || continue
            set -- $words
            how=$1 p=$2 since=$3 first=$4
            return 0
        done
    done
    exit 0
}
if ! noted; then
    if ! tell; then
        seek
    elif ! noted; then
        [ -e "$told" ] && exit 3
        exit 0
    else
        rm -f "$told"
    fi
fi
[ "$how $since" = "alone -" ] && exit 4
[ "$signal" = KILL ] && rm -f "$file"
about() { now=${20}; }
now=-
read -r stat < /proc/1/stat && about ${stat##*) }
[ "$now" = "$first" ] || exit 0
now=
read -r stat < "/proc/$p/stat" && about ${stat##*) }
[ "${now:-$since}" = "$since" ] || p=
# There are no words of one that has ended, or without a /proc.
words=$(tr '\0' ' ' < "/proc/$p/cmdline")
case $words in '' | *"$name"*) ;; *) p= ;; esac
if [ "$how" = group ]; then
    [ -n "$p" ] && { kill -s "$signal" -- "-$p" || kill -s "$signal" "$p"; }
    exit 0
fi
all=" "
[ -n "$now" ] && [ -n "$p" ] && kill -s STOP "$p" && all=" $p "
more=yes
while [ -n "$more" ]; do
    more=
    marked=$(grep -ls "XMIDE_PROGRAM=$name" /proc/[0-9]*/environ | tr / ' ')
    for it in /proc/[0-9]*; do
        it=${it#/proc/} parent=none
        [ "$it" = 1 ] && continue
        case $all in *" $it "*) continue ;; esac
        while read -r key value; do
            [ "$key" = PPid: ] && parent=$value && break
        done < "/proc/$it/status"
        case "$all/$marked" in
        *" $parent "*/* | */*" $it "*) kill -s STOP "$it" && all="$all$it " more=yes ;;
        esac
    done
done
for it in $all; do kill -s "$signal" "$it"; done
for it in $all; do kill -s CONT "$it"; done
exit 0"#;

/// How [`END`] ends if a program that is just starting was told not to.
const IS_TOLD: i32 = 3;

/// How [`END`] ends if the program may go on.
const IS_LEFT: i32 = 4;

/// Takes away what tells the program `$1` not to start, once it would have.
const FORGET: &str = r#"sleep 10
for place in "${2:-${TMPDIR:-/tmp}}" /tmp /dev/shm; do rm -f "$place/$1.stop"; done"#;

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
        command.args([&self.container, "sh", "-c", START, "sh", RUN, folder, &file]);
        command.arg(program).args(args);

        let (docker, container) = (self.docker.clone(), self.container.clone());
        let mut its = env.iter().rev();
        let folder = its.find(|(name, _)| name == "TMPDIR");
        let folder = folder.map_or(String::new(), |(_, value)| value.clone());
        let there = move |end| {
            let signal = match end {
                End::Interrupt => "INT",
                End::Kill => "KILL",
            };
            // Also on the thread of the window: it may not go on for long.
            let stop = docker.script(&container, END, &[&file, signal, &folder], false);
            match docker.ask(stop, docker.times.answer) {
                Ok(stopped) if stopped.status.success() => Ok(()),
                Ok(told) if told.status.code() == Some(IS_TOLD) => {
                    let mut forget = Command::new(&docker.program);
                    forget.args(["exec", "-d", &container, "sh", "-c", FORGET, "sh"]);
                    forget.args([&file, &folder]);
                    // If it cannot be, an empty file is left there.
                    let _ = docker.ask(forget, docker.times.answer);
                    Ok(())
                }
                Ok(left) if left.status.code() == Some(IS_LEFT) => Err(format!(
                    "It may still be running in the container, where xmide has no way to end it: \
                     end it in a terminal there, or stop the container with \u{201c}{} stop\u{201d}.",
                    docker.name()
                )),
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
        stopping_a_program_in_a_container_ends_it_with_those_it_started_on(IMAGE, true);
    }

    #[test]
    fn stopping_a_program_in_a_container_ends_it_with_those_it_started_with_other_tools() {
        stopping_a_program_in_a_container_ends_it_with_those_it_started_on(DEBIAN, true);
    }

    #[test]
    fn stopping_a_program_in_a_container_ends_it_with_those_it_started_without_setsid() {
        for image in [IMAGE, DEBIAN] {
            stopping_a_program_in_a_container_ends_it_with_those_it_started_on(image, false);
        }
    }

    /// Takes `setsid` out of the container, as if its image had none.
    fn without_setsid(container: &Running) {
        container.run(&["sh", "-c", "rm \"$(command -v setsid)\""]);
        let left = container.run(&["sh", "-c", "command -v setsid"]);
        assert_eq!(left, "");
    }

    fn stopping_a_program_in_a_container_ends_it_with_those_it_started_on(
        image: &str,
        setsid: bool,
    ) {
        let name = if setsid { "stop" } else { "stop-alone" };
        let Some(container) = Running::start_on(name, image) else {
            return;
        };
        if !setsid {
            without_setsid(&container);
        }
        let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
        // Another program of xmide, and one that has nothing to do with it.
        let others = "sleep 32234.25";
        container.leave_running(&["sleep", "32234.25"]);
        let words = ["32234.25".to_owned()];
        let other = programs.start("sleep", &words, &[], Path::new("/"));
        let (other, _other_pipes) = other.unwrap();
        // With the shell of one of them.
        let all_others = running(&container, others, |found| found >= 3);
        assert_eq!(all_others, 3, "they run there");

        // It ignores its closed input, and starts others that do too: one that has nothing of
        // its variables, and one whose parent is gone.
        let mark = "sleep 31234.25";
        let script = format!("env -i {mark} & ({mark} &); {mark}; :");
        let args = ["-c".to_owned(), script];
        let (program, _pipes) = programs.start("sh", &args, &[], Path::new("/")).unwrap();
        // The two shells have it among their words.
        assert_eq!(running(&container, mark, |found| found >= 5), 5);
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

        // Stopped at any moment of its start.
        for moment in 0..12 {
            let started = programs.start("sh", &args, &[], Path::new("/"));
            let (program, _pipes) = started.unwrap();
            std::thread::sleep(Duration::from_millis(moment * 15));
            program.kill();
            assert_eq!(program.wait_for_exit().error, None);
        }
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(running(&container, mark, |found| found == 0), 0);

        // Its variables can say another place for what is noted.
        let own = [("TMPDIR".to_owned(), "/var/tmp".to_owned())];
        let (program, _pipes) = programs.start("sh", &args, &own, Path::new("/")).unwrap();
        assert_eq!(running(&container, mark, |found| found >= 5), 5);
        program.kill();
        assert_eq!(program.wait_for_exit().error, None);
        assert_eq!(running(&container, mark, |found| found == 0), 0);
        assert_eq!(container.run(&["ls", "/var/tmp"]), "");

        // The others went on all the time.
        assert_eq!(running(&container, others, |found| found == 3), 3);
        other.kill();
        assert_eq!(other.wait_for_exit().error, None);
        assert_eq!(running(&container, others, |found| found == 1), 1);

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

    /// What the user is told of one that could not be ended.
    fn left(command: &str) -> String {
        format!(
            "It may still be running in the container, where xmide has no way to end it: end it in a \
             terminal there, or stop the container with \u{201c}{command} stop\u{201d}."
        )
    }

    #[test]
    fn stopping_a_program_ends_all_of_it_in_a_container_that_is_read_only() {
        stopping_a_program_ends_all_of_it_in_a_container_that_is_read_only_on(IMAGE);
    }

    #[test]
    fn stopping_a_program_ends_all_of_it_in_a_container_that_is_read_only_with_other_tools() {
        stopping_a_program_ends_all_of_it_in_a_container_that_is_read_only_on(DEBIAN);
    }

    /// With nothing but the memory that programs share, and with nowhere at all.
    fn stopping_a_program_ends_all_of_it_in_a_container_that_is_read_only_on(image: &str) {
        for shares in [true, false] {
            let name = if shares { "read-only" } else { "nowhere" };
            let Some(container) = Running::start_read_only(name, image, shares) else {
                continue;
            };
            let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
            // Another program of xmide, which goes on.
            let other = "sleep 36234.25";
            let words = ["36234.25".to_owned()];
            let started = programs.start("sleep", &words, &[], Path::new("/"));
            let (another, _other_pipes) = started.unwrap();
            assert_eq!(running(&container, other, |found| found == 2), 2);

            let mark = "sleep 35234.25";
            let args = ["-c".to_owned(), format!("{mark} & ({mark} &); {mark}; :")];
            for moment in [0, 60, 2000] {
                let (program, _pipes) = programs.start("sh", &args, &[], Path::new("/")).unwrap();
                if moment == 2000 {
                    assert_eq!(running(&container, mark, |found| found >= 5), 5);
                } else {
                    std::thread::sleep(Duration::from_millis(moment));
                }
                program.kill();
                let exit = program.wait_for_exit();
                assert_eq!((exit.left, exit.error), (None, None), "{image} {moment}");
                assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");
            }
            // It is not said of one that ended by itself, nor in what the program says.
            let (printed, said, code) = run(&programs, &["echo", "it"], &[], "/", "");
            assert_eq!(
                (&*printed, &*said, code),
                ("it\n", "", Some(0)),
                "{image} {name}"
            );
            let (program, _pipes) = programs.start("true", &[], &[], Path::new("/")).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            program.kill();
            assert_eq!(program.wait_for_exit().left, None, "{image} {name}");
            assert_eq!(running(&container, other, |found| found == 2), 2, "{image}");
            another.kill();
            assert_eq!(another.wait_for_exit().left, None);
            assert_eq!(running(&container, other, |found| found == 0), 0, "{image}");
            // What tells one that is just starting goes a while later.
            if shares {
                running(&container, "sleep 10", |found| found == 0);
                running(&container, "sleep 10", |found| found == 0);
                assert_eq!(container.run(&["ls", "/dev/shm"]), "", "{image}");
            }
        }
    }

    #[test]
    fn one_that_starts_a_little_later_is_ended_too_where_nothing_can_be_noted() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_read_only("later", image, false) else {
                continue;
            };
            let mark = "sleep 38234.25";
            let start = [
                "sh", "-c", START, "sh", RUN, "/", "one", "sleep", "38234.25",
            ];
            container.leave_running(&["sh", "-c", END, "sh", "one", "KILL"]);
            std::thread::sleep(Duration::from_millis(400));
            container.leave_running(&start);
            assert_eq!(running(&container, mark, |found| found == 2), 2, "{image}");
            assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");
        }
    }

    /// Another has the name among its words, says that it runs as something else and comes first.
    #[test]
    fn only_a_program_itself_says_where_it_runs_when_it_is_looked_for() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_read_only("decoy", image, false) else {
                continue;
            };
            let (other, mark) = ("sleep 39234.25", "sleep 40234.25");
            let since = |id: &str| format!("$(cut -d ' ' -f 22 /proc/{id}/stat)");
            let decoy = format!(
                "{other} & exec sh -c 'sleep 600; :' sh \"group $! {} {}\" one",
                since("$!"),
                since("1")
            );
            container.leave_running(&["sh", "-c", &decoy]);
            assert_eq!(running(&container, other, |found| found == 1), 1, "{image}");
            let start = [
                "sh", "-c", START, "sh", RUN, "/", "one", "sleep", "40234.25",
            ];
            container.leave_running(&start);
            assert_eq!(running(&container, mark, |found| found == 2), 2, "{image}");
            container.run(&["sh", "-c", END, "sh", "one", "KILL"]);
            assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");
            assert_eq!(running(&container, other, |found| found == 1), 1, "{image}");
        }
    }

    /// A folder of the container that is all there is for its programs, without `/proc`.
    #[test]
    fn a_program_that_cannot_be_ended_in_a_container_is_said_to_go_on() {
        use std::os::unix::fs::PermissionsExt;
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("box", image) else {
                continue;
            };
            let make = "mkdir -p /box/tmp /box/dev && : > /box/dev/null && \
                        cp -a /bin /lib* /usr /etc /box && \
                        chroot /box sh -c 'command -v setsid; ls /proc'";
            assert_ne!(container.run(&["sh", "-c", make]), "");
            // What starts all there, by the name that the user has for it.
            let name = format!("xm-container-box-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let command = folder.join("boxed");
            let docker = crate::test_container::program();
            let script = format!(
                "#!/bin/sh\nshift; how=\ncase $1 in -i | -d) how=$1; shift ;; esac\n\
                 it=$1; shift\nexec {docker} exec $how \"$it\" chroot /box \"$@\"\n"
            );
            std::fs::write(&command, script).unwrap();
            let mode = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&command, mode).unwrap();
            let programs = ContainerPrograms::new(&Docker::new(&command), &container.0);
            let mark = "sleep 37234.25";
            let args = ["-c".to_owned(), format!("{mark} & {mark}; :")];
            let stop = || {
                let (program, _pipes) = programs.start("sh", &args, &[], Path::new("/")).unwrap();
                assert_eq!(running(&container, mark, |found| found >= 4), 4, "{image}");
                program.set_stopping();
                program.kill();
                let exit = program.wait_for_exit();
                assert_eq!(exit.left, exit.error);
                exit.left
            };
            let end_them = "for it in /proc/[0-9]*; do grep -qs \"$0\" $it/cmdline && \
                            [ ${it#/proc/} != $$ ] && kill -s KILL ${it#/proc/}; done; :";
            // It is in a group of its own there too.
            assert_eq!(stop(), None, "{image}");
            assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");

            // With no group nobody knows what it started.
            container.run(&["chroot", "/box", "sh", "-c", "rm \"$(command -v setsid)\""]);
            assert_eq!(stop(), Some(left("boxed")), "{image}");
            assert_eq!(running(&container, mark, |found| found == 4), 4, "{image}");
            container.run(&["sh", "-c", end_them, "37234.25"]);
            assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");

            // Nor can it be looked for if nothing can be noted.
            container.run(&["rm", "-r", "/box/tmp"]);
            assert_eq!(stop(), Some(left("boxed")), "{image}");
            assert_eq!(running(&container, mark, |found| found == 4), 4, "{image}");
            std::fs::remove_dir_all(&folder).unwrap();
        }
    }

    #[test]
    fn those_listed_before_what_started_them_are_ended_too_in_a_container_without_setsid() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("chain", image) else {
                continue;
            };
            without_setsid(&container);
            let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
            // Each started by the one before, with nothing of its variables. The container is
            // new, so they are numbered up to some more than 100, which is listed before 99.
            let mark = "sleep 34234.25";
            let chain = format!("[ $1 = 0 ] || env -i sh /chain $(($1 - 1)) & exec {mark}");
            container.run(&["sh", "-c", "echo \"$0\" > /chain", &chain]);
            let words = ["/chain".to_owned(), "99".to_owned()];
            let started = programs.start("sh", &words, &[], Path::new("/"));
            let (program, _pipes) = started.unwrap();
            assert_eq!(running(&container, mark, |found| found == 100), 100);
            program.kill();
            assert_eq!(program.wait_for_exit().error, None);
            assert_eq!(running(&container, mark, |found| found == 0), 0, "{image}");
        }
    }

    /// Starts `touch /ran` as `file` in the container: how it is noted while it runs, and
    /// whether it ran.
    fn start_as(container: &Running, before: &[&str], file: &str) -> (String, bool) {
        let words = ["sh", "-c", START, "sh", RUN, "/", file];
        let runs = ["sh", "-c", "touch /ran; cat \"/tmp/$0\"", file];
        let noted = container.run(&[before, &words, &runs].concat());
        (noted, !container.run(&["rm", "-v", "/ran"]).is_empty())
    }

    #[test]
    fn a_program_in_a_container_is_in_a_group_if_it_can_and_does_not_start_once_it_was_ended() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("starting", image) else {
                continue;
            };
            let (noted, ran) = start_as(&container, &[], "one");
            assert!(ran && noted.starts_with("group "), "{image}: {noted}");
            // With a runtime that starts it in one.
            let (noted, ran) = start_as(&container, &["setsid"], "one");
            assert!(ran && noted.starts_with("group "), "{image}: {noted}");
            for signal in ["KILL", "INT"] {
                container.run(&["sh", "-c", END, "sh", "one", signal]);
                assert_eq!(start_as(&container, &[], "one"), (String::new(), false));
                // It is as if it had not been.
                assert_eq!(container.run(&["ls", "/tmp"]), "", "{image}");
                assert!(start_as(&container, &[], "one").1);
            }
            without_setsid(&container);
            let (noted, ran) = start_as(&container, &[], "one");
            assert!(ran && noted.starts_with("alone "), "{image}: {noted}");
        }
    }

    /// It is asked to end when it has ended: nothing of that may stay in the container.
    #[test]
    fn a_program_that_ended_by_itself_leaves_nothing_in_a_container() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("ended", image) else {
                continue;
            };
            let programs = ContainerPrograms::new(&crate::test_container::command(), &container.0);
            let (program, _pipes) = programs.start("true", &[], &[], Path::new("/")).unwrap();
            program.end_all();
            assert_eq!(program.wait_for_exit().error, None);
            // What forgets it is no child of the first process, which may never look after it.
            let all = "cat /proc/[0-9]*/status 2>/dev/null | grep -c \"^PPid:.1$\"";
            assert_eq!(container.run(&["sh", "-c", all]), "0\n", "{image}");
            assert_eq!(running(&container, "sleep 10", |found| found >= 2), 2);
            // It takes about as long as is looked at once.
            running(&container, "sleep 10", |found| found == 0);
            assert_eq!(running(&container, "sleep 10", |found| found == 0), 0);
            assert_eq!(container.run(&["ls", "/tmp"]), "", "{image}");
            // Where it cannot be written it is told in the next place.
            let end = [
                "env",
                "TMPDIR=/none",
                "sh",
                "-c",
                "sh -c \"$0\" \"$@\"; echo $?",
                END,
            ];
            assert_eq!(
                container.run(&[&end[..], &["sh", "one", "KILL"]].concat()),
                format!("{IS_TOLD}\n")
            );
            assert_eq!(container.run(&["ls", "/tmp"]), "one.stop\n", "{image}");
        }
    }

    #[test]
    fn what_is_no_program_of_xmide_is_never_ended_in_a_container() {
        for image in [IMAGE, DEBIAN] {
            let Some(container) = Running::start_on("wrong", image) else {
                continue;
            };
            let mark = "sleep 33234.25";
            let itself = "echo $$ > \"/id-$0\"; sleep 33234.25; :";
            for name in ["one", "other"] {
                container.leave_running(&["setsid", "sh", "-c", itself, name]);
            }
            assert_eq!(running(&container, mark, |found| found == 4), 4);
            let id = container.run(&["cat", "/id-one"]);
            let id = id.trim_end();
            let since = |id: &str| format!("$(cut -d ' ' -f 22 /proc/{id}/stat)");
            let (first, its) = (since("1"), since(id));
            let of = |how: &str, id: &str, since: &str, first: &str| {
                format!("{how} {id} {since} {first}\\n")
            };
            let mut all: Vec<_> = [
                "",
                "0",
                "1",
                "group",
                "group 0 -",
                "group 1 -",
                "alone 0 -",
                "alone 1 -",
                "group -1 -",
                "group 00 -",
                "group x -",
            ]
            .map(|it| format!("{it}\\n"))
            .into();
            all.push(of("other", id, &its, &first));
            for how in ["group", "alone"] {
                all.push(of(how, "1", &first, &first));
                all.extend(["0", "-1", "00"].map(|id| of(how, id, "-", &first)));
                // The number was given again, and the container was started again.
                all.push(of(how, id, "5", &first));
                all.push(of(how, id, &its, "5"));
                // It is not all written.
                all.push(of(how, id, &its, &first).replace("\\n", ""));
            }
            for noted in all {
                for signal in ["INT", "KILL"] {
                    let write = format!("printf \"{noted}\" | tee /tmp/one > /dev/shm/one");
                    container.run(&["sh", "-c", &write]);
                    // In a group of its own: a signal to group 0 would stay in it.
                    container.run(&["setsid", "sh", "-c", END, "sh", "one", signal]);
                    assert_eq!(
                        running(&container, mark, |found| found == 4),
                        4,
                        "{image}: {noted}"
                    );
                }
            }
            // All is right of the other, but that it is not the one that is to end: another user
            // can write such a file. So it is not for something else that it goes on.
            for how in ["group", "alone"] {
                let id = container.run(&["cat", "/id-other"]);
                let id = id.trim_end();
                for (name, left) in [("one", 4), ("other", 2)] {
                    let noted = of(how, id, &since(id), &first);
                    let write = format!("printf \"{noted}\" > /dev/shm/{name}");
                    container.run(&["sh", "-c", &write]);
                    container.run(&["sh", "-c", END, "sh", name, "KILL"]);
                    let found = running(&container, mark, |found| found == left);
                    assert_eq!(found, left, "{image}: {how} {name}");
                }
                container.leave_running(&["setsid", "sh", "-c", itself, "other"]);
                assert_eq!(running(&container, mark, |found| found == 4), 4);
            }
        }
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
