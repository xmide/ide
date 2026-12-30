//! Small requests over https: what the IDE itself asks a server on the internet (decision-158).
//!
//! It is one request for one answer that is short, and nothing is kept between two. Only https, with
//! the certificates that the system trusts; no redirect is followed, so nobody else is asked than who
//! was named; and there is a limit to how long it takes and how much is read. The server is told that
//! it is xmide, and nothing else. A proxy is used if the environment names one, as `HTTPS_PROXY`.
//!
//! Who asks decides when, and says what is sent. Never on the UI thread: [`Client::get`] waits.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;
use std::{error, fmt};

use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Error, Timeout};

#[cfg(feature = "test-server")]
mod test_server;

#[cfg(feature = "test-server")]
pub use test_server::{TestAnswer, TestServer};

/// What the server is told that asks.
const NAME: &str = "xmide";

/// How much may be asked for with one request.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// For all of it, from looking up the name of the server.
    pub time: Duration,
    /// Of the answer.
    pub bytes: u64,
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Nothing was asked: there is no network, or no safe connection with that server.
    NotReached(String),
    /// It was asked, and there is no answer that can be used.
    NoAnswer(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotReached(why) | Self::NoAnswer(why) => f.write_str(why),
        }
    }
}

impl error::Error for Failure {}

/// Who asks.
#[derive(Clone, Debug, Default)]
pub struct Client {
    /// The server of a test, on this machine, that is asked in place of every other one.
    tests: Option<String>,
}

impl Client {
    /// One that asks `server`, without https, whatever host it is given.
    #[cfg(feature = "test-server")]
    pub fn of_tests(server: &TestServer) -> Self {
        Self {
            tests: Some(server.address()),
        }
    }

    /// What `host` has at `path`, which starts with `/` and is as it is written in an address.
    ///
    /// # Errors
    /// Why there is no answer. One with another status than success is none.
    pub fn get(&self, host: &str, path: &str, limits: &Limits) -> Result<Vec<u8>, Failure> {
        let origin = match &self.tests {
            Some(server) => server.clone(),
            None => format!("https://{host}"),
        };
        self.ask(&format!("{origin}{path}"), limits)
    }

    fn ask(&self, address: &str, limits: &Limits) -> Result<Vec<u8>, Failure> {
        let mut agent = Agent::config_builder()
            .https_only(self.tests.is_none())
            .max_redirects(0)
            .timeout_global(Some(limits.time))
            .user_agent(NAME);
        agent = match &self.tests {
            // Not through a proxy that the machine of a developer has.
            Some(_) => agent.proxy(None),
            None => agent.tls_config(tls()),
        };
        let agent = agent.build().new_agent();
        let mut answer = agent.get(address).call().map_err(failure)?;
        // It says that it is elsewhere.
        if !answer.status().is_success() {
            return Err(Failure::NoAnswer(format!(
                "http status: {}",
                answer.status()
            )));
        }
        let body = answer.body_mut().with_config().limit(limits.bytes);
        body.read_to_vec()
            .map_err(|error| Failure::NoAnswer(error.to_string()))
    }
}

/// With the certificates that the system trusts now.
fn tls() -> TlsConfig {
    let system = rustls_native_certs::load_native_certs().certs;
    let system = system.iter().map(|it| Certificate::from_der(it).to_owned());
    #[allow(deprecated, reason = "one library of cryptography in the IDE: ring")]
    let provider = rustls::crypto::ring::default_provider();
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .root_certs(RootCerts::from(system))
        .build()
}

