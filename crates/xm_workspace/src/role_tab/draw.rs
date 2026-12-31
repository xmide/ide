//! How the form of a role is drawn, and gone through with the keyboard: Tab and Shift-Tab go from
//! one field or button to the next.

use gpui::{
    AnyElement, ClickEvent, Context, Div, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    SharedString, Stateful, Window, div, prelude::*, px, relative,
};
use xm_agents::{RoleFile, RoleId, RoleRules, RoleStart};
use xm_editor::{InsertTab, Outdent};
use xm_text::{HighlightSpan, SyntaxKind};
use xm_unseen::in_words;

use super::values::Part;
use super::{NOT_YET, News, Press, Review, RoleTab, folder_name};
use crate::agent_messages::words;
use crate::agents_tab::{column, section, small};
use crate::compared_text::Side;
use crate::shown_folder::seen;

/// How much of a value that has no field is shown, and how many of them.
const VALUE_WIDTH: usize = 160;
const MOST_OTHERS: usize = 40;

/// What a choice is that has none of those there are.
const NOTHING: &str = "None";

pub(crate) const NO_TOOLS: &str = "Without a list of tools the agent decides which ones the role \
                                   has. That can be all of them.";

pub(super) const LINE_ENDS: &str = "The lines of this file do not all end the same way, and some \
                                    get another end. That is not seen here.";

pub(super) fn placeholder(part: Part) -> &'static str {
    match part {
        Part::Name => "reviewer",
        Part::Description => "Reviews a change before it is committed",
        Part::Tools => "The name of a tool in each line",
        Part::Model => "The one the agent takes by itself",
        Part::Colour => "#1a2b3c",
        Part::Instructions => "What it does, and how",
        Part::Template | Part::Agent | Part::Place => "",
    }
}

/// What a text is taken for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    /// What a model reads: what is right in an emoji and in the words of a language is as it is.
    Words,
    /// It can have a command, as a hook of a role.
    Command,
}

/// A text in its parts, one after the other, each with what it is taken for.
pub(super) type Parts<'a> = [(Kind, &'a str)];

/// The whole `file`: what a model reads in it is only what the form has as such. The other keys, and
/// what is between them, can have a command, and the tools a pattern of one.
pub(super) fn parts_of<'a>(file: &'a RoleFile, rules: &RoleRules) -> Vec<(Kind, &'a str)> {
    let text = file.text();
    let keys = Part::ALL.into_iter().filter(|it| it.kind() == Kind::Words);
    let keys: Vec<_> = keys.filter_map(|it| it.key(rules)).collect();
    let fields = file.fields().iter();
    let fields = fields.filter(|it| keys.contains(&&*it.key));
    let mut words: Vec<_> = fields.filter_map(|it| it.at.clone()).collect();
    let body = file.body().map(|it| text.len() - it.len()..text.len());
    words.extend(body);
    words.sort_unstable_by_key(|it| it.start);
    let (mut parts, mut end) = (Vec::new(), 0);
    for its in words {
        parts.push((Kind::Command, &text[end..its.start]));
        end = its.end;
        parts.push((Kind::Words, &text[its]));
    }
    parts.push((Kind::Command, &text[end..]));
    parts
}

impl Part {
    fn kind(self) -> Kind {
        match self {
            Self::Name | Self::Description | Self::Instructions => Kind::Words,
            _ => Kind::Command,
        }
    }
}

/// The characters of a text, its lines ended with `\n`, each with whether it is not seen.
fn letters(parts: &Parts) -> Vec<(char, bool)> {
    let is_unseen = |it| xm_unseen::is_unseen(it) && !matches!(it, '\n' | '\t');
    let its = parts.iter().flat_map(|(kind, text)| {
        let text = text.replace("\r\n", "\n");
        let all = in_words(&text).map(|(it, is_right)| {
            let is_right = is_right && *kind == Kind::Words;
            (it, is_unseen(it) && !is_right)
        });
        all.collect::<Vec<_>>()
    });
    its.collect()
}

