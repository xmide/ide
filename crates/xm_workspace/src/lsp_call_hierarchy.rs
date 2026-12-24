//! The call hierarchy: what calls the function at the cursor, or what it calls, as a tree
//! that grows where the user opens it.
//!
//! Show Call Hierarchy asks the first language server of the file that gives one what the
//! name at the cursor is (`textDocument/prepareCallHierarchy`). What it answers are the
//! roots of the tree, and the calls of the first are asked for at once; those of any other
//! node only when it is opened ([`Workspace::ask_calls`]), each with the item as the
//! server gave it. The tree is of the calls made to each node, or of those each makes:
//! changing that starts again from the roots. It stays until the next question, and is
//! shown by the Hierarchy panel (`call_hierarchy_panel.rs`).
//!
//! Show Type Hierarchy makes the same tree of types ([`HierarchyKind::Types`]): of those
//! made from each node, or of those it is made from, asked in the same way.

use std::path::PathBuf;

use gpui::{Context, Entity, SharedString, Window};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::lsp_types::Position;
use xm_lsp::{
    HierarchyItem, PositionEncoding, calls, hierarchy_items, provides_call_hierarchy,
    provides_type_hierarchy,
};

use crate::call_hierarchy_panel::CallHierarchyPanel;
use crate::lsp_definition::Definition;
use crate::{Notification, NotificationLevel, Workspace, notify};

/// What a tree is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HierarchyKind {
    /// Functions, and the calls between them.
    Calls,
    /// Types, and which are made from which.
    Types,
}

impl HierarchyKind {
    /// What the feature is called.
    fn title(self) -> &'static str {
        match self {
            Self::Calls => "Call Hierarchy",
            Self::Types => "Type Hierarchy",
        }
    }

    /// What a node is one of, for the user.
    fn word(self) -> &'static str {
        match self {
            Self::Calls => "call",
            Self::Types => "type",
        }
    }

    /// The two ways a tree can be, for the user, before the name of its root: the one
    /// that is `incoming` first.
    pub(crate) fn ways(self) -> [&'static str; 2] {
        match self {
            Self::Calls => ["Calls to", "Calls from"],
            Self::Types => ["Subtypes of", "Supertypes of"],
        }
    }

    /// What the server is asked for the roots, and for what is under a node.
    fn prepare(self) -> &'static str {
        match self {
            Self::Calls => "textDocument/prepareCallHierarchy",
            Self::Types => "textDocument/prepareTypeHierarchy",
        }
    }

    fn method(self, incoming: bool) -> &'static str {
        match (self, incoming) {
            (Self::Calls, true) => "callHierarchy/incomingCalls",
            (Self::Calls, false) => "callHierarchy/outgoingCalls",
            (Self::Types, true) => "typeHierarchy/subtypes",
            (Self::Types, false) => "typeHierarchy/supertypes",
        }
    }
}

/// What is known of the calls of a node, or of the types under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Calls {
    /// Nobody asked: the user has not opened it.
    Unasked,
    /// The server was asked and has not answered.
    Asking,
    /// The nodes that are its calls, in the order of the server; none, for a server that
    /// refused too.
    Known(Vec<usize>),
}

/// A function of the tree.
pub(crate) struct CallNode {
    pub(crate) item: HierarchyItem,
    /// How far from a root: 0 for one.
    pub(crate) depth: usize,
    /// Where choosing it goes: for a root, its name; for a call, where it is written,
    /// which is in the file of whichever of the two calls the other.
    pub(crate) site: (PathBuf, Position),
    pub(crate) calls: Calls,
}

/// What Show Call Hierarchy last found.
pub(crate) struct CallHierarchy {
    /// Which tree it is: another for each question, and each time the direction changes.
    pub(crate) serial: u64,
    pub(crate) kind: HierarchyKind,
    /// Whether the tree is of the calls made to each node, and not of those it makes; or
    /// of the types made from each node, and not of those it is made from.
    pub(crate) incoming: bool,
    /// The server that was asked, by the start of this workspace it was, and its units.
    server: u64,
    encoding: PositionEncoding,
    /// The roots come first, in the order of the server; then the calls, as they came.
    pub(crate) nodes: Vec<CallNode>,
}

