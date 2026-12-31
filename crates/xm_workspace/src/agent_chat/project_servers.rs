//! The servers of tools that the `.mcp.json` of a project names, for an agent that does not start them
//! by itself, or is told not to; of one that does they are only asked about (`by_itself.rs`)
//! (decision-148). Somebody else may have written it, so the user is asked about each,
//! and the trust of the folder is not enough: one trusted last month can have another server today.
//!
//! - The file is read when a chat is about to ask for its session, and only that of its folder.
//!   Before the user said yes nothing of it is started, and no address in it is reached.
//! - The question has all of the server: its command, or its address, and its variables. One that
//!   cannot be shown whole is not asked about and not given: the user can import it
//!   (`agents_tab/connectors/import.rs`), as one that has a `${NAME}`, which xmide never fills in, or
//!   a secret where it cannot be told what else is there.
//! - It is short, or it is not read, and has first what matters. What the file wrote stands in a block
//!   or in quotation marks: a folder or a key can be named as if xmide said it.
//! - A yes is for exactly that ([`AcceptedServers`]), and is written. A no is kept while xmide runs. A
//!   question that is closed is neither, and that chat asks about no other. The trust of the folder takes both along when it goes.
//! - The user can take long to answer, so the file is read again before the session is asked for.
//! - One of the user's own connectors goes before one of the same name.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::lock::Mutex;
use gpui::{App, AppContext, AsyncApp, Context, Global, WeakEntity};
use xm_agents::{Reached, UserServer};
use xm_project::{AcceptedServers, RealFolder, Server, is_same_name};
use xm_ssh::QuestionKind;

use super::AgentChat;
use super::by_itself::Reads;
use super::connectors::{Look, MOST_CONNECTORS, NotGiven, WhyNotGiven, put};
use crate::agent_request::is_turned;
use crate::agent_terminal::tell;
use crate::agents::quoted;
use crate::connector_import::{FoundServer, Importable, PROJECT_FILE, read_of_project};
use crate::shown_folder::{ShownFolder, folder_name, seen, shortened};
use crate::ssh_question::{AskedBy, Words, ask_in, withdraw_unheard};
use crate::{AgentKey, NotificationLevel, SessionStore};

/// How many names of what the file has are said in a question.
const MOST_NAMES: usize = 5;
/// How wide the path of its program is at most there. The folder that a file gives as its PATH is in the
/// block, whole.
const PROGRAM_WIDTH: usize = 160;
const IMPORT: &str = "You can import the file under Connectors in the Agents tab";

/// What was answered in this run and is not written. A global.
#[derive(Default)]
pub(super) struct AskedServers {
    /// By the folder and a hash of all of the server.
    answers: HashMap<(PathBuf, u64), bool>,
    hasher: RandomState,
    /// The agents of which it was said in a chat that they wait for a yes of their own, with its folder.
    pub(super) told: HashSet<(AgentKey, PathBuf)>,
    /// One is asked about after the other, also of several chats: the answer can be for all of them.
    one_at_a_time: Arc<Mutex<()>>,
}

impl Global for AskedServers {}

/// One that is given if the user says yes to it.
pub(super) struct OfProject {
    /// That of the chat, with whose trust the yes goes.
    pub folder: RealFolder,
    /// Where the file is, if in another one, above that.
    pub above: Option<PathBuf>,
    pub name: String,
    pub found: FoundServer,
    /// Where its program is. Nothing for an address, or if it was not found.
    pub program: String,
    /// What the agent is given. `None` only for one that starts it by itself.
    pub server: Option<UserServer>,
    /// Whether the agent puts variables of the user into it, as xmide never does.
    pub has_variables: bool,
    /// The agent starts it: a no is for this chat alone, which there is none of then.
    pub is_by_itself: bool,
    /// Or it is all commands of the project that the agent runs (`project_commands.rs`).
    pub is_server: bool,
    /// Until it is asked.
    pub question: Option<Words>,
}

