//! What by its name looks like a key or a password, which is not kept in a file (decision-125), and
//! what looks like one by itself.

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

/// The words of a name in capitals, also those of `apiKey`, without the number of one of several.
fn in_words(name: &str) -> String {
    let name = name.trim_end_matches(|it: char| !it.is_alphabetic());
    let mut spaced = String::new();
    let mut before = ' ';
    for it in name.chars() {
        if it.is_uppercase() && before.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(if it.is_alphanumeric() { it } else { ' ' });
        before = it;
    }
    spaced.to_uppercase()
}

/// Whether what goes by this name, as a variable or an argument, may be a key or a password.
/// By how it ends, without the number of one of several: API_KEY is one, and API_KEY_FILE says
/// where one is.
pub fn looks_like_secret(name: &str) -> bool {
    let spaced = in_words(name);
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

/// Whether a variable of this name has an address, which can have a password in it.
pub(crate) fn names_address(name: &str) -> bool {
    let words = in_words(name);
    let words: Vec<_> = words.split_whitespace().collect();
    matches!(
        words[..],
        [.., "URL" | "URI" | "DSN" | "CONNECTIONSTRING"] | [.., "CONNECTION", "STRING"]
    )
}

/// Whether a name has that of a secret in it, before what tells it from others: `DB_PASSWORD_PROD`.
/// Not where it says where one is.
pub(crate) fn has_secret_name(name: &str) -> bool {
    let words = in_words(name);
    let is_place = ["FILE", "PATH", "DIR"].iter().any(|it| words.ends_with(it));
    let mut starts = words.match_indices(' ').map(|(at, _)| &words[..at]);
    !is_place && starts.any(looks_like_secret)
}

/// The variables of such a name that are set in an argument, as `-e DB_PASSWORD_PROD=...` of docker.
/// Not the options: `--token-limit` says something else of it.
pub(crate) fn secret_variables_in_argument(arg: &str) -> impl Iterator<Item = &str> {
    let is_letter = |it: char| it.is_ascii_alphanumeric() || it == '_';
    arg.match_indices('=').filter_map(move |(at, _)| {
        let rest = arg[..at].trim_end_matches(is_letter);
        let is_set = rest.ends_with(|it: char| it.is_whitespace() || "=,;\"'".contains(it));
        let name = (is_set || rest.is_empty()).then(|| &arg[rest.len()..at])?;
        // The = at the end of a key in base64 sets nothing, and what is before is no name.
        let value = arg[at + 1..].split(char::is_whitespace).next()?;
        let has_value = !value.is_empty() && !value.starts_with('=') && !value.contains("${");
        (has_value && has_secret_name(name)).then_some(name)
    })
}

/// How the keys of some makers begin, as they say in what they write of them: GitHub, GitLab, Slack,
/// AWS (the names of its keys), Stripe and those who make models, and a JWT.
const BEGINNINGS: [&str; 19] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "gldt-",
    "glrt-",
    "xox",
    "xapp-",
    "xwfp-",
    "AKIA",
    "ASIA",
    "ABIA",
    "sk-",
    "sk_",
    "rk_",
    "eyJ",
];

/// What a key can have in it.
fn is_letter(it: char) -> bool {
    it.is_ascii_alphanumeric() || "-_".contains(it)
}

/// Whether there is something in `text` that begins as keys do, whatever its name.
pub(crate) fn has_known_key(text: &str) -> bool {
    let is_capital = |it: char| it.is_ascii_uppercase() || it.is_ascii_digit();
    // Not a language, sk_SK, nor ASIA_PACIFIC: those of AWS have only capitals and digits.
    let is_so = |it: &str, with: &str| !with.ends_with("IA") || it.chars().take(12).all(is_capital);
    let begins = |it: &str| {
        let mut all = BEGINNINGS.iter();
        it.len() >= 12 && all.any(|with| it.starts_with(with) && is_so(it, with))
    };
    let is_known = |it: &str| {
        // With the option in front, as -pKEY.
        let mut option = it.chars();
        let is_option = option.next() == Some('-') && option.next().is_some_and(|it| it != '-');
        begins(it) || (is_option && begins(option.as_str()))
    };
    text.contains("-----BEGIN ") || text.split(|it| !is_letter(it)).any(is_known)
}

/// The same, and what is long and of letters and digits without an order. A hash looks the same.
pub(crate) fn has_key(text: &str) -> bool {
    // With a / and a + too, as in base64.
    let mut long = text.split(|it: char| !is_letter(it) && !"/+".contains(it));
    has_known_key(text) || long.any(|it| it.len() >= 20 && is_random(it))
}

