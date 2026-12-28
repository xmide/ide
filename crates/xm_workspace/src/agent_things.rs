//! What a click opens in the conversation with an agent: each such thing is drawn in one way.

use gpui::{ClickEvent, Context, Div, SharedString, Stateful, Window, prelude::*};

use crate::agents_panel::AgentsPanel;

impl AgentsPanel {
    /// Has a click on `it` do this. The name is of nothing else.
    pub(crate) fn thing(
        &self,
        id: String,
        it: Div,
        cx: &Context<Self>,
        does: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = SharedString::from(id);
        it.id(id.clone())
            .debug_selector(|| id.into())
            .cursor_pointer()
            .on_click(cx.listener(move |this, click, window, cx| does(this, click, window, cx)))
    }

    /// A line that opens and closes a thought, a plan or a summary.
    pub(crate) fn fold(
        &self,
        id: String,
        line: Div,
        entry: usize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.thing(id, line, cx, move |this, _, _, cx| {
            this.messages.toggle(entry);
            cx.notify();
        })
    }
}