impl OfProject {
    /// What the user is told that it is.
    fn called(&self) -> String {
        match self.is_server {
            true => format!("the server {}", self.name),
            false => "what an agent does by itself in a project".into(),
        }
    }

    /// All that a yes is for. One for a server without the user's variables is not one with them.
    pub fn whole(&self) -> Vec<&str> {
        let its = [self.found.written.expose(), &*self.program].into_iter();
        its.chain(self.has_variables.then_some("variables"))
            .collect()
    }

    /// What a yes to it is kept by: the files of several folders can have one of a name.
    pub fn kept_as(&self) -> String {
        match &self.above {
            Some(it) => format!("{} in {}", self.name, it.display()),
            None => self.name.clone(),
        }
    }

    /// What the user said of it.
    fn answer(
        &self,
        kept: &AcceptedServers,
        run: &HashMap<(PathBuf, u64), bool>,
        key: u64,
    ) -> Option<bool> {
        let of_run = run.get(&(self.folder.path().into(), key)).copied();
        let of_run = of_run.filter(|is_yes| *is_yes || !self.is_by_itself);
        let is_accepted = || kept.accepts(&self.folder, &self.kept_as(), &self.whole());
        of_run.or_else(|| is_accepted().then_some(true))
    }

    /// Whether the file of the project has it as it was, and the folder is the same.
    pub fn is_there(&self) -> bool {
        let now = read_of_project(self.folder.path()).unwrap_or_default();
        let is_it = |it: &FoundServer| {
            it.name == self.found.name && it.written.expose() == self.found.written.expose()
        };
        self.folder.is_there() && now.iter().any(is_it)
    }
}

impl Look {
    /// Those that the project of the chat names, and why some of them cannot be given. It waits for the
    /// disk.
    pub(super) fn in_project(&self) -> (Vec<OfProject>, Vec<NotGiven>) {
        let nothing = (Vec::new(), Vec::new());
        let not_given = |name: Option<&str>, why| NotGiven {
            name: name.map(str::to_owned),
            why,
        };
        if self.takes_none {
            return nothing;
        }
        let is_known = match self.reads() {
            Reads::All | Reads::AfterOwnYes => return nothing,
            Reads::Nothing | Reads::ButNamed(_) => true,
            Reads::Unknown => false,
        };
        let read = read_of_project(&self.folder);
        if read.as_ref().is_ok_and(Vec::is_empty) {
            return nothing;
        }
        if !is_known {
            // As long as no plugin says it of any agent, there is nothing the user can do about it.
            if !self.is_reading_said {
                return nothing;
            }
            return (
                Vec::new(),
                vec![not_given(None, WhyNotGiven::MayReadItself)],
            );
        }
        let folder = RealFolder::of(&self.folder).map_err(|it| it.to_string());
        let (found, folder) = match read.and_then(|it| Ok((it, folder?))) {
            Ok(it) => it,
            Err(why) => {
                let why = format!("The {PROJECT_FILE} of this project cannot be used: {why}");
                return (Vec::new(), vec![not_given(None, WhyNotGiven::File(why))]);
            }
        };
        let own = self.kept.all().into_iter().filter_map(|it| it.1.ok());
        let own: Vec<_> = own.filter(|it| self.counts(it)).map(|it| it.name).collect();
        let (mut all, mut left_out) = nothing;
        let mut before: Vec<String> = Vec::new();
        for one in found {
            if own.iter().any(|it| is_same_name(it, &one.name)) {
                continue;
            }
            let name = one.name.clone();
            if before.iter().any(|it| is_same_name(it, &name)) {
                let why = "one before it has the same name.".into();
                left_out.push(not_given(Some(&name), WhyNotGiven::InProject(why)));
                continue;
            }
            before.push(name.clone());
            match self.of_project(one, &folder) {
                Ok(_) if own.len() + all.len() >= MOST_CONNECTORS => {
                    left_out.push(not_given(Some(&name), WhyNotGiven::TooMany));
                }
                Ok(one) => all.push(one),
                Err(why) => left_out.push(not_given(Some(&name), why)),
            }
        }
        (all, left_out)
    }

