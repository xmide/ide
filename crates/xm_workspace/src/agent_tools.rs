//! The tools that xmide lends to the agents that work in a window's folder (decision-127): what
//! there is, and what each one does. How an agent asks for them is of `xm_agents`.
//!
//! Whoever starts a session gives it [`Workspace::agent_tool_sets`], and calls
//! [`Workspace::answer_agent_tools`] after it took in what the agent said.
//!
//! They come in sets ([`lent_sets`]), and the user switches each one on or off for each agent, in the
//! Agents tab (`agents_tab/tools.rs`). That is kept with what else they changed of the agent. One
//! that is off counts at once, also for a chat at work and its subagents. When it cannot be read
//! what the user said, nothing is lent.
//!
//! A set can have tools that do something ([`Acts`]). Of each use of one the user is asked first, in
//! the chat (`agent_chat/deeds.rs`). The set that runs something is in `agent_runs.rs`.
//!
//! The one of the editor has two tools: which files are open, and what is wrong in the files
//! (`agent_problems.rs`), which has to ask the disk first and is answered a moment later. An agent is
//! told of those of its session's folder, by
//! where they really are, which is what the user trusted (decision-123). Of others it is told
//! nothing, not even that there are any. A subagent can work in a folder of its own, which is what
//! the agent says of it and nobody trusted: it is told of that one if it is in the session's, as a
//! worktree there is, and of nothing if it is not. Their names are given, and not what is in them:
//! the agent can list the folder and read them itself, so one that is called `.env` is no
//! exception.

use std::path::{Component, Path, PathBuf};

use gpui::{App, AppContext, Context, EntityId, Global, Task};
use serde_json::{Map, Value, json};
use xm_agents::{Content, Session, Sessions, Tool, ToolRequest, ToolRequestId, ToolSet, ToolsDoor};
use xm_project::{AgentOptions, OwnFiles, RealFolder};

use crate::agent_deed::{Acts, Deed};
use crate::agent_problems::{
    Looked, PROBLEMS, look, name_in, problems_tool, room_of, that_fit, written,
};
use crate::agent_runs::{ChatId, ForAgent, RUNS, runs_set};
use crate::file_tab::OpenFile;
use crate::{AgentKey, Agents, SessionStore, Workspace};

/// The set of what the editor knows.
const EDITOR: &str = "xmide-editor";
const OPEN_FILES: &str = "open_files";

/// Why nothing is told of a folder, in words for the agent.
pub(crate) const OUTSIDE: &str = "You work outside the folder that the user opened this chat in, and \
    xmide tells nothing of the files there.";

/// How many letters the answer about the open files has at most: a model reads each.
const MOST_LETTERS: usize = 6000;

/// Where the programs arrive that some agents start for the tools. Without it those agents have
/// none.
pub(crate) struct ProgramsDoor(ToolsDoor);

impl Global for ProgramsDoor {}

/// Lends the tools also to agents that take them only from a program they start, which is
/// `program`: the path of this xmide, as it was started. Only the application says it, as a test is
/// another program. Does nothing on a system where that cannot be done.
pub fn lend_tools_by_program(program: &Path, cx: &mut App) {
    if let Some(door) = ToolsDoor::new(program) {
        let its = door.clone();
        // Quitting drops nothing.
        cx.on_app_quit(move |_| {
            its.close();
            async {}
        })
        .detach();
        cx.set_global(ProgramsDoor(door));
    }
}

/// Lets an agent that was just started reach the tools so, if it is one of those.
pub(crate) fn show_the_door(sessions: &mut Sessions, cx: &App) {
    if let Some(door) = cx.try_global::<ProgramsDoor>() {
        sessions.reach_tools_by(door.0.clone());
    }
}

/// A set of tools, as the user is told of it.
pub(crate) struct LentSet {
    pub set: ToolSet,
    /// What it is called for the user. Its own name is what a chat shows, and an agent's rules have.
    pub title: &'static str,
    /// What an agent can do with it, in a sentence.
    pub what: &'static str,
    /// Whether an agent has it until the user says something else.
    pub starts_on: bool,
    /// How its tools do something, if they do.
    pub acts: Option<Acts>,
}

impl LentSet {
    pub fn is_on(&self, options: &AgentOptions) -> bool {
        let said = options.tools.get(&self.set.name);
        said.copied().unwrap_or(self.starts_on)
    }

    pub fn switch(&self, on: bool, options: &mut AgentOptions) {
        match on == self.starts_on {
            true => options.tools.remove(&self.set.name),
            false => options.tools.insert(self.set.name.clone(), on),
        };
    }
}

