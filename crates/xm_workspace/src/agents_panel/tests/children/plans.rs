//! How far the plan of a subagent is, and that of the chat, on the cards and in the list.

use super::choosing::HALF_SECOND;
use super::*;
use crate::agents_panel::tests::plans::plan;

type Bounds = gpui::Bounds<Pixels>;

const LEFT: &str = "1 of 3 done, not finished";

/// The line of a script with which a subagent says its plan.
fn plan_of(id: &str, states: &str) -> String {
    plan(states).replacen("update", &format!("in {id}"), 1)
}

impl Room<'_> {
    /// Of the chat first, and then of each subagent.
    fn plans(&mut self) -> Vec<Option<String>> {
        self.cx.run_until_parked();
        let read = |it: &Chat| {
            let its = it.subagents().iter().map(|its| it.plan_of(Some(its)));
            std::iter::once(it.plan_of(None)).chain(its).collect()
        };
        self.chat(read).unwrap()
    }

    /// What is beside the pointer at the card of the subagent `at`, or of the chat: whether it says
    /// whose it is, and how it goes.
    fn beside_card(&mut self, at: Option<usize>) -> (bool, String) {
        let tree = self.tree();
        let key = self.chat(|it| at.map(|at| it.subagents()[at].key)).unwrap();
        let whole = tree.read_with(self.cx, |it, cx| it.whole(it.card_of(key), cx));
        let whole = whole.unwrap();
        (whole.over.is_some(), whole.state)
    }
}

fn some(all: &[Option<&str>]) -> Vec<Option<String>> {
    all.iter().map(|it| it.map(Into::into)).collect()
}

#[gpui::test]
fn each_says_how_far_its_own_plan_is(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-own", &[], cx);
    let goes = |id, state| named(id, id, state);
    let start = goes("a", "running") + &told("a", "b", json!({"title": "b"})) + &goes("c", "idle");
    room.open_tree(&start);
    assert_eq!(room.plans(), some(&[None; 4]));
    assert!(!room.is_drawn("agent-card-plan-0") && !room.is_drawn("agent-card-plan-chat"));
    assert!(!room.beside_card(Some(0)).1.contains("plan"));
    // Nothing is summed: the one over it has none.
    room.does(&plan_of("b", "x>."));
    // Whether it goes on is not known, so it is not said that it was left.
    assert_eq!(room.plans(), some(&[None, None, Some("1 of 3 done"), None]));
    room.does(&(plan_of("a", "xx.") + &plan_of("c", "x>.")));
    let of_c = Some(LEFT);
    let (of_a, of_b) = (Some("2 of 3 done"), Some("1 of 3 done"));
    assert_eq!(room.plans(), some(&[None, of_a, of_b, of_c]));
    // A shorter one, which is all done, and one that is emptied.
    room.does(&(plan_of("a", "xx") + &plan_of("b", "")));
    assert_eq!(room.plans()[1..3], some(&[Some("2 of 2 done"), None]));
    assert!(room.is_drawn("agent-card-plan-0"));
    // It ended with it, and begins something else.
    room.does(&goes("a", "idle"));
    assert_eq!(room.plans()[1], Some("2 of 2 done".into()));
    room.does(&goes("a", "running"));
    assert_eq!(room.plans()[1], None);
    room.does(&plan_of("a", "."));
    assert_eq!(room.plans()[1], Some("0 of 1 done".into()));

    // That of the chat, which lasts as long as its turn.
    room.does(
        &(goes("a", "idle") + &told("a", "b", json!({"state": {"state": "idle"}})) + &plan("x.>")),
    );
    assert_eq!(
        room.plans()[..2],
        some(&[of_c, Some("0 of 1 done, not finished")])
    );
    assert!(room.is_drawn("agent-card-plan-chat"));
    room.does("say Nothing to plan.");
    assert_eq!(room.plans()[0], None);
    remove_machine(&room.folder.0);
}

