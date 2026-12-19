//! The symbols of the project by name: every ready language server that looks for them
//! is asked, and what they find is kept together for whoever shows it.
//!
//! Each server's answer joins the rest as it comes: one that is slow, fails or never
//! answers does not keep the others' symbols waiting. Asking again forgets what was found,
//! and an answer to an earlier question is dropped when it comes.

use std::path::PathBuf;

use gpui::Context;
use serde_json::json;
use xm_lsp::lsp_types::{Position, SymbolKind};
use xm_lsp::{PositionEncoding, provides_workspace_symbols, workspace_symbols};

use crate::Workspace;
use crate::language_servers::LanguageServerState;

/// A symbol a language server found in the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// What it is in (a type, a module), if the server says.
    pub container: Option<String>,
    pub path: PathBuf,
    /// Where in the file, in the units of the server that found it: its `encoding`. `None`
    /// if the server says only the file.
    pub position: Option<Position>,
    pub encoding: PositionEncoding,
}

/// What was last asked for, and what came of it.
#[derive(Default)]
pub(crate) struct ProjectSymbols {
    query: String,
    /// Which question this is, to tell its answers from those to an earlier one.
    asked: u64,
    /// How many servers have not answered yet.
    waiting: usize,
    found: Vec<ProjectSymbol>,
}

impl Workspace {
    /// Asks every ready language server that looks for symbols for those of its project
    /// whose name fits `query`, as the server understands that. What was found for an
    /// earlier question is forgotten. Nobody is asked for an empty query. Whoever observes
    /// the workspace is notified as answers come.
    pub fn ask_project_symbols(&mut self, query: &str, cx: &mut Context<Self>) {
        let asked = self.project_symbols.asked + 1;
        self.project_symbols = ProjectSymbols {
            query: query.to_owned(),
            asked,
            ..ProjectSymbols::default()
        };
        cx.notify();
        if query.is_empty() {
            return;
        }
        for running in &self.language_servers {
            let (LanguageServerState::Ready, Some(server)) = (running.state, &running.server)
            else {
                continue;
            };
            let capabilities = server.capabilities();
            let Some(capabilities) = capabilities.filter(|it| provides_workspace_symbols(it))
            else {
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            // The answer comes on a thread of the server's; a refusal is nothing found.
            let (sender, answer) = async_channel::bounded(1);
            server.request("workspace/symbol", json!({"query": query}), move |answer| {
                let _ = sender.send_blocking(answer.map(workspace_symbols).unwrap_or_default());
            });
            self.project_symbols.waiting += 1;
            cx.spawn(async move |this, cx| {
                // A server that went away answers nothing.
                let found = answer.recv().await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    let symbols = &mut this.project_symbols;
                    if symbols.asked != asked {
                        return;
                    }
                    symbols.waiting -= 1;
                    for symbol in found {
                        let symbol = ProjectSymbol {
                            name: symbol.name,
                            kind: symbol.kind,
                            container: symbol.container,
                            path: symbol.path,
                            position: symbol.position,
                            encoding,
                        };
                        // Two servers may know the same symbol.
                        if !symbols.found.contains(&symbol) {
                            symbols.found.push(symbol);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// What the servers found so far for [`Self::project_symbols_query`], in the order the
    /// answers came, each in the order of its server.
    pub fn project_symbols(&self) -> &[ProjectSymbol] {
        &self.project_symbols.found
    }

    /// What was last asked for with [`Self::ask_project_symbols`].
    pub fn project_symbols_query(&self) -> &str {
        &self.project_symbols.query
    }

    /// Whether some server asked has not answered yet.
    pub fn project_symbols_pending(&self) -> bool {
        self.project_symbols.waiting > 0
    }
}