/// All that xmide can lend.
pub(crate) fn lent_sets() -> Vec<LentSet> {
    let open_files = Tool {
        name: OPEN_FILES.into(),
        title: "Open files".into(),
        description: "Lists the files of the folder you work in that the user has open in the \
            editor, as JSON: {\"files\": [{\"path\", \"active\", \"unsaved\"}], \"left_out\": \
            {\"files\", \"unsaved\"}}. Paths start at the folder you work in. `active` is the one \
            the user is looking at, which is the first; the others that are `unsaved` come next. \
            Of a file that is `unsaved`, also the first, the user sees changes that the file on \
            disk does not have: do not write to it without asking them. `left_out` is how many \
            more are open and were not listed, and how many of those are not saved."
            .into(),
        input: json!({"type": "object", "additionalProperties": false}),
        only_reads: true,
    };
    let editor = LentSet {
        set: ToolSet {
            name: EDITOR.into(),
            tools: vec![open_files, problems_tool()],
        },
        title: "The editor",
        what: "The agent can see which files of its folder you have open, which one you look at and \
            which have changes that are not saved, and the errors and warnings in that folder, whose \
            words can have parts of the code, also of what is not saved.",
        starts_on: true,
        acts: None,
    };
    let sets = vec![editor, runs_set()];
    #[cfg(test)]
    let sets = crate::agent_deed::tests::with_those_of_a_test(sets);
    sets
}

const GONE: &str = "xmide does not have this tool any more.";

/// How `tool` does what it does, if the user is to be asked before.
fn acts_of(set: &str, tool: &str) -> Option<Acts> {
    let mut sets = lent_sets().into_iter();
    let acts = sets.find(|it| it.set.name == set)?.acts;
    acts.filter(|it| it.tools.contains(&tool))
}

/// Whether an agent is lent the set `name` now, or why not, in words for the agent: it is not to try
/// again each time, nor to get at the same in another way.
fn is_lent(name: &str, key: &AgentKey, cx: &mut App) -> Result<(), &'static str> {
    let options = Agents::global(cx).read(cx).options(key);
    let Some(Ok(options)) = options else {
        return Err(
            "xmide cannot read whether the user lets you use these tools, so you cannot use them \
             now. Tell the user once: the page of the agent in the Agents screen of xmide says why. \
             Do not try them again until the user says that it is mended. Go on without them, and \
             do not look for a way around.",
        );
    };
    let sets = lent_sets();
    match sets.iter().find(|it| it.set.name == name) {
        Some(set) if set.is_on(options) => Ok(()),
        Some(_) => Err(
            "The user switched these tools off. Do not try them again until the user says that they \
             are on. Go on without them, and do not look for a way around.",
        ),
        None => Err("xmide does not have this tool any more."),
    }
}

/// What an agent asked and is answered once this is known: see [`Workspace::answer_agent_later`].
pub(crate) struct AskedLater {
    pub id: ToolRequestId,
    pub known: Task<Known>,
}

pub(crate) enum Known {
    /// Which files the problems are of.
    Problems(Result<Looked, String>),
    /// Where the folders that it is about really are.
    Folders(ToolRequest, Vec<(PathBuf, Option<PathBuf>)>),
    /// The run that this is about has ended, or was waited for long enough.
    Run(ToolRequest),
}

impl Workspace {
    /// What an agent that works in the folder of a window is lent, if its session starts or is
    /// opened again now.
    pub fn agent_tool_sets(key: &AgentKey, cx: &mut App) -> Vec<ToolSet> {
        // They are servers too, and there are agents that refuse a chat for one.
        if Agents::global(cx).read(cx).takes_no_connectors(key) {
            return Vec::new();
        }
        let sets = lent_sets().into_iter().map(|it| it.set);
        sets.filter(|it| is_lent(&it.name, key, cx).is_ok())
            .collect()
    }

    /// Answers what the agent `key` asked of those tools in `sessions`, from what is in memory. Gives
    /// back what is waited for first, and what the user is asked.
    #[must_use]
    pub(crate) fn answer_agent_tools(
        &mut self,
        key: &AgentKey,
        sessions: &mut Sessions,
        chat: ChatId,
        cx: &mut App,
    ) -> (Vec<AskedLater>, Vec<(ToolRequest, Deed)>) {
        let (mut later, mut deeds) = (Vec::new(), Vec::new());
        for asked in sessions.take_tool_requests() {
            if let Some(acts) = acts_of(&asked.set, &asked.tool) {
                let folders = (acts.folders)(self, &asked, cx);
                if !folders.is_empty() {
                    let id = asked.id;
                    let known = cx.background_spawn(async move {
                        let real = |it: PathBuf| {
                            let real = RealFolder::of(&it).map(|it| it.path().to_owned());
                            (it, real.ok())
                        };
                        Known::Folders(asked, folders.into_iter().map(real).collect())
                    });
                    later.push(AskedLater { id, known });
                    continue;
                }
                match self.plan_deed(key, sessions, &asked, cx) {
                    Ok(deed) => deeds.push((asked, deed)),
                    Err(why) => drop(sessions.answer_tool(asked.id, Err(why))),
                }
                continue;
            }
            let trusted = sessions.get(asked.lent_to).map(Session::folder);
            let is_lent = is_lent(&asked.set, key, cx);
            let answer = match (&*asked.set, &*asked.tool, trusted) {
                _ if let Err(why) = is_lent => Err(why.to_owned()),
                (EDITOR, OPEN_FILES, Some(trusted)) if is_in(trusted, &asked.folder) => {
                    Ok(self.open_files_in(&asked.folder, cx))
                }
                (EDITOR, OPEN_FILES, Some(_)) => Err(OUTSIDE.to_owned()),
                (EDITOR, PROBLEMS, Some(trusted)) => {
                    match self.look_for_problems(trusted, &asked.folder, &asked.arguments, cx) {
                        Ok(looked) => {
                            let known =
                                cx.background_spawn(async { Known::Problems(looked.await) });
                            later.push(AskedLater {
                                id: asked.id,
                                known,
                            });
                            continue;
                        }
                        Err(why) => Err(why.to_owned()),
                    }
                }
                (RUNS, _, Some(trusted)) if is_in(trusted, &asked.folder) => {
                    match self.answer_about_runs(&asked, chat, cx) {
                        Ok(Err(known)) => {
                            later.push(AskedLater {
                                id: asked.id,
                                known,
                            });
                            continue;
                        }
                        Ok(Ok(text)) => Ok(text),
                        Err(why) => Err(why),
                    }
                }
                (RUNS, _, Some(_)) => Err(OUTSIDE.to_owned()),
                _ => Err("xmide does not have this tool any more.".to_owned()),
            };
            let answer = answer.map(|text| vec![Content::Text(text)]);
            sessions.answer_tool(asked.id, answer);
        }
        (later, deeds)
    }