fn failure(error: Error) -> Failure {
    let is_before = match &error {
        Error::HostNotFound
        | Error::ConnectionFailed
        | Error::ConnectProxyFailed(_)
        | Error::InvalidProxyUrl
        | Error::Tls(_)
        | Error::Rustls(_)
        | Error::RequireHttpsOnly(_)
        | Error::Timeout(Timeout::Resolve | Timeout::Connect) => true,
        // Whatever keeps a connection from being there, as a name that is not found or a
        // certificate that is not trusted. Not what ends one.
        Error::Io(error) => !matches!(
            error.kind(),
            ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::BrokenPipe
                | ErrorKind::UnexpectedEof
        ),
        _ => false,
    };
    match is_before {
        true => Failure::NotReached(error.to_string()),
        false => Failure::NoAnswer(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        time: Duration::from_secs(10),
        bytes: 100,
    };

    #[test]
    fn a_server_is_told_nothing_but_what_is_asked_and_that_it_is_xmide() {
        let server = TestServer::start(|path| TestAnswer::Body(format!("this is {path}")));
        let client = Client::of_tests(&server);
        let answer = client.get("registry.example", "/a%2Fb/c", &LIMITS);
        assert_eq!(answer, Ok(b"this is /a%2Fb/c".to_vec()));
        let asked = server.asked();
        let mut lines: Vec<_> = asked[0].lines().map(str::to_ascii_lowercase).collect();
        assert_eq!(lines.remove(0), "get /a%2fb/c http/1.1");
        lines.retain(|it| !it.starts_with("host: 127.0.0.1:"));
        lines.sort();
        assert_eq!(lines, ["accept: */*", "user-agent: xmide"]);
    }

    #[test]
    fn what_is_no_short_answer_of_that_server_is_none() {
        let other = TestServer::start(|_| TestAnswer::Body("here".into()));
        let there = other.address();
        let server = TestServer::start(move |path| match path {
            "/moved" => TestAnswer::Moved(there.clone()),
            "/long" => TestAnswer::Body("x".repeat(101)),
            "/whole" => TestAnswer::Body("x".repeat(100)),
            // It never says how long it is.
            "/endless" => TestAnswer::Endless,
            "/silent" => TestAnswer::Silence,
            _ => TestAnswer::Status(404),
        });
        let client = Client::of_tests(&server);
        assert_eq!(client.get("", "/whole", &LIMITS).unwrap().len(), 100);
        for path in ["/moved", "/long", "/endless", "/gone"] {
            let answer = client.get("", path, &LIMITS);
            assert!(matches!(answer, Err(Failure::NoAnswer(_))), "{answer:?}");
        }
        assert!(other.asked().is_empty());
        let short = Limits {
            time: Duration::from_millis(200),
            ..LIMITS
        };
        let Err(Failure::NoAnswer(why)) = client.get("", "/silent", &short) else {
            panic!("there is an answer");
        };
        // And not as the server went.
        assert!(why.contains("timeout"), "{why}");
    }

    #[test]
    fn it_is_known_that_nobody_was_asked() {
        let server = TestServer::start(|_| TestAnswer::Status(200));
        let client = Client::of_tests(&server);
        drop(server);
        let answer = client.get("", "/", &LIMITS);
        assert!(matches!(answer, Err(Failure::NotReached(_))), "{answer:?}");
        // What the system says without a network.
        let error = std::io::Error::other("failed to lookup address information");
        assert!(matches!(failure(error.into()), Failure::NotReached(_)));
        let error = std::io::Error::from(ErrorKind::ConnectionReset);
        assert!(matches!(failure(error.into()), Failure::NoAnswer(_)));
    }

    /// The client of the application, with a server of this machine: it goes nowhere else.
    #[test]
    fn nothing_is_asked_without_https() {
        let server = TestServer::start(|_| TestAnswer::Status(200));
        let client = Client::default();
        let address = server.address();
        let answer = client.ask(&address, &LIMITS);
        assert!(matches!(answer, Err(Failure::NotReached(_))), "{answer:?}");
        // The server does not speak it.
        let host = address.strip_prefix("http://").unwrap();
        assert!(client.get(host, "/", &LIMITS).is_err());
        assert!(server.asked().iter().all(|it| !it.contains("GET")));
    }
}
