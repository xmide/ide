//! The machines the user's ssh configuration names, to offer them.
//!
//! `ssh -G` tells everything about one host but lists none, so the file is read here: only
//! for the names after `Host`, with the files it includes. Connecting to one is still all
//! ssh's (`connection`): nothing else of the file is understood or needed.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Destination;

/// How deep files may include files, as in ssh.
const DEEPEST_INCLUDE: usize = 16;

impl crate::Ssh {
    /// The hosts of the configuration ssh reads, in the order they are written, each once:
    /// `~/.ssh/config`, or the one given in its place. None if there is no such file.
    #[must_use]
    pub fn hosts(&self) -> Vec<Destination> {
        let config = self.config.clone().or_else(|| {
            let home = std::env::home_dir()?;
            Some(home.join(".ssh").join("config"))
        });
        config.map(|config| hosts_of(&config)).unwrap_or_default()
    }
}

/// The hosts named in the file `config` and in the files it includes. A name with `*` or
/// `?`, or one that is refused (`!name`), is a rule for several machines and not one of
/// them. A file that cannot be read has none.
#[must_use]
pub fn hosts_of(config: &Path) -> Vec<Destination> {
    let mut hosts = Vec::new();
    // What a path that does not start at the root is from: the folder of the first file,
    // which for the user's own is `~/.ssh`.
    let folder = config.parent().unwrap_or(Path::new(""));
    read(config, folder, 0, &mut hosts);
    hosts
}

fn read(file: &Path, folder: &Path, depth: usize, hosts: &mut Vec<Destination>) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    for line in text.lines() {
        let mut words = words(line).into_iter();
        let Some(keyword) = words.next() else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("host") {
            let names = words.filter(|name| !name.contains(['*', '?', '!']));
            for host in names.filter_map(|name| Destination::parse(&name).ok()) {
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
        } else if keyword.eq_ignore_ascii_case("include") && depth < DEEPEST_INCLUDE {
            for included in words.flat_map(|path| included(&path, folder)) {
                read(&included, folder, depth + 1, hosts);
            }
        }
    }
}

/// The words of a line: what a `#` starts is left out, a keyword may be followed by `=`,
/// and a word with spaces is in quotes.
fn words(line: &str) -> Vec<String> {
    let line = line.trim();
    if line.starts_with('#') {
        return Vec::new();
    }
    let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for character in line.chars() {
        let between = character.is_whitespace() || (character == '=' && words.is_empty());
        match character {
            '"' => (quoted, any) = (!quoted, true),
            _ if between && !quoted => {
                if std::mem::take(&mut any) {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => {
                word.push(character);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

/// The files an `Include` names: `~` is the user's folder, a path that does not start at
/// the root is from `folder`, and `*` and `?` in the name of the file stand for several, in
/// the order of their names.
fn included(path: &str, folder: &Path) -> Vec<PathBuf> {
    let path = match path.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => folder.join(path),
    };
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let Some(pattern) = name.filter(|name| name.contains(['*', '?'])) else {
        return vec![path];
    };
    let inside = path.parent().unwrap_or(Path::new(""));
    let entries = fs::read_dir(inside).into_iter().flatten().flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut names: Vec<String> = names.filter(|name| matches(&pattern, name)).collect();
    names.sort();
    names.into_iter().map(|name| inside.join(name)).collect()
}

/// Whether `name` is what `pattern` stands for: `*` is any characters, `?` any one.
fn matches(pattern: &str, name: &str) -> bool {
    let (pattern, name): (Vec<char>, Vec<char>) =
        (pattern.chars().collect(), name.chars().collect());
    // How far into the name each prefix of the pattern can reach.
    let mut reached = vec![false; name.len() + 1];
    reached[0] = true;
    for wanted in pattern {
        let mut next = vec![false; name.len() + 1];
        for at in 0..=name.len() {
            if !reached[at] {
                continue;
            }
            match wanted {
                '*' => (at..=name.len()).for_each(|end| next[end] = true),
                _ if at < name.len() && (wanted == '?' || wanted == name[at]) => {
                    next[at + 1] = true
                }
                _ => {}
            }
        }
        reached = next;
    }
    reached[name.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("xmide-hosts-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for (file, text) in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        folder
    }

    fn names(config: &Path) -> Vec<String> {
        hosts_of(config).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_hosts_of_a_configuration_are_its_names_and_not_its_rules() {
        let config = "# Mine\n\
                      Host build\n  HostName 10.0.0.2\n  User ana\n\
                      host=web  db \"quoted\"\n\
                      Host *.internal !bad ?x\n  ForwardAgent no\n\
                      Match host other\n\
                      Host build\n\
                      Host -dash bad;name\n\
                      HostName nothost\n";
        let folder = folder("names", &[("config", config)]);
        assert_eq!(
            names(&folder.join("config")),
            ["build", "web", "db", "quoted"]
        );
        assert_eq!(names(&folder.join("missing")), [""; 0]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn included_files_are_read_where_they_are_included() {
        let files = [
            (
                "config",
                "Host first\nInclude conf.d/*.conf other\nHost last\n",
            ),
            ("conf.d/b.conf", "Host b\n"),
            ("conf.d/a.conf", "Host a\nInclude ../loop\n"),
            ("conf.d/skipped.txt", "Host skipped\n"),
            ("other", "Host other first\n"),
            // A file that includes itself ends where ssh would give up.
            ("loop", "Host loop\nInclude loop\n"),
        ];
        let folder = folder("include", &files);
        let found = names(&folder.join("config"));
        // `../loop` is from the folder of the first file, as every path is: not found.
        assert_eq!(found, ["first", "a", "b", "other", "last"]);
        assert_eq!(names(&folder.join("loop")), ["loop"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_pattern_stands_for_names() {
        assert!(matches("*.conf", "a.conf") && matches("*", "") && matches("a?c", "abc"));
        assert!(matches("a*b*c", "a-b-b-c") && !matches("*.conf", "a.txt"));
        assert!(!matches("a?c", "ac") && !matches("abc", "abcd"));
    }
}