    /// What a tool would do now for the agent `key` if the user says yes. Nothing is done here.
    ///
    /// # Errors
    /// Why it may not or cannot be done, in words for the agent.
    pub(crate) fn plan_deed(
        &mut self,
        key: &AgentKey,
        sessions: &Sessions,
        asked: &ToolRequest,
        cx: &mut App,
    ) -> Result<Deed, String> {
        is_lent(&asked.set, key, cx)?;
        let trusted = sessions.get(asked.lent_to).map(Session::folder);
        if !trusted.is_some_and(|it| is_in(it, &asked.folder)) {
            return Err(OUTSIDE.into());
        }
        let acts = acts_of(&asked.set, &asked.tool).ok_or(GONE)?;
        Deed::new(asked, (acts.plan)(self, asked, cx)?)
    }

    /// Does what the user said yes to for the agent `key`, and says what came out.
    pub(crate) fn do_deed(
        &mut self,
        key: &AgentKey,
        deed: &Deed,
        agent: &ForAgent,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        let acts = acts_of(&deed.set, &deed.tool).ok_or(GONE);
        // It can be switched off since the yes.
        match is_lent(&deed.set, key, cx).and(acts) {
            Ok(acts) => (acts.act)(self, deed, agent, cx),
            Err(why) => Task::ready(Err(why.into())),
        }
    }

