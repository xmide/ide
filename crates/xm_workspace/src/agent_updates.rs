//! That a newer version of an agent is there, said in a chat with it (decision-158).
//!
//! When the agent of a chat is started, npm is asked for the newest version of its command, as its
//! plugin says where that is: at most once a day for each agent, by every copy of the IDE together, and
//! only if the setting `agents.check_for_updates` is on and the user does not block the updates of the
//! agent. What came of it is kept on this machine (`xm_project::KeptAgentUpdates`), and so is the
//! version that the user dismissed: it is not said again until there is a newer one.
//!
//! It is compared with what the program of the agent itself says now, as it may have been updated
//! outside of the IDE. All of that is on another thread, and whatever goes wrong is not worth a word:
//! the chat goes on as if nothing had been asked. What is found is said in one chat with the agent, over
//! the box (`agents_panel/new_version.rs`), and in the next that is started if that one is left.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui::{App, AppContext, Context, EntityId, WeakEntity};
use xm_agents::{UpdateRules, is_newer, version_of};
use xm_http::{Client, Failure};
use xm_project::KeptAgentUpdates;
use xm_settings::{Kind, Setting, Settings, Value};

use crate::agent_chat::AgentChat;
use crate::agent_terminal::tell;
use crate::{AgentKey, Agents, NotificationLevel, SessionStore};

const CHECK_KEY: &str = "agents.check_for_updates";

/// How long the program of an agent has to say its version.
const VERSION_TIME: Duration = Duration::from_secs(10);

/// How long what is said is there before a click counts.
const NOT_YET: Duration = Duration::from_millis(500);

pub(crate) fn setting() -> Setting {
    Setting {
        key: CHECK_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description:
            "Whether a chat with a coding agent says that a newer version of it is available. \
                      For that npm is asked for the versions of the agent, at most once a day for \
                      each, when a chat with it is opened. Only the name of its package is sent."
                .into(),
        per_language: false,
    }
}

/// A chat, by where it is and its number there: another one in that place is not it.
type ChatId = (WeakEntity<AgentChat>, u64);

/// What is known of newer versions while the IDE runs.
#[derive(Default)]
pub(crate) struct NewVersions {
    /// Who asks npm: see [`Agents::ask_for_updates`].
    client: Option<Client>,
    /// Those that are being looked for.
    looking: HashSet<AgentKey>,
    found: HashMap<AgentKey, NewVersion>,
}

/// A newer version of an agent than the one that is installed.
pub(crate) struct NewVersion {
    pub installed: String,
    pub newest: String,
    /// Where it is said, and since when.
    chat: ChatId,
    since: Instant,
}

impl NewVersion {
    /// Whether the chat that says it is still there.
    fn is_said(&self, cx: &App) -> bool {
        let chat = self.chat.0.upgrade();
        let number = chat.and_then(|it| Some(it.read(cx).chat()?.number));
        number == Some(self.chat.1)
    }
}

/// What a look is made with, taken from the thread that draws.
struct Look {
    key: AgentKey,
    rules: UpdateRules,
    /// The agent's own command, and the `PATH` it is started with.
    program: PathBuf,
    folders: OsString,
    kept: KeptAgentUpdates,
    client: Client,
}

impl Look {
    /// The version that is installed and the newest one, if that is newer and to be said. It waits for
    /// the network, and for the program.
    fn look(&self) -> Option<(String, String)> {
        let (owner, id) = (&*self.key.owner, &*self.key.id);
        let source = format!("{} {}", self.rules.package, self.rules.channel);
        let (known, now) = (self.kept.read(owner, id), SystemTime::now());
        let newest = match known.newest(&source, now) {
            Some(newest) => newest.map(str::to_owned),
            None => {
                // Before it is asked: where that cannot be kept it would be asked each time.
                let asks = |it: &mut xm_project::AgentUpdate| it.set_newest(&source, now, None);
                self.kept.change(owner, id, asks).ok()?;
                let newest = self.rules.newest(&self.client);
                let is_asked = !matches!(newest, Err(Failure::NotReached(_)));
                let newest = newest.ok();
                let kept = self.kept.change(owner, id, |it| match is_asked {
                    true => it.set_newest(&source, now, newest.clone()),
                    false => {
                        // That can have been said meanwhile.
                        let dismissed = it.dismissed.take();
                        *it = known.clone();
                        it.dismissed = dismissed;
                    }
                });
                kept.ok()?;
                newest
            }
        }?;
        let dismissed = known.dismissed.as_ref();
        if dismissed.is_some_and(|it| !is_newer(&newest, it)) {
            return None;
        }
        let installed = version_of(&self.program, &self.folders, VERSION_TIME)?;
        is_newer(&newest, &installed).then_some((installed, newest))
    }
}

