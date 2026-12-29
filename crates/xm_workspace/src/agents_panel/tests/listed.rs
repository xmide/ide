//! A chat whose agent is renamed, goes and comes back in the list of agents.

use std::sync::Arc;

use gpui::RenderImage;

use super::*;
use crate::OwnerIcon;

const GONE: &str = "agent-gone";
const GOES_ON: &str = "The fake is not in the list of agents any more. This chat goes on, but it \
                       cannot be started again when it ends.";
const OVER: &str = "The fake is not in the list of agents any more. It cannot be started again.";
/// For how long an agent is not there before that is said.
const MOMENT: Duration = Duration::from_secs(2);
const LITTLE: Duration = Duration::from_millis(100);

impl Room<'_> {
    fn agents<R>(&mut self, change: impl FnOnce(&mut Agents, &mut Context<Agents>) -> R) -> R {
        let agents = self.cx.update(|_, cx| Agents::global(cx));
        let done = agents.update(self.cx, change);
        self.cx.run_until_parked();
        done
    }

    /// As when its plugin is unloaded, with all that it brought.
    pub(super) fn agent_goes(&mut self) {
        self.agents(|it, cx| it.unregister_owner("acme", cx));
    }

    pub(super) fn agent_comes(&mut self, name: &'static str) {
        let path = std::env::var("PATH").unwrap();
        self.agents(|it, cx| {
            let mut agent = agent("fake", &[]);
            agent.name = name.into();
            it.pretend(agent, found(), &path, cx);
        });
    }

    pub(super) fn lasts(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// What is said of it, which is in view. Where nothing is, it may have been before.
    pub(super) fn gone(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let said = self.chat(Chat::gone).flatten();
        assert!(said.is_none() || self.cx.debug_bounds(GONE).is_some());
        said
    }

    fn name_and_icon(&mut self) -> (String, Option<OwnerIcon>) {
        self.chat(|it| (it.name.to_string(), it.icon().cloned()))
            .unwrap()
    }
}

fn icon() -> OwnerIcon {
    let frame = image::Frame::new(image::RgbaImage::new(1, 1));
    let image = Arc::new(RenderImage::new(vec![frame]));
    OwnerIcon {
        light: image.clone(),
        dark: image,
    }
}

#[gpui::test]
fn a_chat_goes_on_without_its_agent_and_says_that_it_cannot_be_started_again(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("listed-gone", &[], cx);
    let its = icon();
    let key = agent("fake", &[]).key;
    room.agents(|it, cx| it.set_icon(key.clone(), its.clone(), cx));
    let before = ("The fake".to_owned(), Some(its.clone()));
    assert!(room.name_and_icon() == before);
    room.agent_goes();
    // Something else of the list changes meanwhile.
    room.lasts(MOMENT - LITTLE);
    room.agents(|_, cx| cx.notify());
    assert_eq!(room.gone(), None);
    room.lasts(LITTLE);
    assert_eq!(room.gone().as_deref(), Some(GOES_ON));
    // The conversation goes on, and it is the same to look at.
    room.run("say still here");
    assert!(room.copy_all().contains("still here"));
    assert!(room.name_and_icon() == before);

    // It ends: the chat stays, however it is started again.
    room.send("exit");
    room.until(ChatState::Over);
    room.until_its_code_is_said();
    assert_eq!(room.gone().as_deref(), Some(OVER));
    room.click("agent-start-again");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.start_again(cx));
    assert_eq!(room.state(), Some(ChatState::Over));
    assert!(room.copy_all().contains("still here"));

    // It is there again, under another name. The line of chats hears it from the chat.
    let heard = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = heard.clone();
    let _heard = room
        .cx
        .update(|_, cx| cx.observe(&chat, move |_, _| count.set(count.get() + 1)));
    room.agent_comes("The false");
    assert_eq!(heard.get(), 1);
    // Nor again when something else of the list changes.
    room.agents(|_, cx| cx.notify());
    assert_eq!(heard.get(), 1);
    assert_eq!(room.gone(), None);
    assert_eq!(room.name_and_icon().0, "The false");
    room.agents(|it, cx| it.set_icon(key, its.clone(), cx));
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    assert!(room.name_and_icon() == ("The false".to_owned(), Some(its)));
}

#[gpui::test]
fn nothing_is_said_of_an_agent_that_is_back_in_a_moment(cx: &mut TestAppContext) {
    let mut room = open_chat("listed-back", &[], cx);
    // Its plugin is updated, and again.
    for _ in 0..2 {
        room.agent_goes();
        room.lasts(MOMENT - LITTLE);
        room.agent_comes("The fake");
        room.lasts(LITTLE);
        assert_eq!(room.gone(), None);
    }
    room.lasts(MOMENT);
    assert_eq!(room.gone(), None);
    // All plugins are loaded again, which can take long.
    room.agents(|it, cx| it.set_plugins_loading(true, cx));
    room.agent_goes();
    room.lasts(MOMENT * 5);
    assert_eq!(room.gone(), None);
    // It is not among them.
    room.agents(|it, cx| it.set_plugins_loading(false, cx));
    room.lasts(MOMENT);
    assert_eq!(room.gone().as_deref(), Some(GOES_ON));
}

#[gpui::test]
fn one_that_is_started_again_in_that_moment_says_why_it_is_not(cx: &mut TestAppContext) {
    let mut room = open_chat("listed-again", &[], cx);
    room.send("exit");
    room.until(ChatState::Over);
    room.agent_goes();
    assert_eq!(room.gone(), None);
    room.click("agent-start-again");
    assert_eq!(room.state(), Some(ChatState::Over));
    assert_eq!(room.gone().as_deref(), Some(OVER));
    let ended = room.problem();
    assert!(!ended.contains("list"), "{ended}");
}

/// The user lets agents work there, and it is gone by then.
#[gpui::test]
fn one_that_goes_while_the_user_is_asked_is_not_started_and_says_it_once(cx: &mut TestAppContext) {
    let mut room = open("listed-asked", &[], cx);
    room.click("agent-acme-fake");
    assert_eq!(room.state(), Some(ChatState::Asking));
    room.agent_goes();
    room.lasts(MOMENT);
    assert_eq!(room.gone(), None);
    room.answer("ssh-no");
    assert_eq!(room.state(), None);
    // The answer comes before it is said.
    room.agent_comes("The fake");
    room.lasts(MOMENT);
    room.click("agent-acme-fake");
    room.agent_goes();
    room.answer("ssh-yes");
    room.until(ChatState::Over);
    assert_eq!(room.problem(), "The fake was not started.");
    assert_eq!(room.gone().as_deref(), Some(OVER));
}

/// One of the user's own keeps its key, so it is known that it is the same.
#[gpui::test]
fn the_name_of_one_that_the_user_renames_is_followed(cx: &mut TestAppContext) {
    let mut room = open("listed-renamed", &[], cx);
    room.trust();
    let from = agent("fake", &[]).key;
    let key = room.agents(|it, cx| it.duplicate(&from, cx)).unwrap();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.start(key.clone(), crate::agent_chat::Aim::New, cx);
    });
    room.agents(|it, cx| it.rename(&key, "Mine", cx)).unwrap();
    assert_eq!(room.name_and_icon().0, "Mine");
    room.agents(|it, cx| it.remove_own(&key, cx)).unwrap();
    room.lasts(MOMENT);
    let said = room.gone().unwrap();
    assert!(said.starts_with("Mine is not in the list"), "{said}");
}
