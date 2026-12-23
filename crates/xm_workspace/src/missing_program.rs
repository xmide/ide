//! What the user is told when a program that a language server or a debugger needs is not
//! there: its name, where it was looked for, and how to get it if who declared it says so
//! (decision-81). The IDE never installs anything by itself.

use std::path::Path;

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

/// The same for a program that ended with `code` before it was ready, if that is what the
/// code says. On this machine only a shell says it: any other program that is missing is
/// not started at all, and what it means by its own codes is not known.
pub(crate) fn ended_not_installed(
    code: Option<i32>,
    program: &str,
    machine: Option<&str>,
) -> Option<String> {
    let says_it = code == Some(NOT_FOUND) && (machine.is_some() || is_shell(program));
    says_it.then(|| not_installed(program, machine))
}

/// What is added after that, from the line of who declared the program. It ends without a
/// full stop, which would look like a part of a command.
pub(crate) fn how_to_get(install: Option<&str>) -> String {
    install.map_or(String::new(), |line| format!(" To get it: {line}"))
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
    fn only_a_shell_says_with_its_code_that_a_program_is_missing() {
        let ended = |code, program, machine| ended_not_installed(Some(code), program, machine);
        assert_eq!(ended(127, "ls", None), None);
        assert_eq!(ended(1, "ls", Some("box")), None);
        assert_eq!(ended_not_installed(None, "ls", Some("box")), None);
        assert_eq!(
            ended(127, "ls", Some("box")),
            Some(not_installed("ls", Some("box")))
        );
        // Not that the shell is missing, which is what ran.
        assert_eq!(
            ended(127, "sh", None).unwrap(),
            "a program it needs is not installed, or is not in the PATH"
        );
    }
}
