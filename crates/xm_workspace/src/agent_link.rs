//! A page that an agent asks the user to open, as the question over the prompt shows it
//! (`agent_question.rs`, decision-131).
//!
//! The address comes from the agent, and can be made to seem another. So it is read as a browser
//! reads it, and what is shown is what will be opened: the name of the server in Latin letters
//! only, apart from the whole address, and what is not seen written out. What is still to be
//! known of it is said in the words of xmide. One that is not of the web, or that cannot be
//! shown whole, is shown and cannot be opened.

use url::{Host, Url};
use xm_agents::ElicitationAnswer;
use xm_icons::Icon;
use xm_markdown::is_hidden;

use crate::agent_request::{LONGEST, Request};

/// The answers there are, what each does and its sign. The one that opens the page is the last:
/// the keys start at the first, so that one key and Enter do not open it.
pub(crate) const ANSWERS: [(ElicitationAnswer, &str, Icon); 3] = [
    (ElicitationAnswer::Decline, "No, do not open it", Icon::X),
    (
        ElicitationAnswer::Cancel,
        "Close, and say neither yes nor no",
        Icon::Minus,
    ),
    (
        ElicitationAnswer::Accept,
        "Open it in the browser",
        Icon::Check,
    ),
];

/// How long the name of a server may be, as in the system of names of the network.
const LONGEST_HOST: usize = 253;
/// Of one longer than this it is said apart how it ends, which says whose it is: with so many of
/// its last letters.
const LONG_HOST: usize = 30;
const ITS_END: usize = 20;

/// A page that can be opened, or not.
pub(crate) struct Page {
    /// Its address, as the browser is given it. `None` if it is not to be opened.
    pub address: Option<String>,
    /// The name of its server.
    pub host: String,
}

impl Page {
    /// What `agent` asks when it wants `asked` to be opened, and says `message` of it. And how
    /// that is shown.
    pub fn of(agent: &str, message: &str, asked: &str) -> (Self, Request) {
        let read = read(asked);
        let mut warnings = Vec::new();
        let (address, host) = match &read {
            Ok(url) => {
                warnings = warnings_of(url);
                (Some(url.to_string()), url.host_str().unwrap_or_default())
            }
            Err(why) => {
                warnings.push(format!("It cannot be opened: {why}"));
                (None, "")
            }
        };
        if asked.contains(is_hidden) {
            warnings.push("It was given with characters that are not seen".into());
        }
        let shown = address.as_deref().unwrap_or(asked);
        // First where it leads: what the agent says of it can be long.
        let mut quotes = vec![("The whole address", shown)];
        if address.is_some() {
            quotes.insert(0, ("It is a page of", host));
        }
        quotes.push(("In the words of the agent", message));
        let asks = format!("{agent} wants you to open a page");
        let mut request = Request::quoting(asks, &quotes, warnings);
        // The end of a number says nothing.
        let is_name = read.as_ref().is_ok_and(|it| !is_number(it));
        request.end = (is_name && host.len() > LONG_HOST).then(|| {
            let end = &host[host.len() - ITS_END..];
            format!("Server: \u{2026}{end}")
        });
        let host = host.to_owned();
        (Self { address, host }, request)
    }
}

/// The address `text` is, as a browser has it. The error says why it is not opened.
fn read(text: &str) -> Result<Url, &'static str> {
    let none = "it is no address of a page";
    let url = Url::parse(text).map_err(|_| none)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https are");
    }
    // The system opens nothing for a name with other signs, as braces, which are let in above.
    let is_sign = |it: char| !it.is_ascii_alphanumeric() && !"-_.".contains(it);
    if url.domain().is_none_or(|it| it.contains(is_sign)) && !is_number(&url) {
        return Err(none);
    }
    if url.host_str().is_some_and(|it| it.len() > LONGEST_HOST) {
        return Err("the name of its server is too long");
    }
    // It has Latin letters only now, one byte each.
    if url.as_str().len() > LONGEST {
        return Err("it is too long to be shown");
    }
    Ok(url)
}

/// Whether the server is said with its number, and not with a name.
fn is_number(url: &Url) -> bool {
    matches!(url.host(), Some(Host::Ipv4(_) | Host::Ipv6(_)))
}

