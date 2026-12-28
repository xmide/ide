//! A role is copied to another agent (decision-128): its name, when to use it and its instructions
//! fill the form of a new role there. Nothing is written before the user saves it.
//!
//! The rest does not go over, and nothing of it is translated: each agent has other names for its
//! tools and models, and other keys. So all that stays behind is named, and first that a limit may
//! be lost with it.

use gpui::{Context, Div, Entity, FontWeight, Subscription, Window, div, prelude::*};
use xm_agents::{FolderState, LostList, RoleCopy, RoleFolder, RoleStart};

use super::values::{Part, shown};
use super::whole::FROM_THE_FILE;
use super::{RoleTab, folder_name};
use crate::agent_messages::words;
use crate::agents::Standing;
use crate::agents_tab::{column, small};
use crate::{AgentKey, AgentRoles, Agents, NoRoles};

/// How many keys are named in a sentence. The form has more of them.
const NAMED: usize = 12;

const GONE: &str = "the agent has no roles any more.";

/// The agents that a role can be copied to, each with what it is called there.
pub(super) struct Picking {
    agents: Vec<(AgentKey, String)>,
    chosen: usize,
    /// The roles of that one, while its folders are looked for. Going back lets go of them.
    looking: Option<(Entity<AgentRoles>, Subscription)>,
}

/// What there is to know of a new role that was copied from another agent.
pub(super) struct Copied {
    from: String,
    role: RoleCopy,
    /// What did not go over, by the words of the form, with what it was.
    left: Vec<(String, String)>,
    /// The project it came with, if it did.
    project: Option<String>,
    /// Where it can be written.
    places: Vec<RoleFolder>,
}

impl RoleTab {
    /// The agents to copy this one to: all others with roles, those that can be started first.
    pub(super) fn pick_agent(&mut self, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        let agents = Agents::global(cx).read(cx);
        let others = agents.listed().into_iter();
        let others = others.filter(|(_, it)| it.roles.is_some() && it.key != self.key);
        let others = others.map(|(standing, it)| {
            let name = words(&it.name, 24);
            let name = match standing {
                Standing::Absent => format!("{name} (not installed)"),
                _ => name,
            };
            (it.key.clone(), name)
        });
        let agents: Vec<_> = others.collect();
        if agents.is_empty() {
            return self.refuse("No other agent has roles that xmide knows.".into(), cx);
        }
        self.picking = Some(Picking {
            agents,
            chosen: 0,
            looking: None,
        });
        (self.problem, self.to_focus) = (None, true);
        cx.notify();
    }

    pub(super) fn agents(&self) -> Option<(Vec<String>, usize)> {
        let picking = self.picking.as_ref()?;
        let names = picking.agents.iter().map(|it| it.1.clone());
        Some((names.collect(), picking.chosen))
    }

    pub(super) fn choose_agent(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(picking) = self.picking.as_mut().filter(|it| it.looking.is_none()) {
            (picking.chosen, self.problem) = (at, None);
            cx.notify();
        }
    }

    pub(super) fn is_looking(&self) -> bool {
        self.picking.as_ref().is_some_and(|it| it.looking.is_some())
    }

