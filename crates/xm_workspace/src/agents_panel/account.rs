//! The account of the user with the agent of a chat, over the box of the prompt: whether they are
//! signed in, as the agent said it last, the ways to sign in that it offers, and signing out.
//!
//! It is there when the agent says that the user has to sign in, and when they ask for it, with
//! the button beside the name of the agent. The names of the ways and what is said of them are
//! the agent's, and are quoted apart. A click counts as in a question (`agent_question.rs`): not
//! in the first half second, nor the rest of a double click, nor one that brings the window to
//! the front.

use std::time::{Duration, Instant};

use gpui::{
    ClickEvent, Context, Div, MouseDownEvent, SharedString, Stateful, Window, div, prelude::*, px,
};
use xm_agents::{Accounts, Auth, AuthKind, AuthMethod, AuthWork, SignedIn};
use xm_theme::ThemeColors;

use super::AgentsPanel;
use crate::agent_chat::{AgentChat, Chat, Login, Problem};
use crate::agent_request::one_line;
use crate::agents::shown_name;
use crate::shown_folder::shortened;

/// How long what is offered is there before a click counts.
const NOT_YET: Duration = Duration::from_millis(500);
/// How many ways are shown, and how much of what the agent says of each, in letters.
const WAYS: usize = 20;
const NAME_LENGTH: usize = 80;
const DESCRIPTION_LENGTH: usize = 200;

/// The account as it is shown.
#[derive(Default)]
pub(super) struct Account {
    is_open: bool,
    /// The chat, and what is known in it that opens this by itself or closes it when it changes:
    /// what the agent said, whether its login program is over, and how many times it signed the
    /// user in and refused them.
    known: (u64, SignedIn, bool, usize, usize),
    /// The chat, how far its login program is, whether the user is signed in and the ways to sign
    /// in, that are shown, and since when.
    pub shown: Option<(u64, Login, SignedIn, Vec<String>)>,
    since: Option<Instant>,
    /// Whether the button of the mouse went down when a click counts.
    is_pressed: bool,
}

/// A push button for where there is little room.
fn small(button: Div) -> Div {
    button.h(px(20.0)).px(px(8.0)).text_size(px(11.0))
}

/// Whether the user is signed in to the agent called `name`, in words.
pub(crate) fn signed_in_in_words(said: SignedIn, name: &str) -> String {
    match said {
        SignedIn::Yes => format!("Signed in, as {name} said last."),
        SignedIn::No => format!("Not signed in, as {name} said last."),
        SignedIn::NotNeeded => format!("{name} says that it needs no account."),
        SignedIn::Unknown => {
            format!("Whether you are signed in is not known: {name} did not say.")
        }
    }
}

/// The accounts that the user is signed in to an agent with, each in a line: the words of the agent,
/// to be drawn apart from those of xmide.
pub(crate) fn accounts_in_words(accounts: &Accounts) -> Vec<String> {
    let in_words = |it: &xm_agents::Account| {
        let more = [&it.email, &it.organization, &it.name, &it.description];
        let all = [&it.label].into_iter().chain(more.into_iter().flatten());
        let all = all.map(|it| shortened(&shown_name(it), NAME_LENGTH));
        all.collect::<Vec<_>>().join(" \u{b7} ")
    };
    accounts.all().iter().map(in_words).collect()
}

impl Account {
    /// Has what is known now. Whether it is shown for this chat.
    fn follow(&mut self, chat: &Chat) -> bool {
        let said = chat.auth().map(Auth::said).unwrap_or_default();
        let is_over = matches!(chat.login(), Login::Failed | Login::Done);
        let (number, was_said, was_over, sign_ins, was_refused) = self.known;
        let refusals = chat.auth().map_or(0, Auth::refusals);
        self.known = (chat.number, said, is_over, chat.sign_ins, refusals);
        // Nothing else that the agent says closes it: the user may be about to use it.
        let is_another = number != chat.number || sign_ins != chat.sign_ins;
        let ends = is_over && (is_another || !was_over);
        let is_out = said == SignedIn::No && (is_another || was_said != said)
            || refusals
                > if number == chat.number {
                    was_refused
                } else {
                    0
                };
        self.is_open = ends || is_out || (self.is_open && !is_another);
        self.is_open || chat.is_at_account()
    }

