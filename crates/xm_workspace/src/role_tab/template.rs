//! What a new role starts from: nothing, or a template of xmide (decision-143). Choosing one fills
//! the form and writes nothing, and never takes away what the user typed.

use gpui::Context;
use xm_agents::{RoleStart, RoleTemplate};

use super::{Part, RoleTab};

/// The parts that a template has, each with its text. That of none is empty.
fn words(template: usize) -> [(Part, &'static str); 3] {
    let its = template
        .checked_sub(1)
        .and_then(|at| RoleTemplate::all().get(at));
    let text = |text: fn(&RoleTemplate) -> &str| its.map_or("", text);
    [
        (Part::Name, text(|it| &it.name)),
        (Part::Description, text(|it| &it.description)),
        (Part::Instructions, text(|it| &it.instructions)),
    ]
}

impl RoleTab {
    /// Those there are and the chosen one. `None` if the role is there already, or is a copy.
    pub(super) fn templates(&self) -> Option<(Vec<String>, usize)> {
        let (RoleStart::New(_), None) = (&self.start, &self.copied) else {
            return None;
        };
        let titles = RoleTemplate::all().iter().map(|it| it.title);
        let all = ["Empty"].into_iter().chain(titles).map(str::to_owned);
        Some((all.collect(), self.template))
    }

    /// Fills the parts that have nothing, or still what a template gave them.
    pub(super) fn start_from(&mut self, template: usize, cx: &mut Context<Self>) {
        for (part, text) in words(template) {
            let now = self.text(part, cx);
            let its = self.from_templates.get(&part);
            if !now.is_empty() && its.is_none_or(|it| **it != now) {
                continue;
            }
            self.from_templates.insert(part, text);
            if let Some(field) = self.field(part).filter(|_| now != text) {
                // Undo in the field brings back what it had.
                let document = field.read(cx).document().clone();
                document.update(cx, |it, cx| it.replace(&[(0..now.len(), text)], cx));
            }
        }
        (self.template, self.problem) = (template, None);
        self.typed(cx);
    }
}

#[cfg(all(test, unix))]
mod tests;