    pub(crate) fn look_for_problems(
        &self,
        trusted: &Path,
        folder: &Path,
        arguments: &Map<String, Value>,
        cx: &App,
    ) -> Result<Task<Result<Looked, String>>, &'static str> {
        if self.machine().is_some() {
            return Err(
                "The folder that is open in xmide is on another machine than you, so xmide \
                knows nothing of the problems in your files.",
            );
        }
        let path = match arguments.get("path") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(path)) => path.clone(),
            Some(_) => return Err("The argument \"path\" is not a text."),
        };
        let (trusted, folder) = (trusted.to_owned(), folder.to_owned());
        let files = self.files_with_problems();
        let sessions = SessionStore::folder(cx);
        Ok(cx.background_spawn(async move {
            // The words of a problem can have a part of the text.
            let own = OwnFiles::new(sessions.as_deref());
            let files = files.into_iter().filter(|it| !own.has(it)).collect();
            let looked = look(&trusted, &folder, &path, files)?;
            match own.has(&folder.join(&path)) {
                true => Err("That is of xmide itself, which tells nothing of its files.".into()),
                false => Ok(looked),
            }
        }))
    }

    /// Answers the agent `key` once this is `known`, or gives back what the user is asked. They may
    /// have switched the tools off meanwhile.
    pub(crate) fn answer_agent_later(
        &mut self,
        key: &AgentKey,
        sessions: &mut Sessions,
        chat: ChatId,
        (id, known): (ToolRequestId, Known),
        cx: &mut App,
    ) -> Option<(ToolRequest, Deed)> {
        let mut lent = |set| is_lent(set, key, cx).map_err(str::to_owned);
        let answer = match known {
            Known::Problems(looked) => {
                let looked = lent(EDITOR).and(looked);
                looked.map(|it| self.problems_in(&it, cx))
            }
            Known::Folders(asked, folders) => {
                self.real_folders.extend(folders);
                match self.plan_deed(key, sessions, &asked, cx) {
                    Ok(deed) => return Some((asked, deed)),
                    Err(why) => Err(why),
                }
            }
            Known::Run(asked) => lent(RUNS).and_then(|()| self.output_for(&asked, chat, cx)),
        };
        sessions.answer_tool(id, answer.map(|text| vec![Content::Text(text)]));
        None
    }

    /// The open files that are in `folder`, a real path, as the tool gives them.
    fn open_files_in(&mut self, folder: &Path, cx: &App) -> String {
        self.forget_closed_tabs(cx);
        let active = self.area.pane.read(cx).active_id();
        // The paths of another machine are not of this one, where the agent is.
        let files = self.open_files.iter().filter(|_| self.machine().is_none());
        let files = files.filter_map(|file| {
            let is_active = active.is_some_and(|it| file.views.contains(&it));
            let is_unsaved = self.is_unsaved(file, cx);
            Some((self.place_in(folder, file)?, is_active, is_unsaved))
        });
        let mut files: Vec<_> = files.collect();
        // Those to know of, if not all are told.
        files.sort_by_key(|(_, is_active, is_unsaved)| (!is_active, !is_unsaved));
        let answer = |listed: Vec<Value>| {
            let is_unsaved = |it: &&Value| it["unsaved"] == true;
            let unsaved = files.iter().filter(|it| it.2).count();
            json!({"left_out": {"files": files.len() - listed.len(),
                "unsaved": unsaved - listed.iter().filter(is_unsaved).count()}, "files": listed})
        };
        let told = files.iter().filter_map(|(path, is_active, is_unsaved)| {
            let path = name_in(folder, path)?;
            Some(json!({"path": path, "active": is_active, "unsaved": is_unsaved}))
        });
        let room = MOST_LETTERS.saturating_sub(room_of(&answer(Vec::new())));
        written(&answer(that_fit(told, room)))
    }

    /// Whether `file` has changes in the editor that the disk does not have.
    pub(crate) fn is_unsaved(&self, file: &OpenFile, cx: &App) -> bool {
        let is_unsaved = |view: &EntityId| {
            let document = self.view_document(*view, cx);
            let data = self.editor_data.get(view);
            document.is_some_and(|it| it.read(cx).is_modified())
                || data.is_some_and(|it| it.read(cx).is_modified())
        };
        file.views.iter().any(is_unsaved)
    }

    /// Where `file` really is, if that is in `folder`: a link in the folder can lead out of it.
    pub(crate) fn place_in(&self, folder: &Path, file: &OpenFile) -> Option<PathBuf> {
        let path = self.real_path(&file.path).unwrap_or(&file.path);
        // One that is not there any more is only what it is called.
        is_in(folder, path).then(|| path.to_owned())
    }
}

