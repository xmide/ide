//! A form that an agent asks the user to fill in, as the question over the prompt has it
//! (`agent_question.rs`, decision-131): its fields are in what scrolls, under what the agent says
//! of it, and its answers are no, close, and send.
//!
//! - What the agent says of a field is in the font of code, and what xmide says of it is not:
//!   what is wanted there, and what is wrong with what is written, in the place of that. Nothing
//!   is sent until all of it is right.
//! - No key that is for a field sends the form: Tab goes on to the answers, where none is chosen.
//! - What is written is in this alone, and is gone with the question. It is sent as it was
//!   checked (`xm_agents::Form::fill`).
//! - The protocol does not let an agent ask for a secret so. A field that seems to is said to, and
//!   so is the answer that sends it: whether it does is for the user to say.

use std::cell::Cell;

use gpui::{
    AnyElement, Context, Div, Entity, Focusable, KeyDownEvent, MouseButton, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use xm_agents::{ElicitationAnswer, Field, FieldKind, Filled, Form, Format, Written};
use xm_editor::{Editor, EditorEvent};
use xm_icons::Icon;
use xm_text::Selection;
use xm_theme::ThemeColors;
use xm_unseen::{in_words, is_hidden};

use crate::agent_question::{AnswersTo, LOW, Question};
use crate::agent_request::{Request, is_turned, said_lines};
use crate::agents_panel::AgentsPanel;

/// The answers there are, as [`agent_link::ANSWERS`](crate::agent_link::ANSWERS).
pub(crate) const ANSWERS: [(ElicitationAnswer, &str, Icon); 3] = [
    (ElicitationAnswer::Decline, "No, do not answer", Icon::X),
    (
        ElicitationAnswer::Cancel,
        "Close, and say neither yes nor no",
        Icon::Minus,
    ),
    (
        ElicitationAnswer::Accept,
        "Send what is written to the agent",
        Icon::Check,
    ),
];

/// How many lines of a text are shown, and in a low window; with more it scrolls.
const MOST_LINES: [usize; 2] = [5, 2];

/// What asks for a secret: anywhere in what is said, whatever is between its words; and a word of
/// the name or the title of a field, which in a description is often of a program. Not after one
/// that says that it is no secret, as in "max tokens" and "country code".
const SECRETS: [&str; 33] = [
    "password",
    "passwort",
    "passwd",
    "passphrase",
    "passcode",
    "contrasena",
    "secret",
    "credential",
    "apitoken",
    "accesstoken",
    "authtoken",
    "apikey",
    "accesskey",
    "privatekey",
    "sshkey",
    "licensekey",
    "recoverykey",
    "recoveryphrase",
    "seedphrase",
    "mnemonic",
    "accesscode",
    "securitycode",
    "recoverycode",
    "verificationcode",
    "backupcode",
    "enterthecode",
    "cardnumber",
    "creditcard",
    "debitcard",
    "numberofthecard",
    "numberofyourcard",
    "numberonthecard",
    "numberonyourcard",
];
const SECRET_WORDS: [&str; 11] = [
    "token", "key", "keys", "code", "codes", "pin", "pwd", "otp", "cvv", "cvc", "clave",
];
const NO_SECRET: [&str; 24] = [
    "max",
    "maximum",
    "min",
    "minimum",
    "per",
    "stop",
    "next",
    "country",
    "language",
    "area",
    "zip",
    "postal",
    "post",
    "currency",
    "color",
    "error",
    "exit",
    "status",
    "source",
    "sort",
    "primary",
    "foreign",
    "partition",
    "map",
];
/// Letters that look as those of ASCII, small, and which.
const LOOK_ALIKES: [&str; 2] = [
    "аеорсухіѕјкмтвнԁοανικετρυñáéíóúü",
    "aeopcyxisjkmtbhdoaviketpunaeiouu",
];

/// A form while it is filled in.
pub(crate) struct Filling {
    /// Who gets it.
    pub agent: SharedString,
    form: Form,
    /// For each field, what is in it.
    inputs: Vec<Input>,
    /// What is to be known of it.
    warnings: Vec<Vec<&'static str>>,
    /// What is wrong with it, once it was to be sent.
    wrong: Vec<Option<String>>,
    /// The list the keyboard is in, by its field, and which of its choices the arrows are at.
    at: Option<(usize, usize)>,
    /// The field, and the choice of it, that is to be in view.
    go_to: Cell<Option<(usize, usize)>>,
    /// Whether to go there once more, when what is said in the draw that comes has its room.
    go_again: Cell<bool>,
    /// The field that was written in since it was drawn: it may be higher now.
    edited: Cell<Option<usize>>,
    /// Whether it may ask for a secret.
    is_secret: bool,
}

enum Input {
    Typed {
        editor: Entity<Editor>,
        _edited: Subscription,
    },
    /// The places of what is chosen.
    Chosen(Vec<usize>),
}

/// A letter as the one of ASCII that it looks like, if there is one.
fn plain(it: char) -> char {
    // Those of the width of a sign of Chinese.
    let it = match it {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(it as u32 - 0xfee0).unwrap_or(it),
        it => it,
    };
    let small = it.to_lowercase().next().unwrap_or(it);
    let [these, those] = LOOK_ALIKES;
    let at = these.chars().position(|it| it == small);
    match at.and_then(|at| those.chars().nth(at)) {
        Some(plain) if it.is_uppercase() => plain.to_ascii_uppercase(),
        Some(plain) => plain,
        None => it,
    }
}

/// Whether what an agent says seems to ask for a secret. `is_name` if it is a name or a title.
fn asks_secret(said: &str, is_name: bool) -> bool {
    let said = said.chars().filter(|it| !is_hidden(*it)).map(plain);
    let said: String = said.collect();
    let joined = said.chars().filter(|it| it.is_alphanumeric());
    let joined = joined.collect::<String>().to_lowercase();
    // As in userKey.
    let mut apart = String::new();
    let mut was_small = false;
    for it in said.chars() {
        if was_small && it.is_uppercase() {
            apart.push(' ');
        }
        was_small = it.is_lowercase();
        apart.push(it);
    }
    let words = apart.split(|it: char| !it.is_alphanumeric());
    let mut before = String::new();
    let mut words = words.filter(|it| !it.is_empty()).map(|it| {
        let small = it.to_lowercase();
        // In a description, also what is said to be of the user.
        let is_asked = is_name || before == "your" || small == "token";
        let is_one = is_asked && SECRET_WORDS.contains(&&*small);
        let is_one = is_one && !NO_SECRET.contains(&&*before);
        before = small;
        is_one || ["PIN", "OTP", "CVV", "CVC"].contains(&it)
    });
    SECRETS.iter().any(|it| joined.contains(it)) || words.any(|it| it)
}

/// Whether two names are one, but for capitals and what is between the words.
fn is_same(one: &str, other: &str) -> bool {
    let letters = |it: &str| {
        let its = it.chars().filter(|it| !matches!(it, ' ' | '_' | '-'));
        its.flat_map(char::to_lowercase).collect::<String>()
    };
    letters(one) == letters(other)
}

fn is_secret(field: &Field) -> bool {
    let names = [Some(&field.name), field.title.as_ref()];
    let description = field.description.as_ref();
    let format = match &field.kind {
        FieldKind::Text {
            format: Some(Format::Other(it)),
            ..
        } => Some(it),
        _ => None,
    };
    let names = names.into_iter().chain([format]);
    // What is chosen is of the agent, and no secret of the user.
    is_line(&field.kind).is_some()
        && (names.flatten().any(|it| asks_secret(it, true))
            || description.is_some_and(|it| asks_secret(it, false)))
}

/// What is to be known of a field besides what it wants.
fn warnings_of(field: &Field) -> Vec<&'static str> {
    let is_unseen = is_line(&field.kind).is_some_and(|it| is_unseen(&proposed(&field.kind), it));
    let unseen =
        is_unseen.then_some("What the agent wrote here cannot all be seen, so it is left out");
    let secret = is_secret(field)
        .then_some("It may ask for a secret, which an agent may not do with a form");
    unseen.into_iter().chain(secret).collect()
}

