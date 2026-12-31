//! What the user is told when a program that a language server or a debugger needs is not
//! there: its name, where it was looked for, and how to get it if who declared it says so
//! (decision-81, decision-83). The IDE never installs anything by itself.

use std::path::Path;

use xm_process::Exit;

/// What a shell ends with when it does not find the program it is to run. That is how a
/// missing one looks on another machine and in a container, where a shell starts them.
const NOT_FOUND: i32 = 127;

/// Says that `program` is not there: not on `machine`, or on this one without it.
pub(crate) fn not_installed(program: &str, machine: Option<&str>) -> String {
    let (on, whose) = match machine {
        Some(machine) => (format!(" on {machine}"), " of a command there"),
        None => (String::new(), ""),
    };
    if is_shell(program) {
        // The shell is there, since it answered: what its script looks for is not.
        format!("a program it needs is not installed{on}, or is not in the PATH{whose}")
    } else if Path::new(program).components().count() > 1 {
        format!("{program} is not installed{on}: there is no such file")
    } else {
        format!("{program} is not installed{on}, or is not in the PATH{whose}")
    }
}

/// What the end of a program that was never ready says about whether it is installed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NeverReady {
    /// It is not, as [`not_installed`] says.
    NotInstalled(String),
    /// It may not be: something with its name was run and failed. That is what the
    /// rust-analyzer of rustup does when the toolchain has none.
    Unknown,
    /// It is: it said something, was killed, or ended as if all was well.
    Installed,
}

/// What `exit`, the end of `program` before it answered anything, says about it. On this
/// machine only a shell says with its code that a program is missing: any other that is
/// missing is not started at all, and what it means by its own codes is not known.
pub(crate) fn never_ready(exit: &Exit, program: &str, machine: Option<&str>) -> NeverReady {
    match exit.code {
        Some(NOT_FOUND) if machine.is_some() || is_shell(program) => {
            NeverReady::NotInstalled(not_installed(program, machine))
        }
        // With an error it refused what it was asked, or wrote what is no message.
        Some(code) if code != 0 && exit.error.is_none() => NeverReady::Unknown,
        _ => NeverReady::Installed,
    }
}

/// What is added when a program is not installed, from the line of who declared it. It ends
/// without a full stop, which would look like a part of a command.
pub(crate) fn how_to_get(install: Option<&str>) -> String {
    install.map_or(String::new(), |line| format!(" To get it: {line}"))
}

/// The same when it is not known whether it is installed.
pub(crate) fn how_to_get_if_missing(install: Option<&str>) -> String {
    install.map_or(String::new(), |line| {
        format!(" If it is not installed: {line}")
    })
}

fn is_shell(program: &str) -> bool {
    Path::new(program).file_name().is_some_and(|it| it == "sh")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_program_is_named_with_the_place_where_it_was_looked_for() {
        assert_eq!(
            not_installed("wat_server", None),
            "wat_server is not installed, or is not in the PATH"
        );
        assert_eq!(
            not_installed("wat_server", Some("box")),
            "wat_server is not installed on box, or is not in the PATH of a command there"
        );
        // The PATH has nothing to do with a path.
        assert_eq!(
            not_installed("/opt/ls", Some("box")),
            "/opt/ls is not installed on box: there is no such file"
        );
    }

    #[test]
    fn the_end_of_a_program_that_was_never_ready_says_whether_it_is_there() {
        let exit = |code| Exit {
            code,
            requested: false,
            error: None,
            left: None,
        };
        let ended = |code, program, machine| never_ready(&exit(Some(code)), program, machine);
        assert_eq!(ended(127, "ls", None), NeverReady::Unknown);
        assert_eq!(ended(1, "ls", Some("box")), NeverReady::Unknown);
        assert_eq!(
            ended(127, "ls", Some("box")),
            NeverReady::NotInstalled(not_installed("ls", Some("box")))
        );
        // Not that the shell is missing, which is what ran.
        let script = "a program it needs is not installed, or is not in the PATH";
        assert_eq!(
            ended(127, "sh", None),
            NeverReady::NotInstalled(script.into())
        );
        // What was killed, ended well or answered is there.
        assert_eq!(never_ready(&exit(None), "ls", None), NeverReady::Installed);
        assert_eq!(ended(0, "ls", None), NeverReady::Installed);
        let refused = Exit {
            error: Some("it refused initialize: no".into()),
            ..exit(Some(1))
        };
        assert_eq!(never_ready(&refused, "ls", None), NeverReady::Installed);
    }
}
