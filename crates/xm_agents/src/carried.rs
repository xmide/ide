//! The tools of xmide for an agent that knows servers only as programs (decision-127). Each set is
//! given to it as one, which is xmide itself and only carries the lines to here and back
//! (`xm_process::carry`).
//!
//! What a program says is read on its own thread, and answered there if it needs no tool. The use
//! of one goes to whoever owns the sessions, as that of an agent which asks over its connection.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};
use xm_process::carry::{Caller, Door, IS_SUPPORTED, Pass, WORD};

use crate::content::Content;
use crate::mcp_lines::{Heard, Lines};
use crate::tools::{ToolRequestId, ToolSet};
use crate::user_servers::{Reached, UserServer};

/// Where those programs arrive. There is one for each xmide, made when the first agent needs it: a
/// clone is the same one.
#[derive(Clone)]
pub struct ToolsDoor(Arc<Inside>);

struct Inside {
    program: String,
    /// The last is the one that is lent. `None` once it is closed for good.
    doors: Mutex<Option<Vec<Door>>>,
}

impl ToolsDoor {
    /// `program` is this xmide, as an agent can start it at any time: a whole path. `None` if this
    /// system cannot do it, or the path is another, or no text.
    pub fn new(program: &Path) -> Option<Self> {
        let is_right = IS_SUPPORTED && program.is_absolute();
        let program = program.to_str().filter(|_| is_right)?.to_owned();
        let doors = Mutex::new(Some(Vec::new()));
        Some(Self(Arc::new(Inside { program, doors })))
    }

    /// Cuts off all programs and leaves nothing on the disk, for good: xmide ends.
    pub fn close(&self) {
        let doors = lock(&self.0.doors).take();
        drop(doors);
    }

    /// Lets in what the agent whose process is `agent` starts, for the tools of `set`. `tell` is
    /// told what comes of it.
    pub(crate) fn lend(
        &self,
        agent: u32,
        set: &ToolSet,
        tell: Arc<dyn Fn(Carried) + Send + Sync>,
    ) -> io::Result<Lent> {
        let program = &self.0.program;
        // It was moved or taken away. An agent may refuse the whole session for it.
        if !Path::new(program).is_file() {
            let why = format!("{program} is not there any more. Quit xmide and open it again");
            return Err(io::Error::other(why));
        }
        let mut doors = lock(&self.0.doors);
        let doors = doors
            .as_mut()
            .ok_or_else(|| io::Error::other("xmide ends"))?;
        // Nobody finds the way to it any more. Who came before is still heard there.
        if !doors.last().is_some_and(Door::is_there) {
            doors.push(Door::open()?);
        }
        let (name, set) = (set.name.clone(), set.clone());
        let refused = {
            let tell = tell.clone();
            move || tell(Carried::Refused)
        };
        let calls = move |caller| {
            tell(Carried::CameIn);
            let talk = Arc::new(Talk {
                lines: Mutex::new(Lines::new(set.clone())),
                caller,
            });
            let (set, mut last) = (set.name.clone(), 0);
            let hearing = Hearing(talk, tell.clone());
            let hears = move |line: Vec<u8>| {
                let Hearing(talk, tell) = &hearing;
                last += 1;
                let id = ToolRequestId(last);
                let heard = lock(&talk.lines).hear(&line, id);
                match heard {
                    Heard::Nothing => {}
                    Heard::Cancelled => tell(Carried::Unwanted),
                    Heard::Say(line) => talk.caller.say(line),
                    Heard::Use {
                        tool,
                        arguments,
                        session,
                    } => tell(Carried::Use(Box::new(Used {
                        set: set.clone(),
                        tool,
                        arguments,
                        session,
                        owed: OwedLine(talk.clone(), id),
                    }))),
                }
            };
            Box::new(hears) as xm_process::carry::Hears
        };
        let door = doors.last().expect("there is one");
        let pass = door.lend(agent, calls, refused)?;
        let reached = Reached::Program {
            command: program.clone(),
            args: vec![WORD.into()],
            env: pass.env().to_vec(),
        };
        Ok(Lent {
            server: UserServer { name, reached },
            _pass: pass,
        })
    }
}

/// What a program that was let in says, and who says it.
struct Talk {
    lines: Mutex<Lines>,
    caller: Caller,
}

/// A program that is heard. Dropped when it is gone: it does not wait any more then.
struct Hearing(Arc<Talk>, Arc<dyn Fn(Carried) + Send + Sync>);

impl Drop for Hearing {
    fn drop(&mut self) {
        lock(&self.0.lines).end();
        (self.1)(Carried::Unwanted);
    }
}

/// The program that an agent is given for a set. Dropped, it is cut off.
pub(crate) struct Lent {
    /// As one of the user's own is told of. Its variables have the secret.
    pub server: UserServer,
    _pass: Pass,
}

/// What comes of the program for a set.
#[derive(Debug)]
pub(crate) enum Carried {
    /// One was let in.
    CameIn,
    /// One was not, that has the secret: the agent did not start it, or what did has ended.
    Refused,
    Use(Box<Used>),
    /// One that waited for a tool does not any more.
    Unwanted,
}

/// A tool of a set is to be used, and a program waits.
#[derive(Debug)]
pub(crate) struct Used {
    pub set: String,
    pub tool: String,
    pub arguments: Map<String, Value>,
    /// See [`Heard::Use`].
    pub session: Value,
    pub owed: OwedLine,
}

/// The answer that a program waits for, by its own number for it.
pub(crate) struct OwedLine(Arc<Talk>, ToolRequestId);

impl fmt::Debug for OwedLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OwedLine({})", self.1.0)
    }
}

impl OwedLine {
    pub fn is_wanted(&self) -> bool {
        lock(&self.0.lines).is_waiting(self.1)
    }

    /// Returns whether it was still wanted.
    pub fn give(self, answer: Result<Vec<Content>, String>) -> bool {
        let line = lock(&self.0.lines).answer(self.1, answer);
        line.map(|line| self.0.caller.say(line)).is_some()
    }
}

fn lock<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    it.lock().unwrap_or_else(PoisonError::into_inner)
}