/// `text` with the code of each character that is not seen in its place, and with where those are:
/// the text can have the same typed. Its lines end with `\n`.
pub(super) fn all_seen(parts: &Parts) -> Side {
    let mut seen = Side::default();
    for (it, is_unseen) in letters(parts) {
        if !is_unseen {
            seen.text.push(it);
            continue;
        }
        let start = seen.text.len();
        seen.text += &code(it);
        let range = start..seen.text.len();
        seen.spans
            .push(HighlightSpan::new(range, SyntaxKind::Attribute));
    }
    seen
}

fn code(it: char) -> String {
    format!("\u{27e8}U+{:04X}\u{27e9}", u32::from(it))
}

/// What the characters of `text` that are not seen are, if `whose` text has any.
pub(super) fn unseen(whose: &str, parts: &Parts) -> Option<String> {
    let mut all: Vec<char> = letters(parts)
        .into_iter()
        .filter(|it| it.1)
        .map(|it| it.0)
        .collect();
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    let codes: Vec<_> = all.iter().take(5).map(|it| code(*it)).collect();
    let codes = codes.join(" ");
    let others = if all.len() > 5 { " and others" } else { "" };
    let what = match count {
        0 => return None,
        1 => "1 character that is not seen here".to_owned(),
        count => format!("{count} characters that are not seen here"),
    };
    Some(format!("{whose} has {what}: {codes}{others}"))
}

/// A key, the start of its value, and what is not shown of that.
pub(crate) type Other = (String, String, Option<String>);

impl Press {
    fn label(self) -> &'static str {
        match self {
            Self::LookOver => "Save...",
            Self::OpenFile => "Open File",
            Self::Duplicate => "Duplicate",
            Self::CopyTo => "Copy to Another Agent...",
            Self::CopyOver => "Open the Copy",
            Self::Remove => "Remove...",
            Self::Write => "Write File",
            Self::Back => "Back",
            Self::LoadAgain => "Load the File Again",
            Self::KeepMine => "Keep What I Typed",
        }
    }
}

impl RoleTab {
    /// The buttons there are now, in their order.
    pub(super) fn presses(&self) -> Vec<Press> {
        if self.review.is_some() {
            return vec![Press::Back, Press::Write];
        }
        if self.picking.is_some() {
            // The file as it is now is not what the form has.
            let copy = self.news.is_none().then_some(Press::CopyOver);
            return [Press::Back].into_iter().chain(copy).collect();
        }
        let mut all = Vec::new();
        if matches!(self.news, Some(News::Changed(_))) {
            all.extend([Press::LoadAgain, Press::KeepMine]);
        } else if self.news.is_none() && self.barred.is_none() {
            all.push(Press::LookOver);
        }
        if self.start.role().is_some() && self.news != Some(News::Gone) {
            all.push(Press::OpenFile);
            if self.barred.is_none() && self.news.is_none() {
                all.extend([Press::CopyTo, Press::Duplicate, Press::Remove]);
            }
        }
        all
    }

    /// The choices of a part that has some, and the chosen one.
    pub(super) fn choices(&self, part: Part, cx: &gpui::App) -> Option<(Vec<String>, usize)> {
        match part {
            Part::Template => return self.templates(),
            Part::Agent => return self.agents(),
            Part::Place => return self.places(),
            _ => {}
        }
        self.field(part)?;
        match part {
            Part::Tools => {
                let all = ["No list", "Only these"].map(str::to_owned);
                Some((all.into(), usize::from(self.has_tools)))
            }
            Part::Colour if !self.rules.keys.colours.is_empty() => {
                let its = self.text(part, cx);
                let mut all = vec![NOTHING.to_owned()];
                all.extend(self.rules.keys.colours.iter().cloned());
                let at = match all.iter().skip(1).position(|it| *it == its) {
                    _ if its.is_empty() => 0,
                    Some(at) => at + 1,
                    // One the agent does not have, or not any more.
                    None => {
                        all.push(its);
                        all.len() - 1
                    }
                };
                Some((all, at))
            }
            _ => None,
        }
    }