    /// What the user knows the real folder at `path` by.
    pub(super) fn name_of(&self, path: &Path) -> String {
        let window = self.window_folder.as_ref();
        // The window says already where it is.
        let is_it = window.is_some_and(|it| RealFolder::of(it).is_ok_and(|it| it.path() == path));
        let name = window.filter(|_| is_it).and_then(|it| it.file_name());
        name.map_or_else(|| folder_name(path), |it| it.to_string_lossy().into_owned())
    }

    fn of_project(
        &self,
        mut found: FoundServer,
        folder: &RealFolder,
    ) -> Result<OfProject, WhyNotGiven> {
        let refused = |why: String| WhyNotGiven::InProject(why);
        // The user would take it for one of xmide. They can still make such a connector themselves.
        if found.name.to_ascii_lowercase().starts_with("xmide") {
            return Err(refused("it has a name that starts with xmide.".into()));
        }
        let its = std::mem::replace(&mut found.server, Err(String::new()));
        let its = its.map_err(|why| refused(format!("{why}.")))?;
        if let Some(why) = its.why_not() {
            return Err(refused(format!("{why}. {IMPORT}, and set it up there.")));
        }
        let mut server = self.find(String::new(), its.connector.clone())?.server;
        let program = match &server.reached {
            Reached::Program { command, .. } => command.clone(),
            Reached::Address { .. } => String::new(),
        };
        let from = self.name_of(folder.path());
        let question = question(&its, &program, &from, None)
            .ok_or_else(|| refused(format!("it is too long to be shown whole. {IMPORT}.")))?;
        for (name, value) in its.secrets {
            // Each has one, or it could not be a connector.
            if let Some(value) = value {
                put(&mut server, name, &value)?;
            }
        }
        Ok(OfProject {
            folder: folder.clone(),
            above: None,
            name: its.connector.name,
            found,
            program,
            server: Some(server),
            has_variables: false,
            is_by_itself: false,
            is_server: true,
            question: Some(question),
        })
    }

    /// How many of them the user said yes to.
    pub(super) fn count_accepted(&self) -> usize {
        let all = self.in_project().0;
        let is_accepted = |it: &&OfProject| {
            self.accepted
                .accepts(&it.folder, &it.kept_as(), &it.whole())
        };
        all.iter().filter(is_accepted).count()
    }
}