/// Whether `path` is `folder` or in it, as it is written.
pub(crate) fn is_in(folder: &Path, path: &Path) -> bool {
    path.starts_with(folder) && path.components().all(|it| it != Component::ParentDir)
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_agents::{AgentEvent, AgentSpec};
    use xm_project::LocalFiles;

    use super::*;
    use crate::agent_deed::tests::{of_test, step};
    use crate::agents::tests::{agent as declared, key};
    use crate::tests::{TestFolder, fake_agent, open_workspace};
    use xm_agents::{Installed, InstalledAgent};

    /// An agent of which nothing was changed.
    fn agent(cx: &mut VisualTestContext) -> AgentKey {
        cx.update(|_, cx| {
            Agents::global(cx).update(cx, |it, cx| {
                let found = InstalledAgent {
                    command: Installed::NotFound,
                    adapter: None,
                };
                it.pretend(declared("acme", "one"), found, "", cx);
            });
        });
        key("acme", "one")
    }

    /// What was read of its changes.
    fn set_options(options: Result<AgentOptions, String>, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            let key = key("acme", "one");
            Agents::global(cx).update(cx, |it, _| it.pretend_options(&key, options));
        });
    }

    fn switched(on: bool) -> AgentOptions {
        AgentOptions {
            tools: [(EDITOR.into(), on)].into(),
            ..AgentOptions::default()
        }
    }

    #[gpui::test]
    fn an_agent_is_lent_the_sets_that_are_on(cx: &mut TestAppContext) {
        let (_, cx) = open_workspace(cx);
        let names = |cx: &mut VisualTestContext| -> Vec<String> {
            let sets = cx.update(|_, cx| Workspace::agent_tool_sets(&key("acme", "one"), cx));
            sets.into_iter().map(|it| it.name).collect()
        };
        assert!(names(cx).is_empty(), "nothing is known of it");
        agent(cx);
        assert_eq!(names(cx), [EDITOR]);
        set_options(Ok(switched(false)), cx);
        assert!(names(cx).is_empty());
        // It is not offered for that where it is not installed.
        cx.update(|_, cx| {
            let agents = Agents::global(cx).read(cx);
            assert!(!agents.is_of_the_user(&declared("acme", "one")));
        });
        set_options(Err("broken".into()), cx);
        assert!(names(cx).is_empty());
    }

    #[test]
    fn only_what_is_not_as_at_first_is_kept() {
        for starts_on in [true, false] {
            let set = LentSet {
                starts_on,
                ..lent_sets().remove(0)
            };
            let mut options = AgentOptions::default();
            assert_eq!(set.is_on(&options), starts_on);
            set.switch(!starts_on, &mut options);
            assert_eq!(set.is_on(&options), !starts_on);
            assert_eq!(options.tools, [(EDITOR.into(), !starts_on)].into());
            set.switch(starts_on, &mut options);
            assert_eq!(options, AgentOptions::default());
        }
    }

    fn open(workspace: &Entity<Workspace>, path: &Path, cx: &mut VisualTestContext) {
        workspace.update_in(cx, |it, window, cx| it.open_file(path, window, cx));
        cx.run_until_parked();
    }

    fn listed(workspace: &Entity<Workspace>, folder: &Path, cx: &mut VisualTestContext) -> Value {
        let text = workspace.update(cx, |it, cx| it.open_files_in(folder, cx));
        serde_json::from_str(&text).unwrap()
    }

    fn file(path: &str, active: bool, unsaved: bool) -> Value {
        json!({"path": path, "active": active, "unsaved": unsaved})
    }

    fn told(files: &[Value]) -> Value {
        json!({"files": files, "left_out": {"files": 0, "unsaved": 0}})
    }

    #[gpui::test]
    fn the_open_files_of_the_folder_are_told_and_no_others(cx: &mut TestAppContext) {
        let files = [
            "app/a.txt",
            "app/.env",
            "app/closed.txt",
            "apple/b.txt",
            "lib/c.txt",
        ];
        let root = TestFolder::new("agent-tools", &files);
        let root = root.0.canonicalize().unwrap();
        let [app, apple, lib] = ["app", "apple", "lib"].map(|it| root.join(it));
        std::os::unix::fs::symlink(lib.join("c.txt"), app.join("out.txt")).unwrap();
        std::os::unix::fs::symlink(app.join("a.txt"), lib.join("in.txt")).unwrap();
        let (workspace, cx) = open_workspace(cx);
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(&app, window, cx).unwrap();
            it.add_folder(lib.clone(), window, cx).unwrap();
        });
        // An untitled tab is of no file.
        let nothing = told(&[]);
        assert_eq!(listed(&workspace, &app, cx), nothing);

        open(&workspace, &app.join("closed.txt"), cx);
        cx.simulate_keystrokes("cmd-w");
        assert_eq!(listed(&workspace, &app, cx), nothing);
        // One that is not there has a tab too, and is where its path leads.
        open(&workspace, &app.join("../lib/gone.txt"), cx);
        assert_eq!(listed(&workspace, &app, cx), nothing);
        // Under another name it is where it really is.
        open(&workspace, &lib.join("in.txt"), cx);
        cx.simulate_input("typed");
        open(&workspace, &app.join(".env"), cx);
        let a = file("a.txt", false, true);
        let env = |active| file(".env", active, false);
        // The one that is looked at comes first.
        let expected = told(&[env(true), a.clone()]);
        assert_eq!(listed(&workspace, &app, cx), expected);
        for path in [app.join("out.txt"), apple.join("b.txt")] {
            open(&workspace, &path, cx);
            let expected = told(&[a.clone(), env(false)]);
            assert_eq!(listed(&workspace, &app, cx), expected);
        }
        let its = told(&[file("c.txt", false, false)]);
        assert_eq!(listed(&workspace, &lib, cx), its);
    }

    /// What is told, as it is written.
    fn text(workspace: &Entity<Workspace>, folder: &Path, cx: &mut VisualTestContext) -> String {
        workspace.update(cx, |it, cx| it.open_files_in(folder, cx))
    }

    #[gpui::test]
    fn a_great_many_files_are_not_all_told(cx: &mut TestAppContext) {
        const COUNT: usize = 160;
        let names: Vec<_> = (0..COUNT).map(|it| format!("in/{it:03}.txt")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let folder = TestFolder::new("agent-tools-many", &names);
        let folder = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        for name in names {
            open(&workspace, &folder.join(name), cx);
            // Among those that have no room without it.
            if name == "in/150.txt" {
                cx.simulate_input("typed");
            }
        }
        let text = text(&workspace, &folder, cx);
        assert!(text.len() <= MOST_LETTERS && text.len() > MOST_LETTERS - 100);
        let listed = listed(&workspace, &folder, cx);
        let first = [
            file("in/159.txt", true, false),
            file("in/150.txt", false, true),
        ];
        assert_eq!(listed["files"].as_array().unwrap()[..2], first);
        let count = listed["files"].as_array().unwrap().len();
        assert_eq!(
            listed["left_out"],
            json!({"files": COUNT - count, "unsaved": 0})
        );
    }

    /// Each letter of these takes six when it is written.
    #[gpui::test]
    fn what_is_not_seen_in_a_name_is_a_number_and_a_long_one_is_counted(cx: &mut TestAppContext) {
        let long = ["\u{202e}".repeat(60), "\u{202e}".repeat(60)].join("/");
        let long = format!("{long}/{}.txt", "\u{202e}".repeat(60));
        let turned = "a\u{202e}b\n\".txt";
        let folder = TestFolder::new("agent-tools-hidden", &[turned, &long]);
        let folder = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        open(&workspace, &folder.join(turned), cx);
        let written = text(&workspace, &folder, cx);
        assert!(
            written.contains(r#""path":"a\u202eb\n\".txt""#),
            "{written}"
        );
        assert_eq!(
            listed(&workspace, &folder, cx),
            told(&[file(turned, true, false)])
        );
        open(&workspace, &folder.join(&long), cx);
        cx.simulate_input("typed");
        let expected = json!({"files": [file(turned, false, false)],
            "left_out": {"files": 1, "unsaved": 1}});
        assert_eq!(listed(&workspace, &folder, cx), expected);
        // The other tool finds it by that name.
        let arguments = json!({"path": turned});
        let looking = workspace.read_with(cx, |it, cx| {
            it.look_for_problems(&folder, &folder, arguments.as_object().unwrap(), cx)
        });
        assert!(cx.executor().block_test(looking.unwrap()).is_ok());
    }

    /// The paths of the other machine can be there on this one.
    #[gpui::test]
    fn the_files_of_another_machine_are_not_told(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-tools-there", &["a.txt"]);
        let folder = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let opened = workspace.update_in(cx, |it, window, cx| {
            it.open_remote_folder(Arc::new(LocalFiles), "ana@build", &folder, window, cx)
        });
        cx.run_until_parked();
        cx.executor().block_test(opened).unwrap().unwrap();
        open(&workspace, &folder.join("a.txt"), cx);
        workspace.read_with(cx, |it, _| assert_eq!(it.open_files.len(), 1));
        assert_eq!(listed(&workspace, &folder, cx), told(&[]));
    }

    /// Answers what was asked, also what the disk is asked for first.
    fn answer_all(
        workspace: &Entity<Workspace>,
        key: &AgentKey,
        sessions: &mut Sessions,
        cx: &mut VisualTestContext,
    ) {
        let chat = (workspace.entity_id(), 1);
        let (later, _) =
            workspace.update(cx, |it, cx| it.answer_agent_tools(key, sessions, chat, cx));
        for asked in later {
            let known = cx.executor().block_test(asked.known);
            workspace.update(cx, |it, cx| {
                it.answer_agent_later(key, sessions, chat, (asked.id, known), cx);
            });
        }
    }

    #[gpui::test]
    fn the_problems_are_not_looked_for_on_another_machine_nor_by_what_is_no_path(
        cx: &mut TestAppContext,
    ) {
        let folder = TestFolder::new("agent-tools-elsewhere", &["a.txt"]);
        let folder = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        let why = |arguments: Value, cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| {
                let arguments = arguments.as_object().unwrap();
                it.look_for_problems(&folder, &folder, arguments, cx).err()
            })
        };
        for right in [json!({}), json!({"path": null}), json!({"path": "a.txt"})] {
            assert_eq!(why(right, cx), None);
        }
        assert!(why(json!({"path": 3}), cx).unwrap().contains("not a text"));
        let opened = workspace.update_in(cx, |it, window, cx| {
            it.open_remote_folder(Arc::new(LocalFiles), "ana@build", &folder, window, cx)
        });
        cx.run_until_parked();
        cx.executor().block_test(opened).unwrap().unwrap();
        assert!(why(json!({}), cx).unwrap().contains("another machine"));
    }

    /// From the agent to the window and back.
    #[gpui::test]
    fn an_agent_asks_which_files_are_open(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-tools-asked", &["a.txt"]);
        let folder = folder.0.canonicalize().unwrap();
        let (workspace, cx) = open_workspace(cx);
        open(&workspace, &folder.join("a.txt"), cx);
        let program = fake_agent();
        let spec = AgentSpec {
            program: program.to_str().unwrap().into(),
            args: vec!["--tools".into()],
            cwd: folder.clone(),
            ..AgentSpec::default()
        };
        let (sender, news) = channel();
        let mut sessions = Sessions::start(&spec, move |news| drop(sender.send(news))).unwrap();
        let key = agent(cx);
        let sets = cx.update(|_, cx| Workspace::agent_tool_sets(&key, cx));
        sessions.create_with_tools(&folder, sets);
        // What the agent is answered to its request with this number.
        let mut answer = |sessions: &mut Sessions, id: &str| loop {
            let news = news.recv_timeout(Duration::from_secs(20)).unwrap();
            let event = sessions.receive(news);
            answer_all(&workspace, &key, sessions, cx);
            if let Some(AgentEvent::Notification { params, .. }) = event
                && params["id"] == id
            {
                return params["result"]["result"].clone();
            }
        };
        // It asks for the tools of each server when the session is made.
        let list = answer(&mut sessions, "ask-1");
        assert_eq!(list["tools"][0]["name"], OPEN_FILES);
        assert_eq!(list["tools"][1]["name"], PROBLEMS);
        let server = format!("{EDITOR}:1");
        let tools = [
            (OPEN_FILES, "ask-2"),
            ("no_such_tool", "ask-3"),
            (PROBLEMS, "ask-4"),
        ];
        for (tool, id) in tools {
            let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}});
            let used = json!({"serverId": server, "requestId": id, "method": "tools/call",
                "params": {"name": tool, "arguments": {}, "_meta": meta}});
            let asked = json!({"method": "mcp/message", "params": used});
            sessions.agent().request("_ask", asked, |_| {});
            let result = answer(&mut sessions, id);
            if tool == OPEN_FILES {
                let text = result["content"][0]["text"].as_str().unwrap();
                let expected = told(&[file("a.txt", true, false)]);
                assert_eq!(serde_json::from_str::<Value>(text).unwrap(), expected);
            } else if tool == PROBLEMS {
                let text = result["content"][0]["text"].as_str().unwrap();
                assert!(text.contains("No language server looks at it"), "{text}");
            } else {
                assert!(result.is_null(), "it is refused: {result}");
            }
        }
        sessions.agent().end();
    }

    #[gpui::test]
    fn the_door_for_programs_goes_when_the_application_quits(cx: &mut TestAppContext) {
        let folder = TestFolder::new("agent-tools-quit", &["a.txt"]);
        let folder = folder.0.canonicalize().unwrap();
        cx.update(|cx| lend_tools_by_program(fake_agent(), cx));
        let spec = AgentSpec {
            program: fake_agent().to_str().unwrap().into(),
            args: vec!["--programs".into()],
            cwd: folder.clone(),
            ..AgentSpec::default()
        };
        let (sender, news) = channel();
        let mut sessions = Sessions::start(&spec, move |news| drop(sender.send(news))).unwrap();
        cx.update(|cx| show_the_door(&mut sessions, cx));
        let sets = lent_sets().into_iter().map(|it| it.set).collect::<Vec<_>>();
        let session = sessions.create_with_tools(&folder, sets);
        while sessions.get(session).unwrap().state() == xm_agents::SessionState::Starting {
            sessions.receive(news.recv_timeout(Duration::from_secs(20)).unwrap());
        }
        let (sender, answer) = channel();
        let answered = move |it| drop(sender.send(it));
        sessions.agent().request("_sessions", Value::Null, answered);
        let its = answer
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
            .unwrap();
        let socket = its[0]["mcpServers"][0]["env"][0]["value"].as_str().unwrap();
        assert!(Path::new(socket).exists());
        cx.quit();
        assert!(!Path::new(socket).exists());
        sessions.agent().end();
    }

    /// A subagent is told of its own folder, if that is in the one that the user trusted.
    #[gpui::test]
    fn a_subagent_is_told_of_its_own_folder_in_that_of_the_chat(cx: &mut TestAppContext) {
        let files = ["app/a.txt", "app/trees/one/b.txt", "secret/c.txt"];
        let root = TestFolder::new("agent-tools-subagent", &files);
        let root = root.0.canonicalize().unwrap();
        let [app, tree] = ["app", "app/trees/one"].map(|it| root.join(it));
        std::os::unix::fs::symlink(root.join("secret"), app.join("link")).unwrap();
        let (workspace, cx) = open_workspace(cx);
        for name in files {
            open(&workspace, &root.join(name), cx);
        }
        let program = fake_agent();
        let spec = AgentSpec {
            program: program.to_str().unwrap().into(),
            args: vec!["--tools".into()],
            cwd: app.clone(),
            subagents: true,
            ..AgentSpec::default()
        };
        let (sender, news) = channel();
        let mut sessions = Sessions::start(&spec, move |news| drop(sender.send(news))).unwrap();
        let its = agent(cx);
        let sets = cx.update(|_, cx| Workspace::agent_tool_sets(&its, cx));
        let key = sessions.create_with_tools(&app, sets);
        let answer = |sessions: &mut Sessions, id: &str, cx: &mut VisualTestContext| loop {
            let news = news.recv_timeout(Duration::from_secs(20)).unwrap();
            let event = sessions.receive(news);
            answer_all(&workspace, &its, sessions, cx);
            if let Some(AgentEvent::Notification { params, .. }) = event
                && params["id"] == id
            {
                return params["result"]["result"].clone();
            }
        };
        answer(&mut sessions, "ask-1", cx);
        while sessions.get(key).unwrap().state() == xm_agents::SessionState::Starting {
            // What it answers to this comes after that the session is made.
            let asked = json!({"method": "mcp/message", "params": {}, "id": "made"});
            sessions.agent().request("_ask", asked, |_| {});
            answer(&mut sessions, "made", cx);
        }
        // From the folder that it works in.
        let a_and_b = json!(["a.txt", "trees/one/b.txt"]);
        let folders = [
            (tree.clone(), json!(["b.txt"])),
            (app.clone(), a_and_b),
            (root.clone(), Value::Null),
            (root.join("secret"), Value::Null),
            (app.join("../secret"), Value::Null),
            // A name that starts as the other, and a link that leads out.
            (root.join("app-two"), Value::Null),
            (app.join("link"), json!([])),
        ];
        // In the folder of the chat, once they are switched off and once that is not known.
        let no = |it: &str| Some(it.to_owned());
        let refused = [
            (Ok(switched(false)), no("switched these tools off")),
            (Err("broken".into()), no("cannot read whether")),
            (Ok(switched(true)), None),
        ];
        let refused = refused.map(|(options, why)| (tree.clone(), json!(["b.txt"]), options, why));
        let folders =
            folders.map(|(folder, expected)| (folder, expected, Ok(switched(true)), None));
        let folders = folders.into_iter().chain(refused);
        for (at, (folder, expected, options, refused)) in folders.enumerate() {
            set_options(options, cx);
            // The problems there, or why not.
            let files = workspace.read_with(cx, |it, _| it.files_with_problems());
            let looked = look(&app, &folder, "", files);
            let is_outside = !folder.canonicalize().is_ok_and(|it| it.starts_with(&app));
            assert_eq!(
                looked.is_err_and(|it| it == OUTSIDE),
                is_outside,
                "{folder:?}"
            );
            // What would be done there, or why not.
            let asked = ToolRequest {
                id: ToolRequestId::default(),
                session: key,
                folder: folder.clone(),
                lent_to: key,
                set: "test".into(),
                tool: "act".into(),
                arguments: Map::new(),
            };
            of_test(|it| it.plan = Some(Ok(vec![step("Server", "serve")])));
            let plan = workspace.update(cx, |it, cx| it.plan_deed(&its, &sessions, &asked, cx));
            of_test(|it| it.plan = None);
            let why = plan.err().unwrap_or_default();
            match &refused {
                Some(it) if it.contains("cannot read") => assert!(why.contains(it), "{why}"),
                // A link is followed later: `agent_chat/deeds.rs`.
                _ if folder.ends_with("link") => assert_eq!(why, ""),
                _ => assert_eq!(why, if is_outside { OUTSIDE } else { "" }, "{folder:?}"),
            }
            let expected = if refused.is_some() {
                Value::Null
            } else {
                expected
            };
            let child = json!({"sessionUpdate": "subagent_update", "sessionId": "b",
                "cwd": folder});
            let said = json!({"method": "session/update",
                "params": {"sessionId": "fake-1", "update": child}});
            sessions.agent().request("_tell", said, |_| {});
            let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}});
            let id = format!("ask-{}", at + 2);
            let used = json!({"serverId": format!("{EDITOR}:1"), "requestId": id,
                "sessionId": "b", "method": "tools/call",
                "params": {"name": OPEN_FILES, "arguments": {}, "_meta": meta}});
            let asked = json!({"method": "mcp/message", "params": used});
            sessions.agent().request("_ask", asked, |_| {});
            let result = answer(&mut sessions, &id, cx);
            assert_eq!(
                result["isError"],
                expected.is_null(),
                "{folder:?}: {result}"
            );
            let text = result["content"][0]["text"].as_str().unwrap();
            assert!(refused.is_none_or(|why| text.contains(&why)), "{text}");
            if !expected.is_null() {
                let told: Value = serde_json::from_str(text).unwrap();
                let files = told["files"].as_array().unwrap().iter();
                let mut paths: Vec<_> = files.map(|it| it["path"].clone()).collect();
                paths.sort_by_key(ToString::to_string);
                assert_eq!(json!(paths), expected);
            }
        }
        // They are switched off while the disk is asked.
        set_options(Ok(switched(true)), cx);
        let child = json!({"sessionUpdate": "subagent_update", "sessionId": "b", "cwd": tree});
        let said = json!({"method": "session/update",
            "params": {"sessionId": "fake-1", "update": child}});
        sessions.agent().request("_tell", said, |_| {});
        let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {}});
        let used = json!({"serverId": format!("{EDITOR}:1"), "requestId": "off",
            "sessionId": "b", "method": "tools/call",
            "params": {"name": PROBLEMS, "arguments": {}, "_meta": meta}});
        let asked = json!({"method": "mcp/message", "params": used, "id": "off"});
        sessions.agent().request("_ask", asked, |_| {});
        let chat = (workspace.entity_id(), 1);
        let later = loop {
            sessions.receive(news.recv_timeout(Duration::from_secs(20)).unwrap());
            let ask = |it: &mut Workspace, cx: &mut Context<Workspace>| {
                it.answer_agent_tools(&its, &mut sessions, chat, cx).0.pop()
            };
            if let Some(asked) = workspace.update(cx, ask) {
                break asked;
            }
        };
        let known = cx.executor().block_test(later.known);
        assert!(matches!(known, Known::Problems(Ok(_))));
        set_options(Ok(switched(false)), cx);
        workspace.update(cx, |it, cx| {
            it.answer_agent_later(&its, &mut sessions, chat, (later.id, known), cx);
        });
        let result = answer(&mut sessions, "off", cx);
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("switched these tools off"), "{text}");
        sessions.agent().end();
    }
}