    fn choose(&mut self, part: Part, at: usize, cx: &mut Context<Self>) {
        let Some((all, _)) = self.choices(part, cx) else {
            return;
        };
        if part == Part::Tools {
            (self.has_tools, self.problem) = (at == 1, None);
            return self.typed(cx);
        }
        match part {
            Part::Template => return self.start_from(at, cx),
            Part::Agent => return self.choose_agent(at, cx),
            Part::Place => return self.choose_place(at, cx),
            _ => {}
        }
        if let Some(choice) = all.get(at) {
            self.write_in(part, if at == 0 { "" } else { choice }, cx);
        }
    }

    /// What there is in the form now, in its order.
    fn parts(&self) -> Vec<Part> {
        if self.picking.is_some() {
            return vec![Part::Agent];
        }
        let template = self.templates().map(|_| Part::Template);
        let place = self.places().map(|_| Part::Place);
        let fields = self.fields.iter().map(|(part, _)| *part);
        let fields = fields.filter(|it| self.field(*it).is_some());
        template.into_iter().chain(place).chain(fields).collect()
    }

    /// Whether the part has an editor in the form now.
    fn is_written(&self, part: Part) -> bool {
        match part {
            Part::Tools => self.has_tools,
            Part::Colour => self.rules.keys.colours.is_empty(),
            _ => true,
        }
    }

    /// What the keyboard goes through, each with where it is in the page.
    fn stops(&mut self, cx: &mut Context<Self>) -> Vec<(FocusHandle, Option<usize>)> {
        let mut stops = Vec::new();
        if self.review.is_some() {
            stops.push((self.shown.focus_handle(cx), None));
        } else {
            // After whose it is.
            for (at, part) in (1..).zip(self.parts()) {
                if self.choices(part, cx).is_some() {
                    let handle = self.choices.entry(part);
                    stops.push((
                        handle.or_insert_with(|| cx.focus_handle()).clone(),
                        Some(at),
                    ));
                }
                if let Some(editor) = self.field(part).filter(|_| self.is_written(part)) {
                    stops.push((editor.focus_handle(cx), Some(at)));
                }
            }
        }
        for press in self.presses() {
            let handle = self.presses.entry(press);
            stops.push((handle.or_insert_with(|| cx.focus_handle()).clone(), None));
        }
        stops
    }