/// Has a chat that works do these lines, and says how often it was drawn again for them alone.
fn news_of(name: &str, lines: &str, cx: &mut TestAppContext) -> (usize, Vec<Option<String>>) {
    let mut room = open_chat(name, &[], cx);
    room.does(&(named("a", "a", "running") + &plan_of("a", "x..")));
    // It goes on with the lines when it is told to stop, and says nothing else.
    let end = json!({"sessionUpdate": "agent_message_chunk", "messageId": "m",
        "content": {"type": "text", "text": "x"}});
    let entries = |it: &Chat| it.session().unwrap().conversation().entries().len();
    let had = room.chat(entries);
    let had = had.unwrap();
    room.start_doing(&format!(
        "say start\nstubborn\nhold\n{lines}in a {end}\nhold"
    ));
    let written = |it: &Chat| it.length_of_subagents();
    let before = room.chat(written).unwrap();
    // What was sent, and the start of the answer.
    room.until_chat("the start", |it| entries(it) == had + 2);
    let news = Rc::new(Cell::new(0));
    let count = news.clone();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, AgentChat::stop);
    room.cx.update(|_, cx| {
        cx.observe(&chat, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    room.until_chat("the end", |it| it.length_of_subagents() > before);
    room.cx.run_until_parked();
    let plans = room.plans();
    remove_machine(&room.folder.0);
    (news.get(), plans)
}

#[gpui::test]
fn the_same_plan_draws_nothing_again(cx: &mut TestAppContext) {
    let same = plan_of("a", "x>.") + &plan_of("a", ".x.");
    let (news, plans) = news_of("plans-same", &same, cx);
    assert_eq!((news, plans[1].as_deref()), (0, Some("1 of 3 done")));
}

#[gpui::test]
fn another_plan_is_drawn(cx: &mut TestAppContext) {
    let (news, plans) = news_of("plans-other", &plan_of("a", "xx."), cx);
    assert_eq!((news, plans[1].as_deref()), (1, Some("2 of 3 done")));
}

#[gpui::test]
fn the_plan_of_the_chat_is_followed_while_a_subagent_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-read", &[], cx);
    room.open_tree(&(named("a", "a", "running") + &plan("x..")));
    let key = room.chat(|it| it.subagents()[0].key);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.open_subagent(key, cx));
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    room.start_doing(&format!("{}ask {ask}", plan("xx.")));
    room.until_chat("the plan", |it| {
        it.plan_of(None).as_deref() == Some("2 of 3 done")
    });
    assert!(room.is_drawn("agent-card-plan-chat"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_card_has_it_where_it_has_room_and_else_beside_the_pointer(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-sizes", &[], cx);
    // The smallest before there is any, as what was drawn once is still told of.
    room.open_tree("nothing");
    room.types("cmd-- cmd--");
    let what = json!({"description": "Looks at it ".repeat(20)});
    let of_b = json!({"title": "b", "state": {"state": "idle"}});
    let script = [
        named("a", "a", "idle"),
        told("fake-1", "a", what),
        told("a", "b", of_b),
        plan_of("a", "x>."),
        plan("x.>"),
    ];
    room.does(&script.concat());
    let said = format!("Its plan: {LEFT}.");
    let (its, of_chat) = ("agent-card-plan-0", "agent-card-plan-chat");
    assert!(!room.is_drawn(its) && !room.is_drawn(of_chat));
    for at in [Some(0), None] {
        assert!(room.beside_card(at).1.contains(&said));
    }
    // How those go that are folded has its place where there is only one.
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-0");
    room.types("cmd-+");
    assert!(room.is_drawn("agent-card-folded-0") && !room.is_drawn(its));
    assert!(room.beside_card(Some(0)).1.contains(&said));
    room.types("cmd-+");
    let (plan, folded) = (room.card(its), room.card("agent-card-folded-0"));
    assert!(plan.bottom() <= folded.top());
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-0");
    room.types("cmd--");
    for size in 1..5 {
        let names = [
            [its, "agent-card-0", "agent-card-state-0"],
            [of_chat, "agent-card-chat", "agent-card-state-chat"],
        ];
        for [plan, card, state] in names.map(|it| it.map(|it| room.card(it))) {
            // How it goes stays over it, and all of it has room.
            assert!(state.bottom() <= plan.top() + px(1.0), "{size}");
            assert!(plan.right() <= card.right() && plan.bottom() <= card.bottom());
        }
        let (plan, fold) = (room.card(its), room.card("agent-card-fold-0"));
        assert!(plan.right() <= fold.left(), "{size}");
        // That of the chat is under the line with whose it is, once there is another.
        let down = |plan: Bounds, card: Bounds| plan.top() - card.top();
        let [of_chat, its] = [
            down(room.card(of_chat), room.card("agent-card-chat")),
            down(plan, room.card("agent-card-0")),
        ];
        assert_eq!(of_chat > its + px(5.0), size > 1);
        // It is in the place of whose it is, which is beside the pointer then.
        let (is_whose_beside, beside) = room.beside_card(Some(0));
        assert!(is_whose_beside && beside.contains(&said), "{size}");
        assert_eq!(room.beside_card(Some(1)).0, size < 2);
        room.types("cmd-+");
    }
    assert!(!room.is_drawn("agent-card-whose-0") && room.is_drawn("agent-card-whose-1"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_list_says_it_beside_the_state_in_a_narrow_panel_too(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-list", &[], cx);
    let long = "A very long name of a subagent that goes on and on".repeat(3);
    let script = named("a", &long, "idle") + &plan_of("a", "x>.") + &named("b", "b", "idle");
    room.does(&script);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.click(LINE);
    let [list, row, plan, state] = [
        LIST,
        "agent-subagent-0",
        "agent-subagent-plan-0",
        "agent-subagent-state-0",
    ]
    .map(|it| room.card(it));
    assert!(plan.left() >= row.left() + px(64.0) && plan.right() <= state.left());
    assert!(state.right() <= list.right() && plan.size.width > px(100.0));
    assert!(!room.is_drawn("agent-subagent-plan-1"));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn the_numbers_have_room_in_a_row_that_is_far_in(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-far-in", &[], cx);
    let (mut script, mut over) = (String::new(), "fake-1".to_owned());
    for at in 0..6 {
        let id = format!("n{at}");
        let long = "A very long name".repeat(9);
        let goes = json!({"title": long, "state": {"state": "requires_action"}});
        script += &(told(&over, &id, goes) + &plan_of(&id, &"x.".repeat(500)));
        over = id;
    }
    room.does(&script);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.click(LINE);
    let [list, plan, state] =
        [LIST, "agent-subagent-plan-5", "agent-subagent-state-5"].map(|it| room.card(it));
    // For "500 of 1000".
    assert!(plan.size.width >= px(66.0), "{plan:?}");
    assert!(plan.right() <= state.left() && state.right() <= list.right());
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nothing_is_said_once_what_comes_is_not_kept(cx: &mut TestAppContext) {
    let mut room = open_chat("plans-full", &[], cx);
    room.open_tree(&plan("x>."));
    let line = |room: &mut Room| {
        room.panel
            .read_with(room.cx, |it, cx| it.plan_in_line(cx).is_some())
    };
    assert!(room.plans()[0].is_some() && line(&mut room));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.pretend_full(cx));
    assert!(room.plans()[0].is_none() && !line(&mut room));
    remove_machine(&room.folder.0);
}