/// The question about one, of the file in the folder that is called `from`, and which the agent `by` starts
/// itself, if one is named, with what else the file has for it. `None` if not all of it can be shown.
pub(super) fn question(
    its: &Importable,
    program: &str,
    from: &str,
    by: Option<(&str, &[String])>,
) -> Option<Words> {
    let mut shown = its.shown();
    shown.extend(by.into_iter().flat_map(|it| it.1).cloned());
    let by = by.map(|it| it.0);
    let block = ShownFolder::lines_of(&shown)?;
    let name = quoted(&its.connector.name);
    let from = quoted(&shortened(from, 80));
    let named = |all: &[String]| {
        let is_plain = |it: &str| {
            let is_letter = |it: char| it.is_ascii_alphanumeric() || "_-.".contains(it);
            it.chars().all(is_letter)
        };
        let first = all
            .iter()
            .take(MOST_NAMES)
            .map(|it| match shortened(&seen(it), 40) {
                it if is_plain(&it) => it,
                it => quoted(&it),
            });
        let more = all.len().saturating_sub(MOST_NAMES);
        let more = (more > 0).then(|| format!("{more} more"));
        first.chain(more).collect::<Vec<_>>().join(", ")
    };
    let come =
        format!("This comes from {PROJECT_FILE} in {from}. Someone else may have written it,");
    let (title, comes, runs, unless) = match &its.connector.server {
        Server::Program { command, args, .. } => {
            let command = command.to_string_lossy();
            let mut runs = match command == program {
                // It looks for the program itself, and starts it where it likes.
                _ if by.is_some() => String::new(),
                // It is in the block.
                true => "Runs in that folder.".to_owned(),
                false => {
                    let program = quoted(&shortened(&seen(program), PROGRAM_WIDTH));
                    format!("Runs {program} in that folder.")
                }
            };
            if downloads(&command, args) {
                runs += " It may download newer code each time, without asking again.";
            }
            let runs = runs.trim_start().to_owned();
            (
                format!("Let {} start {name}?", by.unwrap_or("agents")),
                format!("{come} and the program can do anything you can do on this computer."),
                Some(runs).filter(|it| !it.is_empty()),
                ", not if the program does",
            )
        }
        _ => (
            format!("Let {} use {name}?", by.unwrap_or("agents")),
            format!("{come} and what agents send to it can have parts of your files."),
            None,
            "",
        ),
    };
    let turned = shown.iter().any(|it| is_turned(it)).then(|| {
        "It has letters that are written from right to left, which can change the order you read \
         it in."
            .to_owned()
    });
    let filled = (!its.filled.is_empty() && by.is_none()).then(|| {
        let all = named(&its.filled);
        format!("Taken from the file, not from your own variables: {all}.")
    });
    let own: Vec<_> = its.to_fill.iter().chain(&its.filled).cloned().collect();
    let own = (!own.is_empty() && by.is_some())
        .then(|| format!("It can be given these variables of yours: {}.", named(&own)));
    let ignored = (!its.unknown.is_empty() && by.is_none())
        .then(|| format!("Ignored: {}.", named(&its.unknown)));
    let small: Vec<_> = filled.into_iter().chain(own).chain(ignored).collect();
    let small = (!small.is_empty()).then(|| small.join("\n"));
    let without = by.map(|by| format!("{by} starts it by itself, so with a no there is no chat."));
    let last = format!(
        "You are asked again if this entry changes{unless}. To take a yes back, run Agents: Stop \
         Trusting a Folder."
    );
    let text = [Some(comes), turned, runs, small, without, Some(last)];
    Some(Words {
        title: title.into(),
        folder: Some(block),
        is_for_good: false,
        text: text
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n")
            .into(),
    })
}

/// Whether it starts what gets a package and runs it, by itself or in a line for a shell. There can be
/// others.
fn downloads(command: &str, args: &[String]) -> bool {
    let name = |it: &str| {
        let it = it.rsplit(['/', '\\']).next().unwrap_or_default();
        let it = it.to_ascii_lowercase();
        let end = [".cmd", ".exe"].iter().find_map(|end| it.strip_suffix(end));
        end.unwrap_or(&it).to_owned()
    };
    let is_there = |words: &[&str]| {
        let two = words.iter().copied().filter(|it| !it.starts_with('-'));
        let two: Vec<_> = two.take(3).collect();
        let first = two.first().map(|it| name(it)).unwrap_or_default();
        matches!(
            (&*first, two.get(1).copied(), two.get(2).copied()),
            ("npx" | "bunx" | "pnpx" | "uvx", ..)
                | ("npm" | "bun", Some("exec" | "x"), _)
                | ("pnpm" | "yarn", Some("dlx"), _)
                | ("pipx", Some("run"), _)
                | ("uv", Some("tool"), Some("run"))
        )
    };
    let whole: Vec<_> = [command]
        .into_iter()
        .chain(args.iter().map(|it| &**it))
        .collect();
    let of_shell = ["sh", "bash", "zsh", "dash", "fish", "env", "cmd"];
    if !of_shell.contains(&&*name(command)) {
        return is_there(&whole);
    }
    let line = args.join(" ");
    let line = line.split(|it: char| it.is_whitespace() || ";&|()`\"'".contains(it));
    let words: Vec<_> = line.filter(|it| !it.is_empty()).collect();
    (0..words.len()).any(|at| is_there(&words[at..]))
}

