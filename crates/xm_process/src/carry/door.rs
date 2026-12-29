//! The side of [`carry`](super) that is in the xmide with the windows: where the programs that
//! agents start arrive, and who of them is let in.
//!
//! What comes is not trusted, also of one that is let in. All that it can take has an end: how long
//! a line is, what waits for it to read, how many there are, and how long one may take to say who
//! it is or to take what it is given.

/// What a caller says, line by line, without their ends. Dropped when the caller is gone.
pub type Hears = Box<dyn FnMut(Vec<u8>) + Send>;

#[cfg(not(unix))]
pub use no_door::{Caller, Door, Pass};
#[cfg(unix)]
pub use unix::{Caller, Door, Pass};

#[cfg(unix)]
mod unix {
    use std::fs::{self, File};
    use std::io::{self, BufReader, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, poll};

    use super::Hears;
    use crate::ask::LONGEST_SOCKET_PATH;
    use crate::carry::{KEY, KEY_LENGTH, SOCKET};
    use crate::frame::read_line_up_to;
    use crate::platform::caller::{Process, caller, now, process};

    /// The longest line that is heard, in bytes. A request may have 1 MB (`mcp_lines.rs` of
    /// xm_agents), and one that is written with escapes is longer than what it says. Who sends a
    /// longer one is cut off, as there is no way to know what it was.
    const LONGEST_LINE: usize = 4 * 1024 * 1024;

    /// How much may wait for one to read it, in bytes, before it is cut off.
    const MOST_UNREAD: usize = 16 * 1024 * 1024;

    /// How long one write may wait for a caller that reads nothing. It is cut off with the second
    /// that does, as the first has still written what there was room for.
    const SLOWEST_READ: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

    /// How long one may take to give the secret, all of it.
    const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

    /// How long it does nothing after one could not be received.
    const PAUSE: Duration = Duration::from_millis(50);

    /// How many there can be at once under one agent, for all that it was lent, with those that
    /// have not said yet who they are.
    const MOST_CALLERS: usize = 64;

    /// Where the programs that agents start arrive. One is enough for all agents. Dropped, it is
    /// closed, all callers are cut off, and nothing of it is left on the disk.
    pub struct Door {
        inside: Arc<Mutex<Inside>>,
        folder: PathBuf,
        socket: String,
        /// Closed, it ends the thread that waits for callers.
        open: Option<UnixStream>,
        waits: Option<JoinHandle<()>>,
    }

    /// Lets in what one agent starts, for one thing that it is lent. Dropped, it is worth nothing
    /// any more, and who came in with it is cut off. What such a one had said before can still be
    /// heard after that, for a moment, on its own thread.
    pub struct Pass {
        inside: Arc<Mutex<Inside>>,
        id: u64,
        env: [(String, String); 2],
    }

    /// One that was let in: to answer it. It can be kept, and used after it is gone, for nothing.
    #[derive(Clone)]
    pub struct Caller {
        /// Once the caller is gone nothing holds it, so that the system closes it.
        stream: Weak<UnixStream>,
        lines: Sender<Option<String>>,
        unread: Arc<AtomicUsize>,
    }

    #[derive(Default)]
    struct Inside {
        passes: Vec<Admits>,
        callers: Vec<Open>,
    }

    /// What is known of a pass here.
    struct Admits {
        id: u64,
        key: String,
        agent: Process,
        calls: Arc<dyn Fn(Caller) -> Hears + Send + Sync>,
        refused: Arc<dyn Fn() + Send + Sync>,
    }