    /// Gives the keyboard to the field that had it last, or to what is shown.
    pub(super) fn focus_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.stops(cx);
        let find = |its: &FocusHandle| stops.iter().find(|(it, _)| it == its);
        // Not a template: whoever knows the name begins to type it.
        let name = self.field(Part::Name).map(|it| it.focus_handle(cx));
        let last = self.last.as_ref().and_then(find);
        let first = name.as_ref().and_then(find).or(stops.first());
        if let Some((handle, place)) = last.or(first) {
            handle.focus(window);
            // Nothing is typed in what is not in view.
            place.iter().for_each(|it| self.scroll.scroll_to_item(*it));
        }
    }

    /// Goes to the next field or button, or to the one before. After the last comes the first.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.stops(cx);
        let at = stops.iter().position(|(it, _)| it.is_focused(window));
        let next = match (at, forward) {
            (None, _) => 0,
            (Some(at), true) => (at + 1) % stops.len(),
            (Some(at), false) => (at + stops.len() - 1) % stops.len(),
        };
        if let Some((handle, place)) = stops.get(next) {
            handle.focus(window);
            if let Some(place) = place {
                self.scroll.scroll_to_item(*place);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let forward = !modifiers.shift;
        match event.keystroke.key.as_str() {
            // In a field it is an action of its editor.
            "tab" => self.step(forward, window, cx),
            "escape" if self.review.is_some() || self.picking.is_some() => self.back(cx),
            _ => {}
        }
    }

    fn render_press(
        &mut self,
        press: Press,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_main = matches!(press, Press::LookOver | Press::Write | Press::CopyOver);
        let handle = self.presses.entry(press);
        let handle = handle.or_insert_with(|| cx.focus_handle()).clone();
        let colors = xm_theme::colors(cx);
        let is_focused = handle.is_focused(window);
        xm_theme::button(is_main, cx)
            .id(SharedString::from(format!("role-{press:?}")))
            .debug_selector(move || format!("role-{press:?}"))
            .border_2()
            .border_color(match is_focused {
                true => colors.text,
                false => gpui::transparent_black(),
            })
            .track_focus(&handle)
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                // One that takes something from the user is not for a click on what was there
                // before, nor for one that brings the window to the front.
                let takes = matches!(press, Press::Write | Press::LoadAgain | Press::Remove);
                let is_new = cx.background_executor().now().duration_since(this.drawn.1) < NOT_YET;
                if click.click_count() > 1 || (takes && (is_new || click.first_focus())) {
                    return;
                }
                this.press(press, window, cx);
                cx.notify();
            }))
            .child(press.label())
            .into_any_element()
    }

    /// The choices of a part, with those keys that go from one to the next.
    fn render_choices(
        &mut self,
        part: Part,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (all, chosen) = self.choices(part, cx)?;
        let handle = self.choices.entry(part);
        let handle = handle.or_insert_with(|| cx.focus_handle()).clone();
        let colors = xm_theme::colors(cx);
        let is_focused = handle.is_focused(window);
        let count = all.len();
        let keys =
            move |this: &mut Self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<_>| {
                match event.keystroke.key.as_str() {
                    "right" | "down" => this.choose(part, (chosen + 1) % count, cx),
                    "left" | "up" => this.choose(part, (chosen + count - 1) % count, cx),
                    _ => return,
                }
                cx.stop_propagation();
            };
        let choices = all.into_iter().enumerate().map(|(at, choice)| {
            let is_chosen = at == chosen;
            xm_theme::button(is_chosen, cx)
                .id(SharedString::from(format!("role-{part:?}-{at}")))
                .debug_selector(move || format!("role-{part:?}-{at}"))
                .border_2()
                .border_color(match is_chosen && is_focused {
                    true => colors.text,
                    false => gpui::transparent_black(),
                })
                .on_click(cx.listener(move |this, _, _, cx| this.choose(part, at, cx)))
                .child(words(&choice, 40))
        });
        let choices: Vec<_> = choices.collect();
        let row = div().flex().flex_wrap().gap(px(6.0)).track_focus(&handle);
        Some(row.on_key_down(cx.listener(keys)).children(choices))
    }

    fn render_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let its_id = match self.start.file() {
            Some(file) => self.rules.name_key_of(file).is_some(),
            None => self.rules.id == RoleId::Name,
        };
        let what = match part {
            Part::Name if its_id => "What the agent knows it by.",
            Part::Name => "That of its file: the agent knows it by that.",
            Part::Description => "The agent chooses a role by this.",
            Part::Tools => "As the agent calls them. Which ones it has is not known to xmide.",
            Part::Model => "As the agent calls it.",
            Part::Template => {
                "A template fills the form with words to change as you like. What you typed stays. \
                 It does not limit what the role can do."
            }
            Part::Agent if self.is_looking() => "Looking for the folders of its roles...",
            Part::Agent => {
                "Its name, when to use it and its instructions go over. The form of the copy names \
                 the rest, and nothing is written before you save it there."
            }
            Part::Colour | Part::Instructions | Part::Place => "",
        };
        let text = self.text(part, cx);
        let choices = self.render_choices(part, window, cx);
        let is_line = matches!(part, Part::Name | Part::Model | Part::Colour);
        let editor = self.field(part).filter(|_| self.is_written(part)).cloned();
        let field = editor.map(|editor| {
            let field = xm_theme::field(cx)
                .debug_selector(move || format!("role-field-{part:?}"))
                .w_full();
            if is_line {
                return field.child(editor);
            }
            let rows = if part == Part::Instructions {
                (6, 24)
            } else {
                (2, 10)
            };
            let height = editor.update(cx, |editor, _| {
                let lines = editor.rows_drawn(window).clamp(rows.0, rows.1);
                let height = editor.options().line_height * lines as f32;
                editor.set_height(height);
                height
            });
            let field = field.items_start().h(height + px(10.0)).py(px(4.0));
            field.child(editor)
        });
        let is_tools = part == Part::Tools;
        let no_list = (is_tools && !self.has_tools).then(|| small(cx).child(NO_TOOLS));
        let empty = is_tools.then(|| self.render_empty_tools(cx)).flatten();
        let unseen = unseen("It", &[(part.kind(), &text)]).map(|it| {
            div()
                .debug_selector(move || format!("role-unseen-{part:?}"))
                .text_color(colors.notification_warning)
                .child(it)
        });
        section(part.title(), what, cx)
            .children(choices)
            .children(field)
            .children(no_list)
            .children(empty)
            .children(unseen)
    }

    /// The first `most` of the keys that are not in the form: each with the start of its value,
    /// `width` long, and what is not shown.
    pub(crate) fn others(
        others: &[(String, String)],
        most: usize,
        width: usize,
    ) -> (Vec<Other>, Option<String>) {
        let rows = others.iter().take(most).map(|(key, value)| {
            let left = value.chars().count().saturating_sub(width);
            let left = match left {
                0 => None,
                1 => Some("and 1 more character".to_owned()),
                left => Some(format!("and {left} more characters")),
            };
            // They can be where it is cut.
            let its = left
                .into_iter()
                .chain(unseen("It", &[(Kind::Command, value)]));
            let left = its.reduce(|a, b| format!("{a}. {b}"));
            let start: String = value.chars().take(width).collect();
            (
                format!("{}:", words(key, 60)),
                all_seen(&[(Kind::Command, &start)]).text,
                left,
            )
        });
        let hidden = others.get(most..).unwrap_or_default();
        let more = (!hidden.is_empty()).then(|| {
            let texts = hidden.iter().flat_map(|(key, value)| [&**key, &**value]);
            let unseen = unseen("It", &[(Kind::Command, &texts.collect::<String>())]);
            let unseen = unseen.map_or_else(String::new, |it| format!(" {it}"));
            format!("And {} more.{unseen}", hidden.len())
        });
        (rows.collect(), more)
    }

    fn render_others(&self, cx: &Context<Self>) -> Option<Div> {
        let count = self.given.others.len();
        let title = match count {
            0 => return None,
            1 => "1 more key in the file".to_owned(),
            count => format!("{count} more keys in the file"),
        };
        let what = "This form does not change them: only the file can be edited for that. Some \
                    can give the role more than its tools do.";
        let all = column(6.0)
            .debug_selector(|| "role-others".into())
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(small(cx).child(what));
        Some(all.children(self.render_rows(&self.given.others, cx)))
    }

    /// Keys with their values, and how many more there are.
    pub(super) fn render_rows(&self, others: &[(String, String)], cx: &Context<Self>) -> Vec<Div> {
        let muted = xm_theme::colors(cx).text_muted;
        let font = self.shown.read(cx).options().font_family.clone();
        let (rows, more) = Self::others(others, MOST_OTHERS, VALUE_WIDTH);
        let rows = rows.into_iter().map(|(key, value, left)| {
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(8.0))
                .font_family(font.clone())
                .child(div().flex_none().max_w_full().child(key))
                .child(div().min_w_0().child(value))
                .children(left.map(|it| div().text_color(muted).child(it)))
        });
        let more = more.map(|it| small(cx).child(it));
        rows.chain(more).collect()
    }

    /// Whose the role is, and where it is.
    pub(super) fn whose(&self) -> String {
        let folder = self.start.folder();
        let agent = words(&self.agent, 40);
        let at = self.path.as_ref().unwrap_or(&folder.path);
        let at = seen(&crate::recent_folder_label(at));
        match &folder.root {
            None => format!("Of {agent}, yours: in {at}"),
            Some(root) => {
                let name = folder_name(root);
                let who = match self.start {
                    RoleStart::New(_) => "",
                    _ => " Who wrote the project wrote it too: read it before you use it.",
                };
                format!("Of {agent}, of the project {name}: in {at}.{who}")
            }
        }
    }

    /// What keeps the form from being saved, and what was not done.
    fn render_news(&self, cx: &Context<Self>) -> Option<Div> {
        let colors = xm_theme::colors(cx);
        let news = self.barred.clone().or_else(|| {
            Some(match self.news.as_ref()? {
                News::Changed(_) => "The file was changed outside this form. Keep what you typed \
                                     over it, or load it again and lose that?"
                    .into(),
                News::Wrong(what) => what.clone(),
                News::Gone => "The file is not there any more. What is here cannot be saved: \
                               copy it to a new role if you want it."
                    .into(),
            })
        });
        let all = [
            (news, colors.notification_warning),
            (self.problem.clone(), colors.notification_error),
        ];
        let all = all
            .into_iter()
            .filter_map(|(text, color)| Some((text?, color)));
        let all: Vec<_> = all
            .map(|(text, color)| div().text_color(color).child(text))
            .collect();
        let is_some = !all.is_empty();
        let news = column(4.0).flex_none().children(all);
        is_some.then(|| news.debug_selector(|| "role-news".into()))
    }

    /// What will be done with the file, over its text.
    fn render_review(review: &Review, cx: &Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let warnings = review.warnings.iter();
        let warnings = warnings.map(|it| {
            div()
                .debug_selector(|| "role-warning".into())
                .text_color(colors.notification_warning)
                .child(it.clone())
        });
        let said = column(4.0).flex_none().child(review.said.clone());
        said.children(warnings)
    }

    fn render_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let parts = self.parts().into_iter();
        let parts: Vec<_> = parts.map(|it| self.render_part(it, window, cx)).collect();
        let others = self.render_others(cx).filter(|_| self.picking.is_none());
        div()
            .id("role-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(18.0))
            .px(px(24.0))
            .pb(px(24.0))
            .child(
                column(12.0)
                    .flex_none()
                    .child(small(cx).child(self.whose()))
                    .children(self.render_copied(cx)),
            )
            // They keep their height, so that the page scrolls.
            .children(parts.into_iter().map(|it| it.flex_none()))
            .children(others.map(|it| it.flex_none()))
    }
}