/// Whether what the agent wrote for the user cannot be seen as it is in a field of one line, or
/// of several.
fn is_unseen(default: &str, is_line: bool) -> bool {
    in_words(default).any(|(it, is_part)| match it {
        '\n' | '\t' => is_line,
        it => is_hidden(it) && !is_part,
    })
}

/// Whether what is typed in a field is one line. `None` for one that has its answers to choose
/// from.
fn is_line(kind: &FieldKind) -> Option<bool> {
    match kind {
        FieldKind::Text { format, .. } => Some(!matches!(format, None | Some(Format::Other(_)))),
        FieldKind::Number { .. } | FieldKind::Whole { .. } => Some(true),
        _ => None,
    }
}

/// What the agent wrote for the user in a field that is typed.
fn proposed(kind: &FieldKind) -> String {
    let its = match kind {
        FieldKind::Text { default, .. } => default.clone(),
        FieldKind::Number { default, .. } => default.as_ref().map(ToString::to_string),
        FieldKind::Whole { default, .. } => default.as_ref().map(ToString::to_string),
        _ => None,
    };
    its.unwrap_or_default()
}

impl Filling {
    /// What `agent` asks with `form`, of which it says `message`, and how that is shown.
    pub fn of(
        agent: SharedString,
        message: &str,
        form: Form,
        window: &mut Window,
        cx: &mut Context<AgentsPanel>,
    ) -> (Self, Request) {
        let mut quotes = vec![("In the words of the agent", message)];
        let title = form.title.as_deref().map(|it| ("It calls the form", it));
        let more = form
            .description
            .as_deref()
            .map(|it| ("It says of the form", it));
        quotes.extend(title.into_iter().chain(more));
        let cannot = form.cannot;
        let cannot = cannot.map(|why| format!("It cannot be filled in here: {why}"));
        let asks = format!("{agent} asks you to fill in a form");
        let mut request = Request::quoting(asks, &quotes, cannot.into_iter().collect());
        let mut fields = form.fields.iter();
        request.is_turned |=
            form.texts().any(is_turned) || fields.any(|it| is_turned(&proposed(&it.kind)));
        let is_typed = form.fields.iter().any(|it| is_line(&it.kind).is_some());
        let is_secret = form.fields.iter().any(is_secret)
            || (is_typed && quotes.iter().any(|it| asks_secret(it.1, false)));
        let fields = form.fields.iter().enumerate();
        let inputs = fields.map(|(at, field)| Input::of(at, field, window, cx));
        let filling = Self {
            inputs: inputs.collect(),
            warnings: form.fields.iter().map(warnings_of).collect(),
            wrong: vec![None; form.fields.len()],
            agent,
            form,
            at: None,
            go_to: Cell::default(),
            go_again: Cell::default(),
            edited: Cell::default(),
            is_secret,
        };
        (filling, request)
    }

