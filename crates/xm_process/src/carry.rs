//! Lines between a program that an agent starts and the xmide that started the agent. So an agent
//! that knows servers only as programs reaches the tools of xmide (decision-127).
//!
//! That program is xmide itself, with [`WORD`] as its argument. Started so it is never the IDE: it
//! carries what comes on its input to the xmide of the agent, and what comes back to its output
//! ([`run`]). It does not know what the lines say, and writes nothing else to its output; if it
//! fails it says why on the one for errors. The other end is the [`Door`], in the xmide with the
//! windows, which lets an agent in with a [`Pass`].
//!
//! Who may speak has to have the secret of a pass **and** be a process that the agent of that pass
//! started, or one under it (`platform/caller.rs`). The secret is in the environment of the
//! program: every program of the user can read it there, so alone it proves nothing. Never is it an
//! argument, which all users of the machine can read, and nothing here writes it anywhere.
//!
//! It does not keep out, and nothing here can:
//! - a command that the agent runs, which is under it as well, nor what that lets in: it can hand
//!   its connection to any program;
//! - a program of the user that puts a socket of its own in place of the one of the door, to
//!   answer the agent itself: it can change how the agent is started as well;
//! - a program of the user that takes over the agent or this program, or reads their memory;
//! - who can be everybody on the machine, as root.
//!
//! And it does not let in a program whose starter has ended, as one left in the background by a
//! shell that is gone, or one that the agent has a service of the system start.
//!
//! What one says to the other first: the door a word that it never used before, and the program the
//! same one with the secret. It shows that the program was there after it was asked, which
//! `caller` needs.
//!
//! **The two can be of different versions**: the program is what stands at the path of xmide when
//! the agent starts it, which a build or an update can change while the other one runs. So this
//! stays as it is, for all versions: [`WORD`], alone; the two variables, and nothing else that is
//! needed; the word of the door and the secret, of 64 letters each and with no end of a line; then
//! lines, both ways. A test of xmide has each side speak with one that knows only this
//! (`tests/carried_lines.rs`).

mod door;
mod program;

pub use door::{Caller, Door, Hears, Pass};
pub use program::run;

/// Whether this system can have a [`Door`].
pub const IS_SUPPORTED: bool = cfg!(unix);

/// The argument with which xmide is started to carry lines.
pub const WORD: &str = "--carry-tools";

/// The variables that say where the door is, and the secret.
const SOCKET: &str = "XMIDE_TOOLS_SOCKET";
const KEY: &str = "XMIDE_TOOLS_KEY";

/// How many letters a secret has, and the word of the door: each four random bits.
#[cfg(unix)]
const KEY_LENGTH: usize = 64;