impl Render for RoleTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut fields = self
            .stops(cx)
            .into_iter()
            .filter(|(_, place)| place.is_some());
        if let Some((field, _)) = fields.find(|(it, _)| it.is_focused(window)) {
            self.last = Some(field);
        }
        // Only if the tab has the keyboard: it can be another that the user is in by now.
        if std::mem::take(&mut self.to_focus) && self.focus.contains_focused(window, cx) {
            cx.defer_in(window, Self::focus_last);
        }
        let colors = xm_theme::colors(cx);
        let presses = self.presses();
        if self.drawn.0 != presses {
            self.drawn = (presses.clone(), cx.background_executor().now());
        }
        let mut presses: Vec<_> = presses
            .into_iter()
            .map(|it| self.render_press(it, window, cx))
            .collect();
        // In a narrow tab two go to the next row, and not the last one alone.
        let row = || div().flex().gap_2();
        let rest = (presses.len() > 3).then(|| {
            let last = presses.split_off(presses.len() - 2);
            row().children(last)
        });
        let review = self.review.as_ref();
        let header = column(8.0)
            .id("role-header")
            .flex_none()
            // In a low window something of the form stays in view.
            .max_h(relative(0.7))
            .overflow_y_scroll()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .children(self.render_news(cx))
            .children(self.render_note(cx))
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .children(presses)
                    .children(rest),
            )
            .children(self.render_copy_warnings(cx))
            .children(review.map(|it| Self::render_review(it, cx)));
        let body = match review.is_some() {
            true => div()
                .flex_1()
                .min_h_0()
                .border_t_1()
                .border_color(colors.surface_border)
                .child(self.shown.clone())
                .into_any_element(),
            false => self.render_form(window, cx).into_any_element(),
        };
        let next = |this: &mut Self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>| {
            this.step(true, window, cx);
        };
        let previous =
            |this: &mut Self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>| {
                this.step(false, window, cx);
            };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            // Before the field that has the keyboard, which would write it.
            .capture_action(cx.listener(next))
            .capture_action(cx.listener(previous))
            .on_key_down(cx.listener(Self::key_down))
            .child(header)
            .child(body)
    }
}