    /// Whether it can be sent, once it is filled in.
    pub fn is_open(&self) -> bool {
        self.form.cannot.is_none()
    }

    /// What is said of secrets where it is sent, and whether it may ask for one.
    pub fn says_of_secrets(&self) -> Option<(&'static str, bool)> {
        let is_typed = |it: &Input| matches!(it, Input::Typed { .. });
        match self.is_secret {
            true => Some(("It may ask for a secret: do not send one", true)),
            false => {
                let is_typed = self.inputs.iter().any(is_typed);
                is_typed.then_some(("Do not send passwords or keys", false))
            }
        }
    }

    /// Whether the keyboard is where something is put in it, and not at the answers.
    pub fn is_in_field(&self, window: &Window, cx: &gpui::App) -> bool {
        self.field_in_use(window, cx).is_some()
    }

    /// Whether it was to be sent and something in it is not right.
    pub fn is_wrong(&self) -> bool {
        self.wrong.iter().any(Option::is_some)
    }

    fn written(&self, field: usize, cx: &gpui::App) -> Written {
        match &self.inputs[field] {
            Input::Typed { editor, .. } => Written::Text(editor.read(cx).buffer().text()),
            Input::Chosen(chosen) => Written::Chosen(chosen.clone()),
        }
    }

    /// The form as it is to be sent, or `None` if something is not right, which is then said.
    pub fn fill(&mut self, cx: &gpui::App) -> Option<Filled> {
        let written = (0..self.inputs.len()).map(|it| self.written(it, cx));
        match self.form.fill(&written.collect::<Vec<_>>()) {
            Ok(filled) => Some(filled),
            Err(wrong) => {
                self.wrong = wrong;
                None
            }
        }
    }

