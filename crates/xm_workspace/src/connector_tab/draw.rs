//! How the form of a connector is drawn.

use gpui::{Context, Div, SharedString, Stateful, Window, div, prelude::*, px, relative};
use xm_project::Server;

use super::ConnectorTab;
use super::form::Part;
use crate::agent_chat::secret_names;
use crate::agents_tab::{column, section, small};
use crate::go_to_file::check_box;
use crate::shown_folder::folder_name;

pub(super) fn placeholder(part: Part) -> &'static str {
    match part {
        Part::Name => "github",
    }
}

/// `names` as in a sentence.
fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] => format!("{} and {last}", all.join(", ")),
    }
}

impl ConnectorTab {
    /// What it comes to once it is saved.
    pub(super) fn said(&self, cx: &gpui::App) -> Vec<String> {
        let form = &self.form;
        let agents = self.agents(cx).into_iter();
        let agents = agents.filter(|(id, _)| form.agents.contains(id));
        let agents: Vec<_> = agents.map(|(_, name)| name).collect();
        let secrets = secret_names(&self.kept.1);
        if agents.is_empty() {
            return vec!["No agent has it: tick those that should.".into()];
        }
        let who = and(&agents);
        let place = match &form.folder {
            None => "in every folder".into(),
            Some(it) => format!("in {} only", folder_name(it)),
        };
        let does = match &self.kept.1.server {
            Server::Program { command, .. } => format!(
                "With each new chat {place}, {who} will start the program {}. It can do all that you \
                 can on this computer.",
                folder_name(command)
            ),
            Server::Http(_) | Server::Sse(_) => format!(
                "In each new chat {place}, {who} will be able to use the service at its address."
            ),
        };
        let secrets = (!secrets.is_empty()).then(|| {
            let which = if secrets.len() == 1 {
                "secret"
            } else {
                "secrets"
            };
            format!(
                "Each of these agents gets the {which} {}, and so do the programs that it runs. An \
                 agent can show a secret in what it writes.",
                secrets.join(", ")
            )
        });
        [does].into_iter().chain(secrets).collect()
    }

    fn render_field(&mut self, part: Part, cx: &mut Context<Self>) -> Div {
        let mut fields = self.fields.iter();
        let (_, editor) = fields
            .find(|it| it.0 == part)
            .expect("each has one")
            .clone();
        let field = xm_theme::field(cx)
            .debug_selector(move || format!("connector-field-{part:?}"))
            .w_full();
        field.child(editor)
    }

    fn render_agents(&mut self, cx: &mut Context<Self>) -> Div {
        let what =
            "Those of this computer. One that you install later gets nothing until you tick it.";
        let agents = self.agents(cx);
        let gone = self.form.agents.iter();
        let gone = gone
            .filter(|it| !agents.iter().any(|(id, _)| id == *it))
            .count();
        let gone = match gone {
            0 => None,
            1 => Some("Also given to 1 agent that xmide cannot find now.".to_owned()),
            _ => Some(format!(
                "Also given to {gone} agents that xmide cannot find now."
            )),
        };
        let gone = gone.map(|it| small(cx).child(it));
        let is_looking = self.agents.read(cx).is_looking();
        let none = agents.is_empty().then_some(match is_looking {
            true => "Looking for the agents of this computer...",
            false => "There are none on this computer.",
        });
        let mut rows = Vec::new();
        for (nth, (id, name)) in agents.into_iter().enumerate() {
            let is_ticked = self.form.agents.contains(&id);
            let selector = SharedString::from(format!("connector-agent-{nth}"));
            let row = xm_theme::popup_row(false, cx)
                .id(selector.clone())
                .debug_selector(move || selector.to_string())
                .min_h(px(28.0))
                .gap_2()
                .whitespace_normal()
                .child(check_box(if is_ticked { "\u{2713}" } else { "" }, cx))
                .child(div().min_w_0().child(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.form.agents.remove(&id) {
                        this.form.agents.insert(id.clone());
                    }
                    this.changed(cx);
                }));
            rows.push(row);
        }
        section("Agents", what, cx)
            .child(column(0.0).children(rows))
            .children(none)
            .children(gone)
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let problem = self.problem.clone().map(|it| {
            let problem = div().debug_selector(|| "connector-problem".into());
            problem.text_color(colors.notification_error).child(it)
        });
        let label = if self.is_busy { "Saving..." } else { "Save" };
        let button = xm_theme::button(true, cx)
            .id("connector-save")
            .debug_selector(|| "connector-save".into())
            .on_click(cx.listener(|this, _, _, cx| this.write(cx)))
            .child(label);
        let said = self.said(cx).into_iter();
        column(8.0)
            .id("connector-header")
            .flex_none()
            // In a low window something of the form stays in view.
            .max_h(relative(0.6))
            .overflow_y_scroll()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .children(problem)
            .child(div().flex().child(button))
            .children(said.map(|it| div().child(it)))
    }

    fn render_form(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let what =
            "Agents show its tools under this name. Letters without accents, digits, - and _.";
        let name = section("Name", what, cx).child(self.render_field(Part::Name, cx));
        let all = [name, self.render_agents(cx)];
        div()
            .id("connector-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(18.0))
            .px(px(24.0))
            .pb(px(24.0))
            // They keep their height, so that the page scrolls.
            .children(all.into_iter().map(|it| it.flex_none()))
    }
}

impl Render for ConnectorTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = self.render_form(cx);
        let header = self.render_header(cx);
        let colors = xm_theme::colors(cx);
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            .child(header)
            .child(form)
    }
}