    /// A connection.
    struct Open {
        id: u64,
        /// The number of the agent it is under. `None` for one that is of nobody.
        agent: Option<u32>,
        /// With which it was let in.
        pass: Option<u64>,
        stream: Arc<UnixStream>,
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn next() -> u64 {
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn lock(inside: &Mutex<Inside>) -> MutexGuard<'_, Inside> {
        inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Random letters, from the system.
    fn secret() -> io::Result<String> {
        let mut random = [0; KEY_LENGTH / 2];
        File::open("/dev/urandom")?.read_exact(&mut random)?;
        Ok(random.iter().map(|it| format!("{it:02x}")).collect())
    }

    impl Door {
        /// Opens one, in a folder that is made for it and that only this user can reach.
        ///
        /// # Errors
        /// If that cannot be made.
        pub fn open() -> io::Result<Self> {
            Self::open_in(&std::env::temp_dir())
        }

        fn open_in(folder: &Path) -> io::Result<Self> {
            let name = format!("xmide-tools-{}", &secret()?[..16]);
            let socket = Path::new(&name).join("door");
            // One that is too long for a socket is no use, nor one that is no text, for a variable.
            let fits = |it: &PathBuf| it.as_os_str().len() <= LONGEST_SOCKET_PATH;
            let of_user = Some(folder.join(&socket)).filter(fits);
            let socket = of_user.unwrap_or_else(|| Path::new("/tmp").join(&socket));
            let folder = socket.parent().unwrap_or(&socket).to_path_buf();
            let socket = socket.into_os_string().into_string();
            let socket = socket.map_err(|_| io::Error::other("the folder for it is not a text"))?;
            // Closed from its first moment, and refused if there is anything of that name.
            fs::DirBuilder::new().mode(0o700).create(&folder)?;
            let mut door = Self {
                inside: Arc::default(),
                folder,
                socket,
                open: None,
                waits: None,
            };
            // From here on it is all taken away again if something fails.
            let listener = UnixListener::bind(&door.socket)?;
            listener.set_nonblocking(true)?;
            let (open, is_open) = UnixStream::pair()?;
            door.open = Some(open);
            let inside = door.inside.clone();
            let wait = move || {
                while waits(&listener, &is_open) {
                    match listener.accept() {
                        Ok((stream, _)) => receive(&inside, stream),
                        // It is said again at once, as when no more files can be opened.
                        Err(_) => thread::sleep(PAUSE),
                    }
                }
            };
            door.waits = Some(
                thread::Builder::new()
                    .name("tools door".into())
                    .spawn(wait)?,
            );
            Ok(door)
        }

        /// Whether a program can still arrive. The system clears its folder of temporary files,
        /// also while this runs: those that came before go on, and new ones need another door.
        pub fn is_there(&self) -> bool {
            Path::new(&self.socket).exists()
        }

        /// A pass for what the agent starts whose process is `agent`. `calls` is told of each that
        /// comes in, on a thread of its own, and gives who hears its lines. `refused` is told of each
        /// that has the secret and was turned away, as the agent did not start it or what did has ended.
        ///
        /// The agent has to run and not have been waited for: later its number may be of another.
        /// The pass is to be dropped when it ends.
        ///
        /// # Errors
        /// If the agent does not run, or the system gives no secret.
        pub fn lend(
            &self,
            agent: u32,
            calls: impl Fn(Caller) -> Hears + Send + Sync + 'static,
            refused: impl Fn() + Send + Sync + 'static,
        ) -> io::Result<Pass> {
            let agent = process(agent).ok_or(io::ErrorKind::NotFound)?;
            let (id, key) = (next(), secret()?);
            lock(&self.inside).passes.push(Admits {
                id,
                key: key.clone(),
                agent,
                calls: Arc::new(calls),
                refused: Arc::new(refused),
            });
            Ok(Pass {
                inside: self.inside.clone(),
                id,
                env: [(SOCKET.into(), self.socket.clone()), (KEY.into(), key)],
            })
        }
    }

    impl Drop for Door {
        fn drop(&mut self) {
            drop(self.open.take());
            if let Some(waits) = self.waits.take() {
                let _ = waits.join();
            }
            let gone = lock(&self.inside).cut_off(|_| true, |_| true);
            drop(gone);
            let _ = fs::remove_file(&self.socket);
            let _ = fs::remove_dir(&self.folder);
        }
    }

    impl Pass {
        /// The variables for the program that the agent is to start with [`WORD`], and for no
        /// other: they have the secret.
        ///
        /// [`WORD`]: crate::carry::WORD
        pub fn env(&self) -> &[(String, String)] {
            &self.env
        }
    }

    impl Drop for Pass {
        fn drop(&mut self) {
            let its = |pass| pass == self.id;
            let gone = lock(&self.inside).cut_off(its, |it| it.is_some_and(its));
            drop(gone);
        }
    }

    impl Inside {
        /// Takes `passes` away, and cuts off the callers that came in with one of `with`. What a
        /// pass had is only to be dropped when this is not locked any more: it may have another
        /// pass.
        fn cut_off(
            &mut self,
            passes: impl Fn(u64) -> bool,
            with: impl Fn(Option<u64>) -> bool,
        ) -> Vec<Admits> {
            for it in self.callers.iter().filter(|it| with(it.pass)) {
                let _ = it.stream.shutdown(Shutdown::Both);
            }
            self.passes.extract_if(.., |it| passes(it.id)).collect()
        }
    }

    impl Caller {
        /// Gives it `line`, which has no end of a line in it. Returns at once: it is written when
        /// the caller reads. One that lets too much wait is cut off.
        pub fn say(&self, line: String) {
            let size = line.len();
            if self.unread.fetch_add(size, Ordering::Relaxed) + size > MOST_UNREAD {
                self.cut_off();
            } else {
                // Nobody writes any more if it is gone.
                let _ = self.lines.send(Some(line));
            }
        }

        /// Ends the connection, and with it the program.
        pub fn cut_off(&self) {
            if let Some(stream) = self.stream.upgrade() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }

    /// Waits for somebody. `false` once the door is closed.
    fn waits(listener: &UnixListener, is_open: &UnixStream) -> bool {
        let mut either = [
            PollFd::new(listener, PollFlags::IN),
            PollFd::new(is_open, PollFlags::IN),
        ];
        // Interrupted, it is asked again.
        let _ = poll(&mut either, None);
        either[1].revents().is_empty()
    }

    /// Looks who it is that came, and hears it on a thread of its own. One that no agent started is
    /// asked for the secret too, and is not let in with it: it says for whom it was there, so that
    /// the user is told.
    fn receive(inside: &Arc<Mutex<Inside>>, stream: UnixStream) {
        let Some(who) = caller(&stream, now()) else {
            return;
        };
        let mut agents: Vec<_> = lock(inside).passes.iter().map(|it| it.agent).collect();
        agents.dedup();
        if agents.is_empty() {
            return;
        }
        let agent = agents.iter().find(|it| who.is_under(it)).map(|it| it.id);
        let (id, stream) = (next(), Arc::new(stream));
        {
            let callers = &mut lock(inside).callers;
            if callers.iter().filter(|it| it.agent == agent).count() >= MOST_CALLERS {
                return;
            }
            callers.push(Open {
                id,
                agent,
                pass: None,
                stream: stream.clone(),
            });
        }
        let counted = Counted(inside.clone(), id);
        let hear = move || {
            // Nobody waits for why not.
            if let Ok(calls) = let_in(&counted, &stream) {
                converse(&stream, &*calls);
            }
        };
        // Without a thread it is gone at once.
        let _ = thread::Builder::new()
            .name("tools caller".into())
            .spawn(hear);
    }

    /// A connection, for as long as it is counted: dropped, it is closed.
    struct Counted(Arc<Mutex<Inside>>, u64);

    impl Drop for Counted {
        fn drop(&mut self) {
            let callers = &mut lock(&self.0).callers;
            if let Some(at) = callers.iter().position(|it| it.id == self.1) {
                let _ = callers.swap_remove(at).stream.shutdown(Shutdown::Both);
            }
        }
    }

    /// Asks a connection for the secret, and looks again who it is.
    fn let_in(
        Counted(inside, id): &Counted,
        mut stream: &UnixStream,
    ) -> io::Result<Arc<dyn Fn(Caller) -> Hears + Send + Sync>> {
        let deadline = Instant::now() + PATIENCE;
        // That of a listener that does not wait does not wait either, on macOS.
        stream.set_nonblocking(false)?;
        stream.set_write_timeout(Some(SLOWEST_READ))?;
        let word = secret()?;
        let asked = now();
        stream.write_all(word.as_bytes())?;
        let mut answer = [0; 2 * KEY_LENGTH];
        let mut read = 0;
        while read < answer.len() {
            // Of all of it, and not of each piece. None is left: an error.
            let left = deadline.saturating_duration_since(Instant::now());
            stream.set_read_timeout(Some(left))?;
            match stream.read(&mut answer[read..])? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                more => read += more,
            }
        }
        stream.set_read_timeout(None)?;
        let refused = || io::Error::from(io::ErrorKind::PermissionDenied);
        let (said, key) = answer.split_at(KEY_LENGTH);
        if !is_same(said, word.as_bytes()) {
            return Err(refused());
        }
        // Whoever said the word was there after it was asked.
        let who = caller(stream, asked).ok_or_else(refused)?;
        let its = |it: &Admits| is_same(key, it.key.as_bytes());
        let of = lock(inside).passes.iter().find(|it| its(it)).map(|it| {
            // Told once this is not locked any more.
            (it.agent, it.refused.clone())
        });
        let (agent, turned_away) = of.ok_or_else(refused)?;
        if !who.is_under(&agent) {
            // Not of one that was only ended meanwhile, as with its agent.
            if caller(stream, asked).is_some() {
                turned_away();
            }
            return Err(refused());
        }
        let Inside { passes, callers } = &mut *lock(inside);
        // It may have been given back.
        let pass = passes.iter().find(|it| its(it)).ok_or_else(refused)?;
        let its = callers
            .iter_mut()
            .find(|it| it.id == *id)
            .ok_or_else(refused)?;
        its.pass = Some(pass.id);
        Ok(pass.calls.clone())
    }

    /// Whether two texts are the same, in a time that does not say how much of them is.
    fn is_same(one: &[u8], other: &[u8]) -> bool {
        let differ = one
            .iter()
            .zip(other)
            .fold(0, |all, (one, other)| all | (one ^ other));
        one.len() == other.len() && differ == 0
    }

    /// Hears what one says that was let in, until it has said all or is cut off.
    fn converse(stream: &Arc<UnixStream>, calls: &dyn Fn(Caller) -> Hears) {
        let (lines, to_write) = channel();
        let unread = Arc::new(AtomicUsize::new(0));
        let writes = {
            let (stream, unread) = (stream.clone(), unread.clone());
            move || write_lines(&stream, &to_write, &unread)
        };
        let Ok(writes) = thread::Builder::new()
            .name("tools answers".into())
            .spawn(writes)
        else {
            return;
        };
        let caller = Caller {
            stream: Arc::downgrade(stream),
            lines: lines.clone(),
            unread,
        };
        let mut hears = calls(caller);
        let mut reader = BufReader::new(&**stream);
        while let Ok(Some(line)) = read_line_up_to(LONGEST_LINE, &mut reader) {
            hears(line);
        }
        drop(hears);
        // What it was given before is still written.
        let _ = lines.send(None);
        let _ = writes.join();
    }

    fn write_lines(stream: &UnixStream, lines: &Receiver<Option<String>>, unread: &AtomicUsize) {
        let mut writer = stream;
        while let Ok(Some(line)) = lines.recv() {
            let size = line.len();
            let line = line + "\n";
            if writer.write_all(line.as_bytes()).is_err() {
                break;
            }
            unread.fetch_sub(size, Ordering::Relaxed);
        }
        let _ = stream.shutdown(Shutdown::Both);
    }

    #[cfg(test)]
    mod tests {
        use std::io::BufRead;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::mpsc::Receiver;

        use super::*;

        /// Waits this long for what comes at once, also when the machine is busy.
        const LONG: Duration = Duration::from_secs(20);

        /// A pass for this test, which is its own agent, that gives each line back.
        fn echoes(door: &Door) -> (Pass, Receiver<Caller>) {
            let (called, calls) = channel();
            let calls_of = move |caller: Caller| -> Hears {
                called.send(caller.clone()).unwrap();
                Box::new(move |line| caller.say(String::from_utf8(line).unwrap()))
            };
            let pass = door.lend(std::process::id(), calls_of, || {});
            (pass.unwrap(), calls)
        }

        fn connect(pass: &Pass) -> UnixStream {
            let stream = UnixStream::connect(&pass.env[0].1).unwrap();
            // Refused by macOS if it was closed already, and then nothing waits for it.
            let _ = stream.set_read_timeout(Some(LONG));
            stream
        }

        /// The word that the door says first.
        fn word(mut stream: &UnixStream) -> String {
            let mut word = [0; KEY_LENGTH];
            stream.read_exact(&mut word).unwrap();
            String::from_utf8(word.into()).unwrap()
        }

        /// One that says what it has to.
        fn enter(pass: &Pass) -> UnixStream {
            let mut stream = connect(pass);
            let answer = word(&stream) + &pass.env[1].1;
            stream.write_all(answer.as_bytes()).unwrap();
            stream
        }

        fn is_answered(mut stream: &UnixStream) -> bool {
            let mut answer = String::new();
            stream.write_all(b"ping\n").is_ok()
                && BufReader::new(stream).read_line(&mut answer).is_ok()
                && answer == "ping\n"
        }

        /// Whether nothing more comes from the door, and how long it was open.
        fn is_closed(mut stream: &UnixStream) -> Duration {
            let since = Instant::now();
            let left = stream.read_to_end(&mut Vec::new());
            // Or it is said to be reset, with what this had sent.
            let kind = left.err().map(|it| it.kind());
            assert!(
                matches!(kind, None | Some(io::ErrorKind::ConnectionReset)),
                "{kind:?}"
            );
            since.elapsed()
        }

        #[test]
        fn who_does_not_say_the_word_that_was_asked_is_not_let_in() {
            let door = Door::open().unwrap();
            let (pass, calls) = echoes(&door);
            let key = &pass.env[1].1;
            assert!(is_answered(&enter(&pass)));
            calls.recv().unwrap();
            // The word is another each time, so an answer cannot be ready before.
            let (one, other) = (connect(&pass), connect(&pass));
            let (of_one, of_other) = (word(&one), word(&other));
            assert_ne!(of_one, of_other);
            for (mut stream, answer) in [
                (one, of_other + key),
                (other, "0".repeat(KEY_LENGTH) + key),
                (connect(&pass), key.repeat(2)),
            ] {
                stream.write_all(answer.as_bytes()).unwrap();
                is_closed(&stream);
            }
            assert!(calls.try_recv().is_err());
            // Another pass has another secret, and one that was given back is worth nothing.
            let (second, _calls) = echoes(&door);
            assert_ne!(second.env[1], pass.env[1]);
            let (its, late) = (enter(&pass), connect(&pass));
            assert!(is_answered(&its));
            let answer = word(&late) + key;
            drop(pass);
            is_closed(&its);
            (&late).write_all(answer.as_bytes()).unwrap();
            is_closed(&late);
            assert!(is_answered(&enter(&second)));
        }

        #[test]
        fn one_that_says_nothing_or_too_slowly_is_closed_after_a_while() {
            let door = Door::open().unwrap();
            let (pass, calls) = echoes(&door);
            let silent = connect(&pass);
            let slow = connect(&pass);
            let answer = word(&slow) + &pass.env[1].1;
            let since = Instant::now();
            // Each piece comes in time, and all of them do not.
            let sent = answer.bytes().take_while(|it| {
                thread::sleep(PATIENCE / 50);
                (&slow).write_all(&[*it]).is_ok()
            });
            assert!(sent.count() < answer.len());
            assert!(since.elapsed() >= PATIENCE / 2);
            word(&silent);
            is_closed(&silent);
            assert!(calls.try_recv().is_err());
            // One that was let in may be silent for longer.
            let its = enter(&pass);
            thread::sleep(PATIENCE * 2);
            assert!(is_answered(&its));
        }

        #[test]
        fn there_is_a_limit_to_how_many_there_are_and_room_again_after_one() {
            let door = Door::open().unwrap();
            let (pass, _calls) = echoes(&door);
            let mut all: Vec<_> = (0..MOST_CALLERS).map(|_| enter(&pass)).collect();
            assert!(all.iter().all(is_answered));
            assert!(!is_asked(&pass));
            assert!(all.iter().all(is_answered));
            all.pop();
            let since = Instant::now();
            while !is_asked(&pass) {
                assert!(since.elapsed() < LONG);
            }
        }

        /// Whether one that comes now is asked who it is.
        fn is_asked(pass: &Pass) -> bool {
            let mut stream = connect(pass);
            let mut word = [0; KEY_LENGTH];
            stream.read_exact(&mut word).is_ok()
        }

        #[test]
        fn a_line_without_an_end_and_one_that_does_not_read_are_cut_off() {
            let door = Door::open().unwrap();
            let (pass, calls) = echoes(&door);
            let endless = enter(&pass);
            endless.set_write_timeout(Some(LONG)).unwrap();
            let piece = vec![b'x'; 64 * 1024];
            // On macOS what is written after it was cut off can go nowhere without an error.
            for _ in 0..2 * LONGEST_LINE / piece.len() {
                let _ = (&endless).write_all(&piece);
            }
            is_closed(&endless);
            calls.recv().unwrap();

            // More than may wait, at once.
            let deaf = enter(&pass);
            let caller = calls.recv().unwrap();
            let since = Instant::now();
            for _ in 0..=MOST_UNREAD / LONGEST_LINE {
                caller.say("x".repeat(LONGEST_LINE));
            }
            assert!(since.elapsed() < SLOWEST_READ, "nobody waits for it");
            is_closed(&deaf);
            // Less, but none of it is read for a while.
            let deaf = enter(&pass);
            let caller = calls.recv().unwrap();
            caller.say("x".repeat(LONGEST_LINE));
            thread::sleep(SLOWEST_READ * 4);
            let mut read = Vec::new();
            let _ = (&deaf).read_to_end(&mut read);
            assert!(read.len() < LONGEST_LINE);
            // It is gone, and nothing comes of it.
            caller.say("more".into());
            assert!(is_answered(&enter(&pass)));
        }

        #[test]
        fn the_folder_is_only_for_its_user_and_goes_with_the_door() {
            let long = std::env::temp_dir().join("x".repeat(LONGEST_SOCKET_PATH));
            for (folder, expected) in [
                (std::env::temp_dir(), std::env::temp_dir()),
                // There is no socket with such a path.
                (long, PathBuf::from("/tmp")),
            ] {
                let door = Door::open_in(&folder).unwrap();
                let (pass, _calls) = echoes(&door);
                let its = door.folder.clone();
                assert_eq!(its.parent(), Some(&*expected));
                assert_eq!(its.metadata().unwrap().permissions().mode() & 0o777, 0o700);
                let stream = enter(&pass);
                assert!(is_answered(&stream));
                let unknown = connect(&pass);
                drop(door);
                assert!(!its.exists());
                is_closed(&stream);
                is_closed(&unknown);
                assert!(UnixStream::connect(&pass.env[0].1).is_err());
            }
            assert!(Door::open_in(Path::new("/no/such/folder")).is_err());
        }

        #[test]
        fn nothing_is_lent_to_one_that_does_not_run() {
            let door = Door::open().unwrap();
            let mut child = std::process::Command::new("true").spawn().unwrap();
            child.wait().unwrap();
            let lent = door.lend(child.id(), |_| Box::new(|_| {}), || {});
            assert!(lent.is_err_and(|it| it.kind() == io::ErrorKind::NotFound));
        }
    }
}

/// Not done on this system yet: there is no door, so nobody has the others.
#[cfg(not(unix))]
mod no_door {
    use std::io;

    use super::Hears;

    pub enum Door {}
    pub enum Pass {}
    #[derive(Clone)]
    pub enum Caller {}

    impl Door {
        /// # Errors
        /// Always.
        pub fn open() -> io::Result<Self> {
            Err(unsupported())
        }

        pub fn is_there(&self) -> bool {
            match *self {}
        }

        /// # Errors
        /// Never: there is no door.
        pub fn lend(
            &self,
            _agent: u32,
            _calls: impl Fn(Caller) -> Hears + Send + Sync + 'static,
            _refused: impl Fn() + Send + Sync + 'static,
        ) -> io::Result<Pass> {
            match *self {}
        }
    }

    impl Pass {
        pub fn env(&self) -> &[(String, String)] {
            match *self {}
        }
    }

    impl Caller {
        pub fn say(&self, _line: String) {
            match *self {}
        }

        pub fn cut_off(&self) {
            match *self {}
        }
    }

    pub(in crate::carry) fn unsupported() -> io::Error {
        let message = "Carrying lines to an agent is not supported on this system yet.";
        io::Error::new(io::ErrorKind::Unsupported, message)
    }
}

#[cfg(not(unix))]
pub(super) use no_door::unsupported;
