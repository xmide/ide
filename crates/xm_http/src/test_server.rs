//! A server on this machine that says what a test tells it to.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// How long it waits for one that asks or reads.
const PATIENCE: Duration = Duration::from_secs(2);

/// What it answers.
#[derive(Clone, Debug)]
pub enum TestAnswer {
    /// With success.
    Body(String),
    Status(u16),
    /// That it is at this address.
    Moved(String),
    /// More and more of it.
    Endless,
    /// Nothing.
    Silence,
}

/// It ends when it is dropped.
pub struct TestServer {
    address: SocketAddr,
    asked: Arc<Mutex<Vec<String>>>,
    is_over: Arc<AtomicBool>,
    serving: Option<thread::JoinHandle<()>>,
}

impl TestServer {
    /// Starts one that says `answer` of each path.
    ///
    /// # Panics
    /// If this machine has no port for it.
    pub fn start(answer: impl Fn(&str) -> TestAnswer + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("there is a port");
        let address = listener.local_addr().expect("it has one");
        let (asked, is_over) = (Arc::new(Mutex::new(Vec::new())), Arc::default());
        let (heard, ends) = (Arc::clone(&asked), Arc::clone(&is_over));
        let serving = thread::spawn(move || {
            for stream in listener.incoming() {
                let is_over = || AtomicBool::load(&ends, Ordering::Relaxed);
                if is_over() {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let _ = serve(stream, &answer, &heard, &is_over);
            }
        });
        Self {
            address,
            asked,
            is_over,
            serving: Some(serving),
        }
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }

    /// The head of each request until now.
    pub fn asked(&self) -> Vec<String> {
        let asked = self.asked.lock();
        asked.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::Relaxed);
        // It waits for one more.
        let _ = TcpStream::connect(self.address);
        let _ = self.serving.take().map(thread::JoinHandle::join);
    }
}

fn serve(
    mut stream: TcpStream,
    answer: &impl Fn(&str) -> TestAnswer,
    heard: &Mutex<Vec<String>>,
    is_over: &dyn Fn() -> bool,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 && stream.read(&mut byte)? > 0 {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).trim_end().to_owned();
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    heard
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(head);
    let end = "content-length: 0\r\nconnection: close\r\n\r\n";
    match answer(&path) {
        TestAnswer::Body(body) => {
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            )
        }
        TestAnswer::Status(status) => write!(stream, "HTTP/1.1 {status} It\r\n{end}"),
        TestAnswer::Moved(to) => {
            write!(stream, "HTTP/1.1 302 Found\r\nlocation: {to}\r\n{end}")
        }
        TestAnswer::Endless => {
            write!(stream, "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")?;
            while !is_over() {
                stream.write_all(&[b'x'; 1024])?;
            }
            Ok(())
        }
        TestAnswer::Silence => {
            // Until the other one goes.
            stream.read(&mut byte).map(drop)
        }
    }
}