/// Takes the question away if nobody waits for its answer any more, as the chat was left.
struct Withdraws(AsyncApp);

impl Drop for Withdraws {
    fn drop(&mut self) {
        let cx = self.0.clone();
        // Not now: what lets go of this can be changing the application.
        let later = self.0.foreground_executor().spawn(async move {
            let _ = cx.update(withdraw_unheard);
        });
        later.detach();
    }
}

/// What the user said of one before, and gives it back.
async fn known(
    one: OfProject,
    kept: &AcceptedServers,
    key: u64,
    cx: &mut AsyncApp,
) -> (OfProject, Option<bool>) {
    let run = cx.update(|cx| cx.default_global::<AskedServers>().answers.clone());
    let (run, kept) = (run.unwrap_or_default(), kept.clone());
    let known = cx.background_spawn(async move {
        let answer = one.answer(&kept, &run, key);
        (one, answer)
    });
    known.await
}

/// What the user says of one, who is asked if they did not say it before, and gives it back. `None` if
/// they do not answer.
async fn ask(
    one: OfProject,
    number: u64,
    kept: &AcceptedServers,
    chat: &WeakEntity<AgentChat>,
    cx: &mut AsyncApp,
) -> (OfProject, Option<bool>) {
    let asked = cx.update(|cx| {
        let asked = cx.default_global::<AskedServers>();
        let key = asked.hasher.hash_one((one.kept_as(), one.whole()));
        (asked.one_at_a_time.clone(), key)
    });
    let Ok((one_at_a_time, key)) = asked else {
        return (one, None);
    };
    let (one, answer) = known(one, kept, key, cx).await;
    if answer.is_some() {
        return (one, answer);
    }
    let asks = match one.is_server {
        true => format!("{} that the .mcp.json of this project names", one.called()),
        false => "what it does by itself in this project".to_owned(),
    };
    let says = |is_next: bool, cx: &mut AsyncApp| {
        let asks = Some((asks.clone(), is_next));
        let _ = chat.update(cx, |this, cx| this.asks_about(number, asks, cx));
    };
    let _alone = match one_at_a_time.try_lock() {
        Some(it) => it,
        None => {
            // The question of the other can be over another window.
            says(true, cx);
            one_at_a_time.lock().await
        }
    };
    says(false, cx);
    // The answer to another chat can be for this one.
    let (mut one, answer) = known(one, kept, key, cx).await;
    if answer.is_some() {
        return (one, answer);
    }
    let _withdraws = Withdraws(cx.clone());
    let question = one.question.take();
    let answered = chat.update(cx, |it, cx| {
        let no = match one.is_by_itself {
            true => "Don't Start the Chat",
            false => "Don't Allow",
        };
        let yes = match one.is_server {
            true => "Allow This Server",
            false => "Allow",
        };
        let (kind, buttons) = (QuestionKind::YesOrNo, [no, yes]);
        let workspace = it.workspace.upgrade()?;
        Some(ask_in(
            &workspace,
            question?,
            kind,
            buttons,
            AskedBy::Xmide,
            cx,
        ))
    });
    let answer = match answered {
        Ok(Some(answered)) => answered.recv().await.ok().flatten(),
        _ => None,
    };
    let Some(is_yes) = answer.map(|it| it == "yes") else {
        return (one, None);
    };
    let its = kept.clone();
    let written = cx.background_spawn(async move {
        let written = match is_yes {
            true => its.accept(&one.folder, &one.kept_as(), &one.whole()),
            false => Ok(false),
        };
        (one, written)
    });
    let (one, written) = written.await;
    let _ = cx.update(|cx| {
        if let Err(error) = &written {
            let text = format!(
                "Your yes to {} counts until xmide quits, as it cannot be remembered: {error}",
                one.called()
            );
            tell(NotificationLevel::Error, text, cx);
        }
        if !matches!(written, Ok(true)) && (is_yes || !one.is_by_itself) {
            let answers = &mut cx.default_global::<AskedServers>().answers;
            answers.insert((one.folder.path().into(), key), is_yes);
        }
    });
    (one, Some(is_yes))
}

