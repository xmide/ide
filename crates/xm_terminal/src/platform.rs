//! The parts of the terminal that depend on the operating system, besides the
//! pseudo-terminal itself, which is the dependency's.

/// The program and arguments of the user's own shell, started the way a terminal does.
#[cfg(unix)]
pub fn user_shell() -> (String, Vec<String>) {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty());
    // A login shell, as terminals start on macOS: it reads the user's profile, where PATH
    // is usually set.
    (
        shell.unwrap_or_else(|| "/bin/sh".to_owned()),
        vec!["-l".to_owned()],
    )
}

#[cfg(windows)]
pub fn user_shell() -> (String, Vec<String>) {
    let shell = std::env::var("COMSPEC")
        .ok()
        .filter(|shell| !shell.is_empty());
    (shell.unwrap_or_else(|| "cmd.exe".to_owned()), Vec::new())
}
