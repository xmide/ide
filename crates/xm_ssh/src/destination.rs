//! The machine to connect to, as the user names it.
//!
//! A name is typed by the user, or comes from a file (a recent folder, a session). It ends
//! up on the command line of ssh, so what it may have is narrow: nothing that ssh could
//! take for an option, and nothing that a shell could take for more than a word, were ssh
//! to put the name in a command of its configuration (`ProxyCommand ... %h`).

use std::fmt;

/// A host of `~/.ssh/config`, or `user@host:port` with the user and the port optional.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Destination {
    user: Option<String>,
    host: String,
    port: Option<u16>,
}

/// Why a text does not name a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DestinationError {
    /// No host, or `@` with no user before it.
    Empty,
    /// A user or a host begins with a dash: ssh would take it for an option.
    Dash,
    /// A character that a name of a user or of a host does not have, as a space.
    Character(char),
    /// What follows the last `:` is not a port.
    Port(String),
}

impl fmt::Display for DestinationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "The name of the machine is missing."),
            Self::Dash => write!(f, "A name cannot begin with '-'."),
            Self::Character(' ') => write!(f, "A name cannot have a space."),
            Self::Character(character) => {
                write!(f, "A name cannot have '{}'.", character.escape_default())
            }
            Self::Port(port) => write!(f, "'{port}' is not a port."),
        }
    }
}

impl std::error::Error for DestinationError {}

impl Destination {
    /// Reads `user@host:port`, `user@host`, `host:port` or `host`. An IPv6 address with a
    /// port is `[address]:port`; without brackets all of it is the address.
    pub fn parse(text: &str) -> Result<Self, DestinationError> {
        let (user, rest) = match text.rsplit_once('@') {
            Some((user, rest)) => (Some(user), rest),
            None => (None, text),
        };
        let (host, port) = match rest.strip_prefix('[').and_then(|it| it.split_once(']')) {
            Some((address, "")) => (address, None),
            Some((address, port)) => (address, Some(port.strip_prefix(':').unwrap_or(port))),
            None if rest.matches(':').count() == 1 => {
                let (host, port) = rest.split_once(':').unwrap_or((rest, ""));
                (host, Some(port))
            }
            None => (rest, None),
        };
        let port = match port {
            Some(port) => match port.parse::<u16>() {
                Ok(number) if number != 0 => Some(number),
                _ => return Err(DestinationError::Port(port.to_owned())),
            },
            None => None,
        };
        if let Some(user) = user {
            check_name(user, |it| it.is_alphanumeric() || "._-".contains(it))?;
        }
        // `:` and `%` are of IPv6 addresses.
        check_name(host, |it| it.is_alphanumeric() || "._-:%".contains(it))?;
        Ok(Self {
            user: user.map(str::to_owned),
            host: host.to_owned(),
            port,
        })
    }

    /// The host, which is the one argument of ssh that is not an option. It goes after
    /// `--`, so that nothing in it is taken for one.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The options of ssh that say the user and the port, if the name has them.
    pub fn options(&self) -> Vec<String> {
        let mut options = Vec::new();
        if let Some(user) = &self.user {
            options.extend(["-l".to_owned(), user.clone()]);
        }
        if let Some(port) = self.port {
            options.extend(["-p".to_owned(), port.to_string()]);
        }
        options
    }
}

/// A user or a host: not empty, not an option, and of `allowed` characters only.
fn check_name(name: &str, allowed: impl Fn(char) -> bool) -> Result<(), DestinationError> {
    if name.is_empty() {
        return Err(DestinationError::Empty);
    }
    if name.starts_with('-') {
        return Err(DestinationError::Dash);
    }
    match name.chars().find(|it| !allowed(*it)) {
        Some(character) => Err(DestinationError::Character(character)),
        None => Ok(()),
    }
}

/// As the user would type it.
impl fmt::Display for Destination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(user) = &self.user {
            write!(f, "{user}@")?;
        }
        match (self.port, self.host.contains(':')) {
            (Some(port), true) => write!(f, "[{}]:{port}", self.host),
            (Some(port), false) => write!(f, "{}:{port}", self.host),
            (None, _) => write!(f, "{}", self.host),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_host_with_a_user_and_a_port_or_without() {
        let read = |text: &str| {
            let destination = Destination::parse(text).unwrap();
            assert_eq!(destination.to_string(), text);
            (
                destination.host().to_owned(),
                destination.options().join(" "),
            )
        };
        let is = |host: &str, options: &str| (host.to_owned(), options.to_owned());
        assert_eq!(read("build-server"), is("build-server", ""));
        assert_eq!(read("ana@example.org"), is("example.org", "-l ana"));
        assert_eq!(read("10.0.0.7:2222"), is("10.0.0.7", "-p 2222"));
        assert_eq!(
            read("ana@example.org:2222"),
            is("example.org", "-l ana -p 2222")
        );
        assert_eq!(read("fe80::1%en0"), is("fe80::1%en0", ""));
        assert_eq!(read("ana@[::1]:22"), is("::1", "-l ana -p 22"));
        assert_eq!(
            Destination::parse("[::1]").unwrap().to_string(),
            "::1".to_owned()
        );
    }

    #[test]
    fn a_name_cannot_become_an_option_or_a_command() {
        use DestinationError::{Character, Dash, Empty, Port};
        let refused = |text: &str| Destination::parse(text).unwrap_err();
        // What ssh would take for an option, as the host or as the user.
        assert_eq!(refused("-oProxyCommand=id"), Dash);
        assert_eq!(refused("-v"), Dash);
        assert_eq!(refused("-ana@host"), Dash);
        assert_eq!(refused("ana@-host"), Dash);
        // What would be more than a word, for ssh or for a shell.
        assert_eq!(refused("host name"), Character(' '));
        assert_eq!(refused("ana smith@host"), Character(' '));
        assert_eq!(refused("host\tname"), Character('\t'));
        assert_eq!(refused("host\n"), Character('\n'));
        for character in ";|&$`'\"\\<>()*?!#~{}=,/".chars() {
            assert_eq!(refused(&format!("ho{character}st")), Character(character));
            assert_eq!(refused(&format!("u{character}@host")), Character(character));
        }
        assert_eq!(refused(""), Empty);
        assert_eq!(refused("@host"), Empty);
        assert_eq!(refused("ana@"), Empty);
        assert_eq!(refused("host:"), Port(String::new()));
        assert_eq!(refused("host:0"), Port("0".into()));
        assert_eq!(refused("host:-p22"), Port("-p22".into()));
        assert_eq!(refused("host:99999"), Port("99999".into()));
        assert_eq!(refused("[::1]:x"), Port("x".into()));
        assert_eq!(refused("host:22 -v").to_string(), "'22 -v' is not a port.");
        assert_eq!(refused("a b").to_string(), "A name cannot have a space.");
    }
}