/// Whether the server is this machine.
fn is_here(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.strip_suffix('.').unwrap_or(name);
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// What is to be known of an address, a line for each.
fn warnings_of(url: &Url) -> Vec<String> {
    let mut warnings = Vec::new();
    let host = url.host_str().unwrap_or_default();
    if host.split('.').any(|it| it.starts_with("xn--")) {
        warnings.push("Letters of its name can pass for others (Punycode)".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        warnings.push("What is before the @ is not where it leads".into());
    }
    if let Some(port) = url.port().filter(|_| !is_here(url)) {
        warnings.push(format!("Port {port} is not the usual one"));
    }
    if url.scheme() == "http" && !is_here(url) {
        warnings.push("It is not encrypted (http): others can read it".into());
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The address that is opened, and the first words of each warning.
    fn known(text: &str) -> (Option<String>, String) {
        let read = read(text);
        let warnings = read.as_ref().map(warnings_of).unwrap_or_default();
        let starts = warnings.iter().map(|it| it.split(' ').next().unwrap());
        let starts = starts.collect::<Vec<_>>().join(" ");
        (read.ok().map(Into::into), starts)
    }

    #[test]
    fn an_address_is_what_the_browser_makes_of_it() {
        for (text, address, warnings) in [
            ("https://example.com/a?b#c", "https://example.com/a?b#c", ""),
            ("https://example.com:443", "https://example.com/", ""),
            (
                "https://bank.com@evil.example",
                "https://bank.com@evil.example/",
                "What",
            ),
            (
                "https://:x@evil.example/",
                "https://:x@evil.example/",
                "What",
            ),
            // What stands for a slash does it here too: it leads to the first.
            (
                "https://evil.example\\@bank.com/",
                "https://evil.example/@bank.com/",
                "",
            ),
            ("https:evil.example", "https://evil.example/", ""),
            (
                "https://\u{430}pple.com",
                "https://xn--pple-43d.com/",
                "Letters",
            ),
            (
                "https://a.XN--pple-43d.com/",
                "https://a.xn--pple-43d.com/",
                "Letters",
            ),
            (
                "https://bank.com\u{2044}a.evil.example/",
                "https://bank.xn--coma-2g7a.evil.example/",
                "Letters",
            ),
            (
                "https://ba\u{ad}nk.com/\u{202e}a",
                "https://bank.com/%E2%80%AEa",
                "",
            ),
            (
                "https://evil.example:8443/",
                "https://evil.example:8443/",
                "Port",
            ),
            ("http://evil.example/", "http://evil.example/", "It"),
            ("http://localhost:80/", "http://localhost/", ""),
            ("http://127.1:3000/", "http://127.0.0.1:3000/", ""),
            ("http://localhost.:3000/", "http://localhost.:3000/", ""),
            ("http://a.localhost/", "http://a.localhost/", ""),
            ("http://alocalhost/", "http://alocalhost/", "It"),
            (
                "https://a_b.example-c.com./",
                "https://a_b.example-c.com./",
                "",
            ),
            ("http://[::1]/", "http://[::1]/", ""),
            (
                "http://localhost.evil.example/",
                "http://localhost.evil.example/",
                "It",
            ),
        ] {
            let expected = (Some(address.to_owned()), warnings.to_owned());
            assert_eq!(known(text), expected, "{text}");
        }
    }

    #[test]
    fn what_is_not_of_the_web_is_not_opened() {
        let long = format!("https://example.com/{}", "a".repeat(LONGEST));
        for text in [
            "",
            "example.com",
            "/etc/passwd",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "vscode://a",
            "https://evil.example{a}/",
            "https://evil\".example/",
            "https://evil`.example/",
            &long,
        ] {
            assert_eq!(known(text).0, None, "{text}");
        }
        // The longest name that there can be, and one letter more.
        let labels = "a".repeat(49) + ".";
        for (last, is_open) in [("com", true), ("coma", false)] {
            let host = labels.repeat(5) + last;
            let read = known(&format!("https://{host}/"));
            assert_eq!(read.0.is_some(), is_open, "{host}");
        }
    }
}