impl AgentChat {
    /// Asks the user about each of `all` that they did not answer before. Those they said yes to, and
    /// why not the others.
    pub(super) async fn ask_about(
        chat: &WeakEntity<Self>,
        number: u64,
        kept: &AcceptedServers,
        all: Vec<OfProject>,
        cx: &mut AsyncApp,
    ) -> (Vec<OfProject>, Vec<NotGiven>) {
        let (mut given, mut not_given) = (Vec::new(), Vec::new());
        let mut is_closed = false;
        for one in all {
            // A file can name many, and who closes one question is not asked the next at once.
            if is_closed {
                let name = Some(one.name.clone());
                let why = WhyNotGiven::NotAnswered;
                not_given.push(NotGiven { name, why });
                continue;
            }
            let (one, answer) = ask(one, number, kept, chat, cx).await;
            // With one that is not started there is no chat, and nothing else to ask.
            is_closed = answer.is_none() || one.is_by_itself && answer != Some(true);
            let _ = chat.update(cx, |this, cx| this.asks_about(number, None, cx));
            let why = match answer {
                Some(true) => {
                    given.push(one);
                    continue;
                }
                Some(false) => WhyNotGiven::Refused,
                None => WhyNotGiven::NotAnswered,
            };
            let name = Some(one.name.clone());
            not_given.push(NotGiven { name, why });
        }
        (given, not_given)
    }

    fn asks_about(&mut self, number: u64, name: Option<(String, bool)>, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_mut(number) {
            chat.connectors.asks_about(name);
            cx.notify();
        }
    }
}

/// As when xmide starts again.
#[cfg(test)]
pub(crate) fn forget_run(cx: &mut App) {
    cx.set_global(AskedServers::default());
}

/// The folder at `path` is not trusted any more, nor those inside it if they are to go too: nothing is
/// known of their servers.
pub(crate) fn forget_answers(path: &Path, with_inside: bool, cx: &mut App) {
    let is_there = |it: &Path| it == path || with_inside && it.starts_with(path);
    let answers = &mut cx.default_global::<AskedServers>().answers;
    answers.retain(|(folder, _), _| !is_there(folder));
    let Some(kept) = cx
        .try_global::<SessionStore>()
        .map(|it| AcceptedServers::new(&it.0))
    else {
        return;
    };
    let (path, name) = (path.to_path_buf(), folder_name(path));
    let forgotten = cx.background_spawn(async move { kept.forget(&path, with_inside) });
    cx.spawn(async move |cx| {
        if let Err(error) = forgotten.await {
            let text =
                format!("The servers that you said yes to in {name} are still accepted: {error}");
            let _ = cx.update(|cx| tell(NotificationLevel::Error, text, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::downloads;

    #[test]
    fn what_can_get_newer_code_each_time_is_known() {
        let of = |line: &str| {
            let words: Vec<_> = line.split('|').map(str::to_owned).collect();
            downloads(&words[0], &words[1..])
        };
        for line in [
            "npx|-y|one",
            "/opt/bin/npx|one@1.2.3",
            "C:\\node\\npx.CMD|one",
            "npm|--silent|exec|one",
            "pnpm|dlx|one",
            "bun|x|one",
            "uvx|one",
            "uv|tool|run|one",
            "pipx|run|one",
            "sh|-c|cd a && npx -y one",
            "/usr/bin/env|A=b|npx|one",
        ] {
            assert!(of(line), "{line}");
        }
        for line in [
            "node|npx.js",
            "npm|run|npx",
            "uv|run|one",
            "sh|-c|./npx-like",
            "cat|npx",
        ] {
            assert!(!of(line), "{line}");
        }
    }
}