/// Where that is kept.
fn kept(cx: &App) -> Option<KeptAgentUpdates> {
    let sessions = cx.try_global::<SessionStore>()?;
    Some(KeptAgentUpdates::new(&sessions.0))
}

impl Agents {
    /// Has `client` ask for the newest versions of the agents. Only the application says so: no test of
    /// any crate asks a server on the internet.
    pub fn ask_for_updates(&mut self, client: Client) {
        self.new_versions.client = Some(client);
    }

    /// What to look for a newer version of the agent `key` with. `None` if nothing is to be asked.
    fn look_with(&self, key: &AgentKey, cx: &App) -> Option<Look> {
        // Never of a project: it could have the user's switch on.
        let settings = Settings::global(cx);
        let is_on = settings.and_then(|it| it.read(cx).get::<bool>(CHECK_KEY, None));
        let client = self.new_versions.client.clone()?;
        let (agent, options, found, path) = self.known(key).ok()?;
        let rules = agent.updates.clone().filter(|_| is_on != Some(false))?;
        let is_blocked = rules.blocked_by.as_ref().is_some_and(|name| {
            let its = options.env.as_ref().unwrap_or(agent.declared_env());
            let own = its.get(name).map(OsString::from);
            let of_xmide = || (self.surroundings()?.variable)(name);
            own.or_else(of_xmide).is_some_and(|it| {
                let it = it.to_string_lossy().trim().to_ascii_lowercase();
                !matches!(&*it, "" | "0" | "false")
            })
        });
        Some(Look {
            key: key.clone(),
            rules,
            program: found.command.path().filter(|_| !is_blocked)?.to_path_buf(),
            folders: path.folders.clone(),
            kept: kept(cx)?,
            client,
        })
    }

    /// The agent of `chat` was started: looks whether a newer version is there. If another chat says
    /// one already it stays there, but only if it is still so: the agent may have been updated outside
    /// of the IDE.
    pub(crate) fn look_for_new_version(
        &mut self,
        key: &AgentKey,
        chat: ChatId,
        cx: &mut Context<Self>,
    ) {
        if self.new_versions.looking.contains(key) {
            return;
        }
        let Some(look) = self.look_with(key, cx) else {
            self.new_versions.found.remove(key);
            return cx.notify();
        };
        let was_said = self.new_versions.found.contains_key(key);
        self.new_versions.looking.insert(key.clone());
        let key = key.clone();
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { look.look() }).await;
            let _ = this.update(cx, |this, cx| {
                this.new_versions.looking.remove(&key);
                // It was dismissed meanwhile.
                if was_said && !this.new_versions.found.contains_key(&key) {
                    return;
                }
                let before = this.new_versions.found.remove(&key);
                let before = before.filter(|it| it.is_said(cx)).map(|it| it.chat);
                if let Some((installed, newest)) = found {
                    let new = NewVersion {
                        installed,
                        newest,
                        chat: before.unwrap_or(chat),
                        since: cx.background_executor().now(),
                    };
                    this.new_versions.found.insert(key, new);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The newer version of the agent `key` that this chat says.
    pub(crate) fn new_version(
        &self,
        key: &AgentKey,
        chat: EntityId,
        number: u64,
    ) -> Option<&NewVersion> {
        let its = self.new_versions.found.get(key);
        its.filter(|it| (it.chat.0.entity_id(), it.chat.1) == (chat, number))
    }

    /// The user does not want to hear of that version any more, with a click that may be of something
    /// that was there before, or with a command.
    pub(crate) fn dismiss_new_version(
        &mut self,
        key: &AgentKey,
        is_click: bool,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let is_new = |it: &NewVersion| is_click && now.duration_since(it.since) < NOT_YET;
        if self.new_versions.found.get(key).is_none_or(is_new) {
            return;
        }
        let new = self.new_versions.found.remove(key).expect("it is there");
        cx.notify();
        let dismiss = |it: &mut xm_project::AgentUpdate| it.dismissed = Some(new.newest);
        let written = kept(cx).map(|it| it.change(&key.owner, &key.id, dismiss));
        if let Some(Err(error)) = written {
            let text = format!("That you dismissed the new version cannot be kept: {error}.");
            tell(NotificationLevel::Warning, text, cx);
        }
    }
}

impl AgentChat {
    /// Has a newer version of its agent looked for, once nothing is being changed: other chats are
    /// looked at.
    pub(crate) fn look_for_new_version(&self, cx: &mut Context<Self>) {
        let Some(chat) = self.chat() else { return };
        let (key, chat) = (chat.agent.clone(), (cx.weak_entity(), chat.number));
        cx.defer(move |cx| {
            let agents = Agents::global(cx);
            agents.update(cx, |it, cx| it.look_for_new_version(&key, chat, cx));
        });
    }
}
