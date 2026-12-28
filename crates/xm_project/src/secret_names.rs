//! What by its name looks like a key or a password, which is not kept in a file (decision-125).

/// The name in an argument that looks like that of a secret.
pub fn secret_in_argument(arg: &str) -> Option<&str> {
    // An option may be in a line with its setting: -c api_key=value. Without a =, what is
    // after a space is a value, which is not to be told.
    let names = match arg.split_once('=') {
        Some((names, _)) => names,
        None if arg.starts_with('-') => arg.split_whitespace().next()?,
        None => return None,
    };
    names.split_whitespace().find(|it| looks_like_secret(it))
}

/// Whether what goes by this name, as a variable or an argument, may be a key or a password.
/// By how it ends, without the number of one of several: API_KEY is one, and API_KEY_FILE says
/// where one is.
pub fn looks_like_secret(name: &str) -> bool {
    let name = name.trim_end_matches(|it: char| !it.is_alphabetic());
    // The words of apiKey too.
    let mut spaced = String::new();
    let mut before = ' ';
    for it in name.chars() {
        if it.is_uppercase() && before.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(if it.is_alphanumeric() { it } else { ' ' });
        before = it;
    }
    let spaced = spaced.to_uppercase();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    match words[..] {
        // To do without one.
        ["NO" | "DISABLE", ..] => return false,
        // The name of a variable, what everybody may know, and the path of a file.
        [.., "ENV" | "PUBLIC", "KEY"] | [.., "APPLICATION", "CREDENTIALS"] => return false,
        [.., "ACCESS", "KEY", "ID"] => return true,
        _ => {}
    }
    let Some(last) = words.last() else {
        return false;
    };
    // Those a model reads and writes are counted: MAX_THINKING_TOKENS.
    let counts = [
        "MAX", "MIN", "NUM", "TOTAL", "BUDGET", "LIMIT", "THINKING", "INPUT", "OUTPUT", "CONTEXT",
    ];
    if *last == "TOKENS" && words.iter().any(|word| counts.contains(word)) {
        return false;
    }
    let is_secret = |word: &str| {
        // As words of their own: a HOTKEY is none.
        let whole = [
            "KEY",
            "APIKEY",
            "ACCESSKEY",
            "SECRETKEY",
            "PRIVATEKEY",
            "PASS",
            "PAT",
            "JWT",
            "COOKIE",
            "BEARER",
            "AUTHORIZATION",
            "CREDENTIAL",
        ];
        let ends = ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE"];
        // Alone it is the folder a shell is in.
        whole.contains(&word)
            || (word == "PWD" && words.len() > 1)
            || ends.iter().any(|end| word.ends_with(end))
    };
    is_secret(last) || last.strip_suffix('S').is_some_and(is_secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_told_by_how_its_name_ends() {
        for name in [
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "GITHUB_TOKENS",
            "INPUT_TOKEN",
            "apiKey",
            "OPENAI_APIKEY",
            "OPENAI_KEY1",
            "OPENAI_KEY_2",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_ACCESS_KEY_ID",
            "DB_PASS",
            "MY_PASSWORD",
            "MYSQL_PWD",
            "BEARER",
            "AUTHORIZATION",
            "JWT",
            "SESSION_COOKIE",
            "GITHUB_PAT",
            "MY_CREDENTIALS",
            "--api-key",
            "model_providers.x.auth_token",
        ] {
            assert!(looks_like_secret(name), "{name}");
        }
        for name in [
            "MAX_THINKING_TOKENS",
            "MAX_TOKEN_COUNT",
            "SSH_AUTH_SOCK",
            "SSL_KEY_FILE",
            "CLAUDE_CODE_API_KEY_HELPER_TTL_MS",
            "OPENAI_API_KEY_ENV",
            "model_providers.x.env_key",
            "SSH_PUBLIC_KEY",
            "DISABLE_API_KEY_CHECK",
            "KEY_BINDINGS",
            "HOTKEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "BYPASS",
            "PATH",
            "PWD",
            "KEYBOARD",
            "--no-token",
            "--model",
            "",
        ] {
            assert!(!looks_like_secret(name), "{name}");
        }
    }
}