impl CallHierarchy {
    fn roots(&self) -> std::ops::Range<usize> {
        let roots = self.nodes.iter().take_while(|node| node.depth == 0);
        0..roots.count()
    }

    /// The nodes to show, from the top: every root, and under each node that is not
    /// `closed` the calls that are known of it.
    pub(crate) fn rows(&self, closed: &dyn Fn(usize) -> bool) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut left: Vec<usize> = self.roots().rev().collect();
        while let Some(node) = left.pop() {
            rows.push(node);
            if let (Calls::Known(calls), false) = (&self.nodes[node].calls, closed(node)) {
                left.extend(calls.iter().rev());
            }
        }
        rows
    }
}

fn tell(
    kind: HierarchyKind,
    level: NotificationLevel,
    text: impl Into<SharedString>,
    cx: &mut gpui::App,
) {
    notify(Notification::new(level, kind.title(), text), cx);
}

impl Workspace {
    /// What Show Call Hierarchy last found, which the Call Hierarchy panel shows.
    pub(crate) fn call_hierarchy(&self) -> Option<&CallHierarchy> {
        self.call_hierarchy.as_ref()
    }

    /// Asks the first language server that has the file of `editor` open, and gives the
    /// hierarchy of `kind`, what the name at `place` (an offset of the text) is. What it
    /// answers becomes the tree, in the direction the one of that kind before had, and
    /// the calls of its first root are asked for; or the user is told that there is
    /// nothing to show calls of there, and so is told if no server of the file gives that
    /// hierarchy.
    pub(crate) fn request_hierarchy(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        kind: HierarchyKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The server must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let mut unable = None;
        let able = self.language_servers.iter().find_map(|running| {
            let open = running
                .documents
                .iter()
                .find(|open| open.path == file.path)?;
            let server = running.server.as_ref()?;
            let capabilities = server.capabilities()?;
            let provides = match kind {
                HierarchyKind::Calls => provides_call_hierarchy(capabilities),
                HierarchyKind::Types => server
                    .raw_capabilities()
                    .is_some_and(provides_type_hierarchy),
            };
            if !provides {
                unable.get_or_insert(running.declared.owner_name.clone());
                return None;
            }
            Some((running.serial, server, open, capabilities))
        });
        let Some((serial, server, open, capabilities)) = able else {
            let text = match unable {
                Some(name) => {
                    let word = kind.word();
                    format!("The language server of {name} does not give the {word} hierarchy.")
                }
                None => "No language server is ready for this file.".into(),
            };
            return tell(kind, NotificationLevel::Warning, text, cx);
        };
        let encoding = PositionEncoding::chosen(capabilities);
        let params = json!({
            "textDocument": {"uri": open.synced.uri()},
            "position": encoding.position(open.synced.text(), place),
        });
        // The answer comes on a thread of the server's; a refusal is nothing found.
        let (sender, answer) = async_channel::bounded(1);
        server.request(kind.prepare(), params, move |answer| {
            let items = answer.map(|answer| hierarchy_items(&answer));
            let _ = sender.send_blocking(items.unwrap_or_default());
        });
        cx.spawn_in(window, async move |this, cx| {
            let items = answer.recv().await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if items.is_empty() {
                    let text = format!("Nothing here to show the {}s of.", kind.word());
                    return tell(kind, NotificationLevel::Info, text, cx);
                }
                let before = this.call_hierarchy.as_ref();
                let same = before.filter(|before| before.kind == kind);
                let incoming = same.is_none_or(|before| before.incoming);
                let hierarchy = CallHierarchy {
                    serial: before.map_or(0, |before| before.serial) + 1,
                    kind,
                    incoming,
                    server: serial,
                    encoding,
                    nodes: items.into_iter().map(root).collect(),
                };
                this.call_hierarchy = Some(hierarchy);
                this.ask_calls(0, cx);
                this.show_call_hierarchy(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the server for the calls of a node of the tree, unless it was asked already:
    /// those made to it, or those it makes, as the tree is. They become nodes under it.
    pub(crate) fn ask_calls(&mut self, node: usize, cx: &mut Context<Self>) {
        let Some(hierarchy) = self.call_hierarchy.as_mut() else {
            return;
        };
        let (serial, incoming) = (hierarchy.serial, hierarchy.incoming);
        let kind = hierarchy.kind;
        let asked = hierarchy.nodes.get_mut(node);
        let Some(asked) = asked.filter(|asked| asked.calls == Calls::Unasked) else {
            return;
        };
        let mut servers = self.language_servers.iter();
        let server = servers.find(|running| running.serial == hierarchy.server);
        let Some(server) = server.and_then(|running| running.server.as_ref()) else {
            // It is gone, and its tree stays as far as it got.
            asked.calls = Calls::Known(Vec::new());
            return cx.notify();
        };
        asked.calls = Calls::Asking;
        let method = kind.method(incoming);
        let (sender, answer) = async_channel::bounded(1);
        server.request(method, json!({"item": asked.item.raw}), move |answer| {
            let found = answer.map(|answer| match kind {
                HierarchyKind::Calls => calls(&answer, incoming),
                // A type is nowhere but where it is.
                HierarchyKind::Types => {
                    let types = hierarchy_items(&answer).into_iter();
                    types.map(|item| (item, Vec::new())).collect()
                }
            });
            let _ = sender.send_blocking(found.unwrap_or_default());
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = answer.recv().await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                // Another tree since, and the answer is about nothing that is shown.
                let hierarchy = this.call_hierarchy.as_mut();
                let Some(hierarchy) = hierarchy.filter(|it| it.serial == serial) else {
                    return;
                };
                let (depth, file) = {
                    let asked = &hierarchy.nodes[node];
                    (asked.depth + 1, asked.item.path.clone())
                };
                let first = hierarchy.nodes.len();
                for (item, written) in found {
                    // A call is written in the file of the one that makes it.
                    let file = if incoming {
                        item.path.clone()
                    } else {
                        file.clone()
                    };
                    let site = match written.first() {
                        Some(written) => (file, written.start),
                        None => (item.path.clone(), item.place),
                    };
                    hierarchy.nodes.push(CallNode {
                        item,
                        depth,
                        site,
                        calls: Calls::Unasked,
                    });
                }
                let calls = (first..hierarchy.nodes.len()).collect();
                hierarchy.nodes[node].calls = Calls::Known(calls);
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes the tree one of the calls made to each node, if `incoming`, or of those each
    /// makes: from its roots again, the calls of the first being asked for.
    pub(crate) fn set_call_direction(&mut self, incoming: bool, cx: &mut Context<Self>) {
        let hierarchy = self.call_hierarchy.as_mut();
        let Some(hierarchy) = hierarchy.filter(|it| it.incoming != incoming) else {
            return;
        };
        hierarchy.incoming = incoming;
        hierarchy.serial += 1;
        let roots = hierarchy.roots().count();
        hierarchy.nodes.truncate(roots);
        for root in &mut hierarchy.nodes {
            root.calls = Calls::Unasked;
        }
        self.ask_calls(0, cx);
        cx.notify();
    }

    /// Shows where a node of the tree is: the name of a root, or where a call is written,
    /// in its file, in its tab if it has one, with the cursor on it.
    pub(crate) fn go_to_call(&mut self, node: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hierarchy) = self.call_hierarchy.as_ref() else {
            return;
        };
        let Some(node) = hierarchy.nodes.get(node) else {
            return;
        };
        let place = Definition {
            path: node.site.0.clone(),
            position: node.site.1,
            encoding: hierarchy.encoding,
        };
        self.go_to_definition(&place, window, cx);
    }

    /// Brings the panel that shows the tree before the user.
    fn show_call_hierarchy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_bottom_panel(&CallHierarchyPanel::ID.into(), window, cx);
    }
}

fn root(item: HierarchyItem) -> CallNode {
    CallNode {
        site: (item.path.clone(), item.place),
        item,
        depth: 0,
        calls: Calls::Unasked,
    }
}