    /// Whether it was drawn last for the chat that is seen.
    pub(super) fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// How it goes, in the words of xmide.
    pub(super) fn in_words(chat: &Chat, name: &str) -> String {
        let auth = chat.auth();
        match (auth.and_then(Auth::work), chat.login()) {
            (Some(AuthWork::SigningIn), _) if chat.waiting() == 0 => {
                format!("{name} is signing you in: go on where it asks you to, as in your browser.")
            }
            (Some(AuthWork::SigningIn), _) => format!("{name} is signing you in."),
            (Some(AuthWork::SigningOut), _) => format!("{name} is signing you out."),
            (None, Login::Going) => {
                "You are asked about it, or sign in in a terminal: close that to give up.".into()
            }
            (None, Login::Done) if chat.is_agent_gone() => format!(
                "You signed in, but {name} would have to be started again to know it, and cannot be."
            ),
            (None, Login::Done) => format!(
                "You signed in. {name} has to be started again to know it, which ends this chat."
            ),
            _ => signed_in_in_words(auth.map(Auth::said).unwrap_or_default(), name),
        }
    }

    /// Why the user was not signed in, or out, when they last tried.
    fn failure(chat: &Chat, name: &str) -> Option<Problem> {
        if chat.is_at_account() {
            return None;
        }
        if chat.login() == Login::Failed {
            return Some(
                "Signing in in the terminal did not end well, or it was closed."
                    .to_owned()
                    .into(),
            );
        }
        let (work, error) = chat.auth()?.failure()?;
        let text = match work {
            AuthWork::SigningIn => format!("{name} did not sign you in."),
            AuthWork::SigningOut => format!("{name} did not sign you out."),
        };
        Some(Problem::said(text, &error.to_string()))
    }
}