/// Whether small letters, capitals and digits take turns more often than in words, as `x86_64` and
/// `apiKey` have them: at one letter in five.
fn is_random(text: &str) -> bool {
    let turns = text.as_bytes().windows(2).filter(|it| {
        let is_word = it[0].is_ascii_uppercase() && it[1].is_ascii_lowercase();
        let of = |it: u8| (it.is_ascii_digit(), it.is_ascii_uppercase());
        !is_word && it.iter().all(u8::is_ascii_alphanumeric) && of(it[0]) != of(it[1])
    });
    text.contains(|it: char| it.is_ascii_digit()) && turns.count() * 5 >= text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_told_by_how_it_begins_or_that_it_has_no_order() {
        // None of them is one: they are made here, so that nobody who looks for keys finds one.
        let some = "X".repeat(20);
        for with in BEGINNINGS {
            assert!(has_key(&format!("{with}{some}")), "{with}");
            for before in ["--with='", "-p", "Bearer ", "X-Key: "] {
                assert!(has_known_key(&format!("{before}{with}{some}")), "{with}");
            }
            assert!(!has_key(with), "{with}");
        }
        for text in [
            "-----BEGIN PRIVATE KEY-----\nabc",
            "0f3a9c1e7b2d4f6a8c0e1b3d5f7a9c2e",
            "0f3a9c1e-7b2d-4f6a-8c0e-1b3d5f7a9c2e",
            "q7Zk2/Xw9+Lr4Tb8Vn1Mc6Hd3Js5Gf0Ry2Pa8Ke",
            "k3v9x2m7q4z8w1n6b5t0",
            "k3vqx2mbqazstwjnhbgt",
            "https://host/hooks/T0/q7Zk2Xw9Lr4Tb8Vn1Mc6",
        ] {
            assert!(has_key(text), "{text}");
        }
        for text in [
            "",
            "sk_SK.UTF-8",
            "ASIA_PACIFIC_SOUTH",
            "--sk-learn-version",
            "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
            "/opt/homebrew/Cellar/node/22.11.0/lib/node_modules",
            "/Users/ana/Library/Java/JavaVirtualMachines/jdk-21.0.2/Contents/Home",
            "/usr/lib/x86_64-linux-gnu/gtk-3.0",
            "aarch64-apple-darwin23.1.0",
            "--max-old-space-size=4096 --require ./register.js",
            "-Xmx2048m -XX:+UseG1GC -Dfile.encoding=UTF-8",
            "https://api.example.com/v2/projects/42/environments",
            "MyVeryLongClassNameForTheTests",
            "My-Very-Long-Class-Name-For-2",
            "android-35-x86_64-v8a-build2",
            "2026-12-29T18:46:55.123456Z",
            "123456789012345678901234567890",
            "info,wgpu_core=warn,xm_workspace::agents=debug",
        ] {
            assert!(!has_key(text), "{text}");
        }
    }

    #[test]
    fn a_variable_is_set_in_an_argument_by_its_name_before_a_value() {
        let all = |it| secret_variables_in_argument(it).collect::<Vec<_>>();
        for arg in [
            "KEY_A=b",
            "--env=KEY_A=b",
            "run -e 'KEY_A=b' c",
            "-e \"KEY_A=b\"",
            "B=c,KEY_A=b",
        ] {
            assert_eq!(all(arg), ["KEY_A"], "{arg}");
        }
        for arg in [
            "--key-limit=5",
            "--key_limit=5",
            "https://host/?key_type=a",
            "KEY_A=",
            "KEY_A=${KEY}",
            // As a key that ends so.
            "abKeyXyz==",
            "KEY_A = b",
        ] {
            assert!(all(arg).is_empty(), "{arg}");
        }
    }

    #[test]
    fn a_name_can_have_that_of_a_secret_in_it() {
        for name in [
            "DB_PASSWORD_PROD",
            "SECRET_KEY_BASE",
            "TOKEN_GITHUB",
            "apiKeyOld",
        ] {
            assert!(!looks_like_secret(name) && has_secret_name(name), "{name}");
        }
        for name in [
            "API_KEY_FILE",
            "SSL_KEY_PATH",
            "KEYBOARD_LAYOUT",
            "NO_TOKEN_CHECK",
            "NODE_ENV",
            "",
        ] {
            assert!(!has_secret_name(name), "{name}");
        }
    }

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
