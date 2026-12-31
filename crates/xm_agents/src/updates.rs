//! Whether there is a newer version of an agent than the one that is installed (decision-158).
//!
//! npm is asked for the versions of a package, and for nothing else: who calls [`UpdateRules::newest`]
//! decides when. Two versions are compared only if both are three numbers: of others it is not known
//! which is the newer one, and a guess would have the user update to something older.

use std::time::Duration;

use serde_json::Value;
use xm_http::{Client, Failure, Limits};

/// Where the versions of every package are.
const NPM: &str = "registry.npmjs.org";

/// The answer is a line for each tag of the package: some have one for every build.
const LIMITS: Limits = Limits {
    time: Duration::from_secs(10),
    bytes: 256 * 1024,
};

/// The user reads it: a number can have any amount of zeros before it.
const LONGEST_VERSION: usize = 40;

/// Where the newest version of an agent is found and how it is updated, as its plugin says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRules {
    /// The package of npm, `name` or `@scope/name`: it is a part of an address as it is.
    pub package: String,
    /// The tag of it that has the newest version.
    pub channel: String,
    /// The arguments with which the agent's own program updates itself. Empty if that is not said.
    pub run: Vec<String>,
    /// The variable with which the user blocks updates.
    pub blocked_by: Option<String>,
}

impl UpdateRules {
    /// The newest version, as npm says it now. It waits for the network: never on the UI thread.
    ///
    /// # Errors
    /// Why it is not known. An answer without three numbers for the channel is none.
    pub fn newest(&self, client: &Client) -> Result<String, Failure> {
        let path = format!("/-/package/{}/dist-tags", self.package);
        let answer = client.get(NPM, &path, &LIMITS)?;
        let tags: Option<Value> = serde_json::from_slice(&answer).ok();
        let version = tags.as_ref().and_then(|it| it.get(&self.channel)?.as_str());
        let version = version.filter(|it| it.len() <= LONGEST_VERSION && numbers(it).is_some());
        version.map(str::to_owned).ok_or_else(|| {
            let why = format!("npm says no version of three numbers for {}", self.channel);
            Failure::NoAnswer(why)
        })
    }
}

/// Whether the version `one` is newer than `other`. Not if one of them is anything but three numbers,
/// as a pre-release is.
pub fn is_newer(one: &str, other: &str) -> bool {
    let both = numbers(one).zip(numbers(other));
    both.is_some_and(|(one, other)| one > other)
}

pub(crate) fn numbers(version: &str) -> Option<[u64; 3]> {
    let number = |it: &str| {
        let is_number = !it.is_empty() && it.bytes().all(|it| it.is_ascii_digit());
        is_number.then(|| it.parse().ok()).flatten()
    };
    let all: Option<Vec<_>> = version.split('.').map(number).collect();
    all?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use xm_http::{TestAnswer, TestServer};

    use super::*;

    #[test]
    fn versions_are_compared_only_by_three_numbers() {
        for (one, other, is) in [
            ("2.1.358", "2.1.330", true),
            ("2.10.0", "2.9.9", true),
            ("3.0.0", "2.99.99", true),
            ("2.1.330", "2.1.330", false),
            ("2.1.330", "2.1.358", false),
            // Which of these is the newer one is not known.
            ("2.1.0", "2.1.0-beta.1", false),
            ("2.2.0-beta.1", "2.1.0", false),
            ("2.2.0+1", "2.1.0", false),
            ("2.2", "2.1.0", false),
            ("2.2.0.1", "2.1.0", false),
            ("v2.2.0", "2.1.0", false),
            ("+2.2.0", "2.1.0", false),
            ("2.2.99999999999999999999", "2.1.0", false),
            ("", "2.1.0", false),
        ] {
            assert_eq!(is_newer(one, other), is, "{one} and {other}");
        }
    }

    #[test]
    fn npm_is_asked_for_the_channels_of_a_package() {
        let server = TestServer::start(|path| match path {
            "/-/package/@acme/one/dist-tags" => TestAnswer::Body(
                r#"{"latest": "1.2.3", "next": "2.0.0-rc.1", "odd": 3, "bad": "1.2.3\nx"}"#.into(),
            ),
            "/-/package/long/dist-tags" => {
                TestAnswer::Body(format!("{{\"latest\": \"{}1.2.3\"}}", "0".repeat(1000)))
            }
            "/-/package/list/dist-tags" => TestAnswer::Body("[1]".into()),
            "/-/package/page/dist-tags" => TestAnswer::Body("<html>Sign in</html>".into()),
            _ => TestAnswer::Status(404),
        });
        let client = Client::of_tests(&server);
        let newest = |package: &str, channel: &str| {
            let rules = UpdateRules {
                package: package.into(),
                channel: channel.into(),
                run: Vec::new(),
                blocked_by: None,
            };
            rules.newest(&client)
        };
        assert_eq!(newest("@acme/one", "latest").as_deref(), Ok("1.2.3"));
        for (package, channel) in [
            ("@acme/one", "next"),
            ("@acme/one", "odd"),
            ("@acme/one", "bad"),
            ("@acme/one", "stable"),
            ("long", "latest"),
            ("list", "latest"),
            ("page", "latest"),
            ("gone", "latest"),
        ] {
            let answer = newest(package, channel);
            assert!(
                matches!(answer, Err(Failure::NoAnswer(_))),
                "{package} {channel}: {answer:?}"
            );
        }
    }
}
