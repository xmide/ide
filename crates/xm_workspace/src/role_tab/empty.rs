//! A list of tools that is there and has nothing in it (decision-128). Who takes the last one out
//! means that the role has none, and for some agents that gives it all of them. So what the agent
//! makes of it is always said, and where it is all of them such a list is not made here.

use gpui::{App, Context, Div, prelude::*};
use xm_agents::{EmptyTools, RoleRules, RoleValue};

use super::values::{Part, names_in};
use super::{Review, RoleTab};
use crate::agent_messages::words;
use crate::agents_tab::small;

/// What the agent gives a role with `value` for its tools, if that has no name in it.
pub(super) fn given_by(rules: &RoleRules, value: &RoleValue) -> Option<Option<EmptyTools>> {
    let its = rules.keys.empty_tools;
    let is_empty = match value {
        RoleValue::List(names) => names.is_empty(),
        RoleValue::Empty => true,
        RoleValue::Text(text) => names_in(text).is_some_and(|it| it.is_empty()),
        _ => false,
    };
    is_empty.then(|| match value {
        RoleValue::List(_) => its,
        // Nothing after the key, or an empty text, can be no list for the agent: that it gives none
        // was not said of those.
        _ => its.filter(|it| *it != EmptyTools::NoTools),
    })
}

/// That, for the user.
pub(super) fn said(its: Option<EmptyTools>, agent: &str) -> String {
    let agent = words(agent, 40);
    match its {
        Some(EmptyTools::AllTools) => {
            format!("With an empty list {agent} gives this role ALL its tools.")
        }
        Some(EmptyTools::NoTools) => {
            format!(
                "With an empty list {agent} gives this role none of its own tools. It may still \
                 get some, as from other keys of the role, MCP servers or extensions."
            )
        }
        None => format!(
            "The list is there and is empty. What {agent} makes of that is not known: none of its \
             tools, or all of them."
        ),
    }
}

impl Review {
    /// Says it over the file that will be written, if that has such a list.
    pub(super) fn say_empty_tools(&mut self, rules: &RoleRules, agent: &str) {
        let key = rules.keys.tools.as_deref();
        let value = key.and_then(|key| self.plan.file().value(key));
        let Some(its) = value.and_then(|it| given_by(rules, it)) else {
            return;
        };
        let what = said(its, agent);
        match its {
            // No warning: the user gets what they asked for, as far as the list goes.
            Some(EmptyTools::NoTools) => self.said = format!("{} {what}", self.said),
            _ => self.warnings.insert(0, what),
        }
    }
}

impl RoleTab {
    /// What the agent gives the role if its list of tools stays empty, as it is in the form now.
    pub(super) fn empty_tools(&self, cx: &App) -> Option<Option<EmptyTools>> {
        self.field(Part::Tools)?;
        if !self.has_tools || !self.text(Part::Tools, cx).trim().is_empty() {
            return None;
        }
        let list = RoleValue::List(Vec::new());
        // What the user typed, also only spaces, is written as a list.
        let file = self
            .start
            .file()
            .filter(|_| !self.is_typed(Part::Tools, cx));
        let key = Part::Tools.key(&self.rules);
        let value = file.and_then(|it| it.value(key?));
        // It has names while what was written is not read again yet.
        let its = value.and_then(|it| given_by(&self.rules, it));
        its.or_else(|| given_by(&self.rules, &list))
    }

    /// Why the list of tools is not written as the user left it, if they emptied it and mean by
    /// that what the agent does not do.
    pub(super) fn empty_tools_refused(&self, cx: &App) -> Option<String> {
        let gives_all = self.empty_tools(cx) == Some(Some(EmptyTools::AllTools));
        (gives_all && self.is_typed(Part::Tools, cx)).then(|| {
            let what = said(Some(EmptyTools::AllTools), &self.agent);
            format!(
                "Not saved: the list of tools is empty. {what} Name the ones it may use, or choose \
                 No list if it is to have all of them."
            )
        })
    }

    /// The same under the list, before the user saves.
    pub(super) fn render_empty_tools(&self, cx: &Context<Self>) -> Option<Div> {
        let its = self.empty_tools(cx)?;
        let note = small(cx).child(said(its, &self.agent));
        Some(match its {
            Some(EmptyTools::AllTools) => note
                .debug_selector(|| "role-all-tools".into())
                .text_color(xm_theme::colors(cx).notification_warning),
            _ => note,
        })
    }
}

#[cfg(all(test, unix))]
mod tests;