    /// Opens the form of a new role of the chosen agent, with what goes over. It is of the file as it
    /// is known now: a later change of that is not in it.
    pub(super) fn copy_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picking) = self.picking.as_mut().filter(|it| it.looking.is_none()) else {
            return;
        };
        let key = picking.agents[picking.chosen].0.clone();
        let Ok(roles) = self.workspace.update(cx, |it, cx| it.agent_roles(&key, cx)) else {
            return;
        };
        let told = cx.observe_in(&roles, window, move |this, roles, window, cx| {
            let done = match roles.read(cx).found().cloned() {
                None => return,
                Some(Ok(list)) => this.open_copy(&key, places(&list.folders), window, cx),
                Some(Err(NoRoles::Elsewhere(why))) => Err(why),
                Some(Err(_)) => Err(GONE.into()),
            };
            if let Some(picking) = &mut this.picking {
                picking.looking = None;
            }
            // Whoever closes the tab meanwhile did not get it saved.
            match done {
                Err(why) => this.refuse(format!("Not copied: {why}"), cx),
                Ok(()) => this.back(cx),
            }
        });
        (picking.looking, self.problem) = (Some((roles, told)), None);
        cx.notify();
    }

    fn open_copy(
        &self,
        key: &AgentKey,
        places: Vec<RoleFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (RoleStart::Kept(folder, role), Some(file)) = (&self.start, self.start.file()) else {
            return Err("the role is not there any more.".into());
        };
        let same = places.iter().find(|it| it.root == folder.root);
        let Some(place) = same.or(places.first()).cloned() else {
            return Err("the agent has no folder here that a role can be put in.".into());
        };
        let to = Agents::global(cx).read(cx).agent(key);
        let to = to.and_then(|it| it.roles.as_ref()).ok_or(GONE)?;
        let role = self.rules.copy_to(to, &role.path, file);
        let left = role.left.iter().map(|(key, value)| {
            let mut parts = Part::ALL.into_iter();
            let part = parts.find(|it| it.key(&self.rules) == Some(&**key));
            let title = part.map_or_else(|| key.clone(), |it| it.title().into());
            (title, shown(value))
        });
        let copied = Copied {
            from: words(&self.agent, 40),
            left: left.collect(),
            project: folder.root.as_ref().map(|it| folder_name(it)),
            role,
            places,
        };
        let note = self.is_modified(cx).then_some(FROM_THE_FILE);
        let opened = self.workspace.update(cx, |it, cx| {
            let tab = it.open_role(key, RoleStart::New(place), window, cx)?;
            tab.update(cx, |tab, cx| {
                tab.write_in(Part::Name, &copied.role.name, cx);
                tab.write_in(Part::Description, &copied.role.description, cx);
                tab.write_in(Part::Instructions, &copied.role.instructions, cx);
                (tab.copied, tab.whole.note) = (Some(copied), note);
            });
            Some(())
        });
        opened.ok().flatten().ok_or_else(|| GONE.into())
    }

    /// What this was copied from, while it is not written.
    fn copied(&self) -> Option<&Copied> {
        self.copied.as_ref().filter(|_| self.start.role().is_none())
    }

    /// Where a copy can be written, and where it will be.
    pub(super) fn places(&self) -> Option<(Vec<String>, usize)> {
        let places = &self.copied()?.places;
        let its = self.start.folder();
        let chosen = places.iter().position(|it| it.path == its.path)?;
        let names = places.iter().map(|it| match &it.root {
            None => "Yours".to_owned(),
            Some(root) => format!("Project {}", folder_name(root)),
        });
        (places.len() > 1).then(|| (names.collect(), chosen))
    }

    pub(super) fn choose_place(&mut self, at: usize, cx: &mut Context<Self>) {
        let place = self.copied().and_then(|it| it.places.get(at)).cloned();
        if let Some(place) = place {
            (self.start, self.problem) = (RoleStart::New(place), None);
            self.name_tab(cx);
            cx.notify();
        }
    }

    /// What to know before a copy is saved, a limit that is lost first.
    pub(super) fn copy_warnings(&self) -> Vec<String> {
        let Some(copied) = self.copied() else {
            return Vec::new();
        };
        let (from, to) = (&copied.from, words(&self.agent, 40));
        // Once the copy has a list the user has said which tools it may use.
        let list = copied.role.lost_list.filter(|_| !self.has_tools);
        let list = list.map(|it| {
            let was = match it {
                LostList::Names => "There it has only the tools of a list.",
                LostList::NoTools => "There its list gives it none of the agent's own tools.",
                LostList::NotKnown => {
                    "There its list of tools is empty, and whether that is a limit is not known."
                }
            };
            format!("{was} The copy has no such list, so {to} can give it all tools.")
        });
        let unknown = named(copied.role.unknown.iter().map(|it| &**it));
        let keys = unknown
            .map(|it| format!("These keys stay behind, and any of them can be a limit: {it}."));
        let limits: Vec<_> = list.into_iter().chain(keys).collect();
        let limits = (!limits.is_empty()).then(|| {
            let what = format!("The copy may do more than the role in {from}.");
            format!("{what} {}", limits.join(" "))
        });
        let project = copied.project.as_ref().map(|project| {
            let everywhere = match self.start.folder().root {
                None => " In your own folder it is used in every project.",
                Some(_) => "",
            };
            format!(
                "Its instructions came with the project {project}, so somebody else may have \
                 written them. Read them before you save.{everywhere}"
            )
        });
        limits.into_iter().chain(project).collect()
    }

    /// The same over the form: what will be written has them too.
    pub(super) fn render_copy_warnings(&self, cx: &Context<Self>) -> Option<Div> {
        let warnings = self.copy_warnings();
        let color = xm_theme::colors(cx).notification_warning;
        let its = column(4.0).flex_none().text_color(color);
        let its = its.debug_selector(|| "role-copy-warning".into());
        (self.review.is_none() && !warnings.is_empty()).then(|| its.children(warnings))
    }

    /// What is not in the copy, over what will be written.
    pub(super) fn left_behind(&self) -> Option<String> {
        let copied = self.copied()?;
        let left = named(copied.left.iter().map(|it| &*it.0))?;
        Some(format!("Not copied from {}: {left}.", copied.from))
    }

    /// All that stayed behind, with what it was.
    pub(super) fn render_copied(&self, cx: &Context<Self>) -> Option<Div> {
        let copied = self.copied()?;
        let title = match copied.left.len() {
            0 => format!("Copied from {}", copied.from),
            1 => format!("1 thing was not copied from {}", copied.from),
            count => format!("{count} things were not copied from {}", copied.from),
        };
        let what = format!(
            "Only its name, when to use it and its instructions were. Those may name tools or \
             files that only {} has.",
            copied.from
        );
        let all = column(6.0).debug_selector(|| "role-copied".into());
        let all = all.child(div().font_weight(FontWeight::SEMIBOLD).child(title));
        Some(
            all.child(small(cx).child(what))
                .children(self.render_rows(&copied.left, cx)),
        )
    }
}

/// Keys in a sentence. Whoever wrote the file can hide none with a long one, or with many, without
/// their number being said.
fn named<'a>(keys: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut all: Vec<_> = keys.map(|it| words(it, 30)).collect();
    let more = all.len().saturating_sub(NAMED);
    all.truncate(NAMED);
    let more = (more > 0).then(|| format!(" and {more} more"));
    (!all.is_empty()).then(|| all.join(", ") + &more.unwrap_or_default())
}

/// The folders for a new role: that of the user, and the first one of each folder of the project.
fn places(folders: &[RoleFolder]) -> Vec<RoleFolder> {
    let mut places = Vec::<RoleFolder>::new();
    for folder in folders {
        let is_wrong = matches!(folder.state, FolderState::Wrong(_));
        if !is_wrong && places.iter().all(|it| it.root != folder.root) {
            places.push(folder.clone());
        }
    }
    places
}
#[cfg(all(test, unix))]
mod tests;