impl AgentsPanel {
    /// The button that shows the account and hides it, if there is something to do with it.
    pub(super) fn render_account_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.chat.read(cx).chat()?;
        if chat.ways_in().is_empty() && !chat.can_sign_out() {
            return None;
        }
        let button = small(xm_theme::button(false, cx))
            .id("agent-account")
            .debug_selector(|| "agent-account".into())
            .child("Account");
        Some(button.on_click(cx.listener(|this, _, _, cx| {
            this.account.is_open = !this.account.is_open;
            if this.account.is_open {
                this.chat.update(cx, |it, _| it.ask_auth_status());
            }
            cx.notify();
        })))
    }

    /// `button`, which does this for a click that counts.
    fn when_meant(
        button: Stateful<Div>,
        cx: &Context<Self>,
        act: impl Fn(&mut AgentChat, &mut Window, &mut Context<AgentChat>) + 'static,
    ) -> Stateful<Div> {
        button.on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
            if this.account.is_pressed && click.click_count() == 1 {
                this.chat.update(cx, |it, cx| act(it, window, cx));
            }
        }))
    }

    pub(super) fn render_account(
        &mut self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let chat = self.chat.read(cx).chat();
        let Some(chat) = chat.filter(|it| self.account.follow(it)) else {
            self.account.shown = None;
            return None;
        };
        let (number, name) = (chat.number, shown_name(&chat.name));
        let is_going = chat.is_at_account();
        // It is under this, and needs the room: then this is one line.
        let is_asked = is_going && chat.waiting() > 0;
        let all = match is_going {
            true => Vec::new(),
            false => chat.ways_in(),
        };
        let ways: Vec<AuthMethod> = all.iter().take(WAYS).map(|it| (*it).clone()).collect();
        let more = all.len() - ways.len();
        // In view however many they are.
        let replaced = chat.login_replaced_in_words().filter(|_| !ways.is_empty());
        let replaced = replaced.map(|it| {
            let line = div().debug_selector(|| "agent-login-replaced".into());
            let line = line.border_t_1().border_color(colors.surface_border);
            line.flex_none().px_2().py_1().child(it)
        });
        let ids = ways.iter().map(|it| it.id.clone()).collect();
        let said = chat.auth().map(Auth::said).unwrap_or_default();
        let shown = (number, chat.login(), said, ids);
        if self.account.shown.as_ref() != Some(&shown) {
            self.account.shown = Some(shown);
            self.account.since = Some(cx.background_executor().now());
        }
        type Act = fn(&mut AgentChat, &mut Context<AgentChat>);
        let is_out = chat.auth().map(Auth::said) == Some(SignedIn::No);
        let action = if chat.auth().is_some_and(|it| it.work().is_some()) {
            Some(("agent-stop-auth", "Stop", AgentChat::stop_auth as Act))
        } else if chat.login() == Login::Done && !chat.is_agent_gone() {
            Some((
                "agent-account-again",
                "Start Again",
                AgentChat::start_again as Act,
            ))
        } else if chat.can_sign_out() && !is_out && !chat.is_at_account() {
            Some((
                "agent-sign-out",
                "Sign Out...",
                AgentChat::ask_to_sign_out as Act,
            ))
        } else {
            None
        };
        let said = Account::in_words(chat, &name);
        let failure = Account::failure(chat, &name).map(|problem| {
            let its = problem.said.map(|it| self.quoted(colors).child(it));
            let text = div().text_color(colors.notification_error);
            div().child(text.child(problem.text)).children(its)
        });

        // Over the ways, which can be so many that they scroll.
        let action = action.map(|(id, label, act)| {
            let button = xm_theme::button(false, cx);
            let button = if is_asked { small(button) } else { button };
            let button = button.id(id).child(label);
            let button = button.debug_selector(|| id.into());
            Self::when_meant(button, cx, move |it, _, cx| act(it, cx))
        });
        // While it goes on, what stops it is beside that, and in view however low the window is.
        let said = match is_going {
            true => {
                let said = div().flex_1().min_w_0().child(said);
                let line = div().flex().items_center().gap_1();
                line.child(said).children(action)
            }
            false => {
                let action = action.map(|it| div().mt_1().flex().child(it));
                div().child(said).children(action)
            }
        };
        let offered = (!ways.is_empty()).then(|| {
            let text = format!("{name} offers these ways to sign in:");
            div().text_color(colors.text_muted).child(text)
        });
        let ways = ways.into_iter().enumerate();
        let ways: Vec<_> = ways
            .map(|(at, it)| self.render_way(number, at, it, colors, cx))
            .collect();
        let block = div()
            .id("agent-account-ways")
            .max_h(px(260.0))
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .when(!is_asked, |it| it.p_2())
            .child(said)
            .children(failure)
            .children(offered)
            .children(ways)
            .children((more > 0).then(|| format!("{more} more are not shown.")));
        let block = div()
            .id("agent-account-block")
            .debug_selector(|| "agent-account-block".into())
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let now = cx.background_executor().now();
                let is_new = |it: Instant| now.duration_since(it) < NOT_YET;
                let account = &mut this.account;
                account.is_pressed = !account.since.is_none_or(is_new) && !event.first_mouse;
                // The keyboard stays where the user writes.
                window.prevent_default();
            }))
            .mx_3()
            .mt_2()
            .map(|it| match is_going {
                true => it.flex_none(),
                false => it.min_h_0(),
            })
            .flex()
            .flex_col()
            .when(!is_asked, |it| {
                it.rounded(xm_theme::CONTROL_RADIUS)
                    .border_1()
                    .border_color(colors.surface_border)
            })
            .child(block)
            .children(replaced);
        Some(block)
    }

    /// The font and the ground of what the agent says.
    pub(super) fn quoted(&self, colors: &ThemeColors) -> Div {
        div()
            .mt_1()
            .p_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .bg(colors.input_background)
            .text_color(colors.text_muted)
            .font_family(self.code_font.clone())
    }

    /// A way to sign in, the one at this place, which signs in with a click.
    fn render_way(
        &self,
        chat: u64,
        at: usize,
        way: AuthMethod,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let does = match way.kind {
            AuthKind::Terminal { .. } => "In a terminal. You see what is run first",
            _ => "The agent does it itself",
        };
        let its = |text: &str, most| SharedString::from(one_line(text, most).0);
        let description = way.description.as_deref();
        let description =
            description.map(|it| self.quoted(colors).child(its(it, DESCRIPTION_LENGTH)));
        let hovered = colors.list_selection_background;
        let (method, name) = (way.id, way.name);
        let way = div()
            // One pressed in a chat and released in the next is of neither.
            .id(SharedString::from(format!(
                "agent-way-{chat}-{at}-{method}"
            )))
            .debug_selector(|| format!("agent-way-{at}"))
            .flex_none()
            .px_2()
            .py_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(colors.surface_border)
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .child(div().text_color(colors.text_muted).child(does))
            .child(
                div()
                    .font_family(self.code_font.clone())
                    .child(its(&name, NAME_LENGTH)),
            )
            .children(description);
        Self::when_meant(way, cx, move |it, window, cx| {
            it.sign_in(&method, window, cx)
        })
    }

    /// Writes a prompt again that was refused, before what is written by now, once what is sent is
    /// out of the box. Not the text if what is there starts with it: it was written there before,
    /// and the user goes on with it.
    pub(super) fn write_unsent(&mut self, cx: &mut Context<Self>) {
        if self.waiting.is_sending {
            return;
        }
        let unsent = self.chat.update(cx, |it, _| it.take_unsent());
        let Some((mut text, pictures)) = unsent else {
            return;
        };
        self.attached.put_back(pictures.into_iter().map(Into::into));
        let prompt = self.prompt.read(cx);
        let written = prompt.buffer().text();
        if written.starts_with(&text) {
            return;
        }
        if !written.is_empty() {
            text.push_str("\n\n");
            // Enter may be on its way, for what is there alone.
            self.waiting.came_back = Some(cx.background_executor().now());
        }
        let document = prompt.document().clone();
        document.update(cx, |it, cx| it.replace(&[(0..0, &text)], cx));
    }
}