    /// Something else is in a field: what is wrong with it is said as it is now.
    fn check_again(&mut self, field: usize, cx: &gpui::App) {
        if self.wrong[field].is_some() {
            let written = self.written(field, cx);
            self.wrong[field] = self.form.fields[field].check(&written).err();
        }
    }

    /// The field that has the keyboard.
    fn field_in_use(&self, window: &Window, cx: &gpui::App) -> Option<usize> {
        let mut inputs = self.inputs.iter();
        let typed = inputs.position(|it| match it {
            Input::Typed { editor, .. } => editor.focus_handle(cx).is_focused(window),
            Input::Chosen(_) => false,
        });
        typed.or(self.at.map(|it| it.0))
    }

    /// How many elements a field is drawn as after what is said of it.
    fn count(&self, field: usize) -> usize {
        match (&self.inputs[field], &self.form.fields[field].kind) {
            (Input::Typed { .. }, _) => 1,
            (_, FieldKind::YesOrNo { .. }) => 2,
            _ => self.form.fields[field].choices().len(),
        }
    }

    #[cfg(test)]
    pub fn shown(&self, cx: &gpui::App) -> Vec<String> {
        let written = (0..self.inputs.len()).map(|it| match self.written(it, cx) {
            Written::Text(text) => text,
            Written::Chosen(chosen) => format!("{chosen:?}"),
        });
        written.collect()
    }

    #[cfg(test)]
    pub fn said_wrong(&self) -> Vec<String> {
        let wrong = self.wrong.iter();
        wrong.map(|it| it.clone().unwrap_or_default()).collect()
    }

    /// The keyboard is not in a list any more.
    pub fn leave_list(&mut self) {
        self.at = None;
    }
}

impl Input {
    /// That of a field, with what the agent proposes in it.
    fn of(at: usize, field: &Field, window: &mut Window, cx: &mut Context<AgentsPanel>) -> Self {
        let (default, is_line) = (proposed(&field.kind), is_line(&field.kind));
        let Some(is_line) = is_line else {
            return Self::Chosen(match &field.kind {
                FieldKind::YesOrNo { default } => {
                    default.iter().map(|it| usize::from(!it)).collect()
                }
                FieldKind::OneOf { default, .. } => default.iter().copied().collect(),
                FieldKind::SeveralOf { default, .. } => default.clone(),
                _ => Vec::new(),
            });
        };
        let editor = cx.new(|cx| match is_line {
            true => Editor::single_line(window, cx),
            false => Editor::text_box(window, cx),
        });
        if !default.is_empty() && !is_unseen(&default, is_line) {
            let document = editor.read(cx).document().clone();
            document.update(cx, |document, cx| document.reload(&default, cx));
            // After the editor has taken the text, which moves its cursor.
            let (end, editor) = (default.len(), editor.downgrade());
            cx.defer(move |cx| {
                let end = Selection::new(end, end);
                let _ = editor.update(cx, |editor, cx| editor.jump_to(end, cx));
            });
        }
        // Not of this window: the panel can go to another.
        let edited = cx.subscribe(&editor, move |this, _, event, cx| {
            if matches!(event, EditorEvent::Edited)
                && let Some(filling) = this.filling_mut()
            {
                filling.check_again(at, cx);
                filling.edited.set(Some(at));
                cx.notify();
            }
        });
        Self::Typed {
            editor,
            _edited: edited,
        }
    }
}

impl AgentsPanel {
    /// The form that is asked for now.
    pub(crate) fn filling(&self) -> Option<&Filling> {
        match &self.question.as_ref()?.answers_to {
            AnswersTo::Form(filling) => Some(filling),
            _ => None,
        }
    }

    pub(crate) fn filling_mut(&mut self) -> Option<&mut Filling> {
        match &mut self.question.as_mut()?.answers_to {
            AnswersTo::Form(filling) => Some(filling),
            _ => None,
        }
    }

    /// A key while the keyboard is in a form. Returns whether it was for its fields.
    pub(crate) fn form_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(filling) = self.filling_mut() else {
            return false;
        };
        let modifiers = event.keystroke.modifiers;
        let is_plain = !modifiers.control && !modifiers.alt && !modifiers.platform;
        let field = filling.field_in_use(window, cx);
        match (event.keystroke.key.as_str(), field) {
            ("tab", _) if is_plain => self.go_in_form(modifiers.shift, window, cx),
            // In the list that has it.
            (key, Some(field)) if let Some((_, at)) = filling.at => {
                let last = filling.count(field) - 1;
                let next = match key {
                    "down" => (at + 1).min(last),
                    "up" => at.saturating_sub(1),
                    "home" => 0,
                    "end" => last,
                    "space" if !event.is_held => {
                        self.choose(field, at, cx);
                        at
                    }
                    "enter" if !event.is_held => {
                        self.go_in_form(false, window, cx);
                        return true;
                    }
                    "enter" | "space" => at,
                    _ => return false,
                };
                self.go_to_field(Some((field, next)), window, cx);
            }
            // One line is written, and the answers are not under the arrows here.
            ("enter", Some(_)) if !event.is_held => self.go_in_form(false, window, cx),
            ("enter" | "up" | "down", Some(_)) => {}
            _ => return false,
        }
        true
    }

    /// Tab, or Shift-Tab, which are actions while an editor has the keyboard: they are of the form
    /// before they are of its editor. With no form they are for whoever has them.
    pub(crate) fn tab_in_form(
        &mut self,
        is_back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.filling().is_some() {
            cx.stop_propagation();
            self.go_in_form(is_back, window, cx);
        }
    }

    /// Goes to the next field, or to the one before. The answers are after the last.
    pub(crate) fn go_in_form(
        &mut self,
        is_back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(filling) = self.filling() else {
            return;
        };
        let answers = filling.inputs.len();
        let at = filling.field_in_use(window, cx).unwrap_or(answers);
        let next = (at + if is_back { answers } else { 1 }) % (answers + 1);
        let first = match filling.inputs.get(next) {
            Some(Input::Chosen(chosen)) => chosen.first().copied().unwrap_or_default(),
            _ => 0,
        };
        self.go_to_field((next < answers).then_some((next, first)), window, cx);
    }

    /// Gives the keyboard to a field, at one of its choices if it has them, or to the answers.
    fn go_to_field(
        &mut self,
        place: Option<(usize, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.question_focus.clone();
        let Some(question) = &mut self.question else {
            return;
        };
        question.chosen = None;
        let Some(filling) = self.filling_mut() else {
            return;
        };
        filling.go_to.set(place);
        match place.map(|it| &filling.inputs[it.0]) {
            Some(Input::Typed { editor, .. }) => {
                window.focus(&editor.focus_handle(cx));
                filling.at = None;
            }
            _ => {
                window.focus(&focus);
                filling.at = place;
            }
        }
        cx.notify();
    }

    /// Goes to the first field that is not right, with the keyboard if the form has it.
    pub(crate) fn go_to_wrong(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_keyboard = self.question_focus.contains_focused(window, cx);
        let Some(filling) = self.filling() else {
            return;
        };
        let wrong = filling.wrong.iter().position(Option::is_some);
        let Some(place) = wrong.map(|it| (it, 0)) else {
            return;
        };
        match has_keyboard {
            true => self.go_to_field(Some(place), window, cx),
            false => filling.go_to.set(Some(place)),
        }
        if let Some(filling) = self.filling() {
            // That something is wrong is said beside the answers from now on: there is less room.
            filling.go_again.set(true);
        }
        cx.notify();
    }

    /// Takes a choice of a list, or leaves it if it was taken: what is needed has one.
    fn choose(&mut self, field: usize, choice: usize, cx: &mut Context<Self>) {
        let Some(filling) = self.filling_mut() else {
            return;
        };
        let asked = &filling.form.fields[field];
        let is_several = matches!(asked.kind, FieldKind::SeveralOf { .. });
        let can_leave = is_several || !asked.is_required;
        let Input::Chosen(chosen) = &mut filling.inputs[field] else {
            return;
        };
        match chosen.iter().position(|it| *it == choice) {
            Some(at) if can_leave => drop(chosen.remove(at)),
            Some(_) => {}
            None if is_several => {
                chosen.push(choice);
                chosen.sort_unstable();
            }
            None => *chosen = vec![choice],
        }
        filling.check_again(field, cx);
        cx.notify();
    }

    /// The fields of a form, each as what is said of it and then its box or its choices. They are
    /// in what scrolls, after `before` other elements.
    pub(crate) fn render_form(
        &self,
        question: &Question,
        before: usize,
        colors: &ThemeColors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let AnswersTo::Form(filling) = &question.answers_to else {
            return Vec::new();
        };
        let is_low = window.viewport_size().height < LOW;
        let most = MOST_LINES[usize::from(is_low)];
        let mut all = Vec::new();
        let in_use = filling.field_in_use(window, cx);
        let edited = filling.edited.take().filter(|it| in_use == Some(*it));
        let go_to = filling.go_to.take().or(edited.map(|it| (it, 0)));
        if filling.go_again.take() {
            filling.go_to.set(go_to);
            let panel = cx.weak_entity();
            // Once this is drawn: it is not heard before.
            cx.defer(move |cx| drop(panel.update(cx, |_, cx| cx.notify())));
        }
        for (at, field) in filling.form.fields.iter().enumerate() {
            let head = before + all.len();
            if let Some((_, choice)) = go_to.filter(|it| it.0 == at) {
                // With what is said of it, where there is room for both.
                let (scroll, its) = (&question.what, head + 1 + choice);
                let places = scroll
                    .bounds_for_item(head)
                    .zip(scroll.bounds_for_item(its));
                let is_head = places.is_some_and(|(head, its)| {
                    let (view, top) = (scroll.bounds(), head.top() + scroll.offset().y);
                    top < view.top() && its.bottom() - head.top() <= view.size.height
                });
                scroll.scroll_to_item(if is_head { head } else { its });
            }
            all.push(self.render_field(filling, at, colors));
            match &filling.inputs[at] {
                Input::Typed { editor, .. } => {
                    let (height, is_more) = editor.update(cx, |editor, cx| {
                        let all = editor.rows_drawn(window);
                        let height = editor.options().line_height * all.clamp(1, most) as f32;
                        editor.set_height(height);
                        (height, all > most || editor.is_line_cut(window, cx))
                    });
                    let has_keyboard = editor.focus_handle(cx).is_focused(window);
                    let its = div().flex_1().min_w_0().h(height).child(editor.clone());
                    let more = is_more.then(|| {
                        let line = div().text_color(colors.notification_warning);
                        let line = line.debug_selector(|| format!("agent-field-more-{at}"));
                        line.child("There is more in it than is seen")
                    });
                    let its = div()
                        .debug_selector(|| format!("agent-field-{at}"))
                        .px_2()
                        .py_1()
                        .flex()
                        .rounded(xm_theme::CONTROL_RADIUS)
                        .border_1()
                        .border_color(match has_keyboard {
                            true => colors.accent,
                            false => colors.surface_border,
                        })
                        .bg(colors.input_background)
                        .child(its);
                    all.push(div().child(its).children(more).into_any_element());
                }
                Input::Chosen(chosen) => {
                    let has_keyboard = self.question_focus.is_focused(window);
                    for choice in 0..filling.count(at) {
                        let is_at = has_keyboard && filling.at == Some((at, choice));
                        let is_chosen = chosen.contains(&choice);
                        let place = (question.number, at, choice);
                        let its = self.render_choice(place, field, [is_chosen, is_at], colors, cx);
                        all.push(its);
                    }
                }
            }
        }
        all
    }

    /// What the agent said, which is in the font of code.
    fn code(&self, text: &str) -> Div {
        let its = div().font_family(self.code_font.clone());
        its.child(said_lines(text))
    }

    /// What is said of a field: by the agent, and then by xmide.
    fn render_field(&self, filling: &Filling, at: usize, colors: &ThemeColors) -> AnyElement {
        let field = &filling.form.fields[at];
        let quiet = |text: &str| self.code(text).text_color(colors.text_muted);
        let title = field.title.as_ref();
        let name = title
            .filter(|it| !is_same(it, &field.name))
            .map(|_| quiet(&field.name));
        let pattern = match &field.kind {
            FieldKind::Text { pattern, .. } => pattern.as_ref(),
            _ => None,
        };
        let pattern = pattern.map(|it| {
            let says = match it.is_checked() {
                true => "It has to fit the pattern:",
                false => "It has to fit this pattern, which xmide cannot check:",
            };
            div().child(says).child(quiet(&it.said))
        });
        let warnings = filling.warnings[at].iter().map(|it| {
            let line = div().text_color(colors.notification_warning);
            line.child(*it)
        });
        let (says, color) = match &filling.wrong[at] {
            Some(wrong) => (wrong.clone(), colors.notification_error),
            None => (field.wants(), colors.text_muted),
        };
        let count = filling.form.fields.len();
        div()
            .debug_selector(|| format!("agent-field-says-{at}"))
            .pt_2()
            .pb_1()
            .child(self.code(title.unwrap_or(&field.name)))
            .children(name)
            .children(field.description.as_deref().map(quiet))
            .children(pattern)
            .children(warnings)
            .child(
                div()
                    .text_color(color)
                    .child(format!("{} of {count}. {says}", at + 1)),
            )
            .into_any_element()
    }

    /// A choice of a list, by the number of the question, the field and its place.
    fn render_choice(
        &self,
        (number, field, choice): (usize, usize, usize),
        asked: &Field,
        [is_chosen, is_at]: [bool; 2],
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> AnyElement {
        let quiet = |text: &str| self.code(text).text_color(colors.text_muted);
        let text = div().flex_1().min_w_0();
        let text = match asked.choices().get(choice) {
            Some(it) => {
                // What the agent is told may be something else than what it says here.
                let title = it.title.as_ref().filter(|title| **title != it.value);
                let value = title.map(|_| {
                    // On one line, if both fit.
                    let line = div().flex().flex_wrap().gap_x_1();
                    let line = line.text_color(colors.text_muted);
                    let told =
                        quiet(&it.value).debug_selector(|| format!("agent-told-{field}-{choice}"));
                    line.child("The agent is told:").child(told)
                });
                let label = title.unwrap_or(&it.value);
                text.child(match label.is_empty() {
                    true => div().child("An empty text"),
                    false => self.code(label),
                })
                .children(value)
                .children(it.description.as_deref().map(quiet))
            }
            None => text.child(if choice == 0 { "Yes" } else { "No" }),
        };
        let is_several = matches!(asked.kind, FieldKind::SeveralOf { .. });
        let mark = div()
            .flex_none()
            .size(px(14.0))
            .mt(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .rounded(px(if is_several { 3.0 } else { 7.0 }))
            .border_1()
            .border_color(colors.text_muted)
            .when(is_chosen, |it| it.child("\u{2713}"));
        let id = format!("agent-choice-{field}-{choice}");
        let hovered = colors.list_selection_background;
        div()
            .id(SharedString::from(format!("{id}-{number}")))
            .debug_selector(|| id)
            .px_2()
            .py(px(2.0))
            .flex()
            .gap_2()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(match is_at {
                true => colors.accent,
                false => gpui::transparent_black(),
            })
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .child(mark)
            .child(text)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_question))
            .on_click(cx.listener(move |this, click, _, cx| {
                if this.is_click(number, click) {
                    this.choose(field, choice, cx);
                }
            }))
            .into_any_element()
    }

    /// What the keys do in a form, now.
    pub(crate) fn keys_of_form(&self, window: &Window, cx: &gpui::App) -> Option<&'static str> {
        let filling = self.filling()?;
        Some(match (filling.field_in_use(window, cx), filling.at) {
            (None, _) => "Tab: fields. Arrows: choose. Enter: answer",
            (_, None) => "Tab: on. Shift-Tab: back. Escape: leave",
            (_, Some(_)) => "Arrows: move. Space: choose. Tab: on",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_says_what_its_title_says_is_not_said_again() {
        assert!(is_same("Files at most", "files_at-most") && is_same("userId", "User ID"));
        assert!(!is_same("Branch", "branches") && !is_same("a.b", "ab"));
        assert!(!is_same("ab", "a\u{200b}b"));
    }

    #[test]
    fn what_may_be_a_secret_is_known_by_its_words() {
        for (name, is) in [
            ("password", true),
            ("DB_PASS_WORD", true),
            ("githubToken", true),
            ("api-key", true),
            ("userKey", true),
            ("PIN", true),
            ("Verification code", true),
            ("p\u{200b}in", true),
            ("accessToken", true),
            ("Contrase\u{f1}a", true),
            ("contrasen\u{303}a", true),
            ("Contrasena", true),
            ("Credit card", true),
            ("Card number", true),
            ("Seed phrase", true),
            ("recovery_phrase", true),
            // As they look.
            ("\u{ff30}\u{ff49}\u{ff4e}", true),
            ("\u{ff30}ass\u{ff3f}word", true),
            ("p\u{430}ssw\u{43e}rd", true),
            ("\u{422}\u{43e}ken", true),
            ("max_tokens", false),
            ("Max token", false),
            ("Tokens per answer", false),
            ("Country code", false),
            ("postal-code", false),
            ("sortKey", false),
            ("Your keyboard", false),
            ("strategy", false),
            ("keyboard", false),
            ("encoding", false),
            ("shipping", false),
        ] {
            assert_eq!(asks_secret(name, true), is, "{name}");
        }
        for (said, is) in [
            ("Write your API key here", true),
            ("The PIN of the card", true),
            ("The code we sent: a one-time passcode", true),
            ("How the code is to be written", false),
            ("Pin the versions, by their key", false),
            ("Type your PIN, or your code", true),
            ("Paste the token", true),
            ("The number on your card", true),
            ("How many tokens it may use", false),
            ("What your keyboard has", false),
        ] {
            assert_eq!(asks_secret(said, false), is, "{said}");
        }
    }
}
