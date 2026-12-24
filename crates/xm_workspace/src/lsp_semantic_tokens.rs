//! Semantic highlighting: what a language server knows each word of the file of the
//! active editor to be, laid over the colours its syntax gives it.
//!
//! Each kind of token the protocol names takes a colour of the theme ([`token_colour`]):
//! one of those of the syntax, or, for a parameter, a namespace, a macro and a type
//! parameter, the one a theme may give to them alone. A word of a kind that is not of the
//! protocol keeps the colour it had. Of what else a server tells a token is, two things
//! are drawn: a name that is deprecated is struck through, whatever kind it is, and a
//! variable that is `readonly` has the colour a theme gives to those that cannot change.
//! What only some servers tell (`mutable`, of rust-analyzer) is not read.
//! The server is asked when another editor becomes the active one, a moment after its
//! text stops changing, and when the server says that its tokens are others now
//! (`workspace/semanticTokens/refresh`); one that gives up because it is still reading
//! the project is asked again a few times. Until it has answered the colours stay, and
//! the document moves them with what is typed. The setting `editor.semantic_highlighting`
//! takes them away.

use std::ops::Range;

use gpui::{Context, Entity, EntityId, Task};
use serde_json::json;
use xm_editor::{DecorationOwner, Editor, RangeDecoration, RangeStyle};
use xm_lsp::lsp_types::Position;
use xm_lsp::{
    PositionEncoding, RequestError, modifier_bit, semantic_token_modifiers, semantic_token_types,
    semantic_tokens,
};
use xm_text::SyntaxKind;
use xm_theme::{Color, SemanticKind};

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// Whose the colours are: under everything else that styles the text.
fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 0,
        name: "semantic-tokens".into(),
    }
}

/// The codes a server refuses with when it gave up an answer because its state changed
/// meanwhile (`ContentModified`), or by itself (`ServerCancelled`).
const GAVE_UP: [i64; 2] = [-32801, -32802];

/// How many times a server that gave up is asked again.
const TRIES: usize = 5;

/// The colour of a kind of token of the protocol, by its name: one a theme may give to
/// what only a server tells apart, or else one of those of the syntax. `None` for a kind
/// that is not of the protocol: it changes nothing.
pub(crate) fn token_colour(token_type: &str) -> Option<Color> {
    let of_syntax = match token_type {
        "parameter" => return Some(Color::Semantic(SemanticKind::Parameter)),
        "namespace" => return Some(Color::Semantic(SemanticKind::Namespace)),
        "macro" => return Some(Color::Semantic(SemanticKind::Macro)),
        "typeParameter" => return Some(Color::Semantic(SemanticKind::TypeParameter)),
        "comment" => SyntaxKind::Comment,
        "keyword" | "modifier" => SyntaxKind::Keyword,
        "string" | "regexp" => SyntaxKind::String,
        "number" => SyntaxKind::Number,
        "enumMember" => SyntaxKind::Constant,
        "type" | "class" | "enum" | "interface" | "struct" => SyntaxKind::Type,
        "function" | "method" => SyntaxKind::Function,
        "variable" => SyntaxKind::Variable,
        "property" | "event" => SyntaxKind::Property,
        "operator" => SyntaxKind::Operator,
        "decorator" => SyntaxKind::Attribute,
        _ => return None,
    };
    Some(Color::Syntax(of_syntax))
}

/// A word, the colour the server's answer gives it, if any, and whether it is struck
/// through.
type Token = (Range<usize>, Option<Color>, bool);

/// What is known of the tokens of the active file.
#[derive(Default)]
pub(crate) struct SemanticTokens {
    /// The active editor, the version of its document, and whether the colours are
    /// wanted, as last looked at.
    looked: Option<(EntityId, u64, bool)>,
    /// The question: it waits for the text to rest, then for the answer.
    looking: Option<Task<()>>,
    /// Whether a server was asked about what was looked at.
    asked: bool,
}

impl Workspace {
    /// Brings the colours in step with the active editor: called whenever another tab may
    /// have become the active one, or the text of an editor changed. Nothing is done while
    /// all of that is as it was.
    pub(crate) fn look_for_semantic_tokens(&mut self, cx: &mut Context<Self>) {
        let editor = self.active_editor(cx);
        let state = |editor: &Entity<Editor>| {
            let id = editor.entity_id();
            let editor = editor.read(cx);
            let version = editor.document().read(cx).version();
            (id, version, editor.options().semantic_highlighting)
        };
        let looked = editor.as_ref().map(state);
        if self.semantic_tokens.looked == looked {
            return;
        }
        let of = |looked: Option<(EntityId, u64, bool)>| looked.map(|(editor, ..)| editor);
        let same_editor = of(self.semantic_tokens.looked) == of(looked);
        self.semantic_tokens.looked = looked;
        self.semantic_tokens.looking = None;
        self.semantic_tokens.asked = false;
        let Some((editor, (.., wanted))) = editor.zip(looked) else {
            return;
        };
        let document = editor.read(cx).document().clone();
        if !wanted {
            document.update(cx, |document, cx| {
                document.set_range_decorations(owner(), Vec::new(), cx);
            });
            return;
        }
        // A closed editor is not kept, with its text, by a question about it.
        let (editor, document) = (editor.downgrade(), document.downgrade());
        self.semantic_tokens.looking = Some(cx.spawn(async move |this, cx| {
            // Another file is asked about at once; one that is being written, when it rests.
            if same_editor {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                let answer = this.ask_semantic_tokens(&editor.upgrade()?, cx);
                this.semantic_tokens.asked = answer.is_some();
                answer
            };
            let mut again = 0;
            let tokens = loop {
                let Some(answer) = this.update(cx, ask).ok().flatten() else {
                    break None;
                };
                match answer.recv().await {
                    Ok(Some(tokens)) => break Some(tokens),
                    // The server was not done with the text: a little later it may be.
                    Ok(None) if again < TRIES => {
                        again += 1;
                        cx.background_executor().timer(TYPING_PAUSE).await;
                    }
                    _ => break None,
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.semantic_tokens.looking = None;
                // Dropped with the question if anything changed since; a server that
                // refused leaves what there was.
                let asked = this.semantic_tokens.looked == looked;
                let (Some(tokens), Some(document)) = (tokens.filter(|_| asked), document.upgrade())
                else {
                    return;
                };
                let decoration = |(range, foreground, struck): Token| RangeDecoration {
                    range,
                    style: RangeStyle {
                        foreground,
                        struck,
                        ..RangeStyle::default()
                    },
                    hover: None,
                };
                let decorations = tokens.into_iter().map(decoration).collect();
                document.update(cx, |document, cx| {
                    document.set_range_decorations(owner(), decorations, cx)
                });
            });
        }));
    }

    /// A server says that its tokens are others now, or one may have become ready for the
    /// file of the active editor: they are asked for again. With `only_new`, only if no
    /// server was asked the last time.
    pub(crate) fn look_again_for_semantic_tokens(
        &mut self,
        only_new: bool,
        cx: &mut Context<Self>,
    ) {
        let waits = self.semantic_tokens.asked || self.semantic_tokens.looking.is_some();
        if only_new && waits {
            return;
        }
        let Some(view) = self.active_editor(cx).map(|editor| editor.entity_id()) else {
            return;
        };
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let tells = self.language_servers.iter().any(|running| {
            let open = running.documents.iter().any(|open| open.path == file.path);
            let server = running.server.as_ref().filter(|_| open);
            let capabilities = server.and_then(|server| server.capabilities());
            capabilities.and_then(semantic_token_types).is_some()
        });
        if tells {
            self.semantic_tokens.looked = None;
            self.look_for_semantic_tokens(cx);
        }
    }

    /// Asks the first language server that has the file of `editor` open, and tells
    /// semantic tokens, for those of all its text. `None` without such a server. The
    /// answer is the words that get a colour, or `None` if the server gave up because its
    /// own state was changing, which is a reason to ask again; nothing is sent down the
    /// channel if it refuses otherwise.
    fn ask_semantic_tokens(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<Option<Vec<Token>>>> {
        // The server must have the text the tokens are in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view)?;
        let (server, open, capabilities, types) =
            self.language_servers.iter().find_map(|running| {
                let open = running
                    .documents
                    .iter()
                    .find(|open| open.path == file.path)?;
                let server = running.server.as_ref()?;
                let capabilities = server.capabilities()?;
                let types = semantic_token_types(capabilities)?;
                Some((server, open, capabilities, types))
            })?;
        // What the server calls each of its kinds, by its number, and the bits of what
        // else a token is that are read.
        let modifiers = semantic_token_modifiers(capabilities);
        let deprecated = modifier_bit(&modifiers, "deprecated");
        let readonly = modifier_bit(&modifiers, "readonly");
        let encoding = PositionEncoding::chosen(capabilities);
        let text = open.synced.text().to_owned();
        let params = json!({"textDocument": {"uri": open.synced.uri()}});
        // The answer comes on a thread of the server's, where it is read too.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/semanticTokens/full", params, move |answer| {
            let answer = match answer {
                Ok(answer) => answer,
                Err(RequestError::Response(error)) if GAVE_UP.contains(&error.code) => {
                    let _ = sender.send_blocking(None);
                    return;
                }
                Err(_) => return,
            };
            let token = |token: xm_lsp::SemanticToken| {
                let kind = types.get(token.kind as usize)?;
                let colour = match kind == "variable" && token.modifiers & readonly != 0 {
                    true => Some(Color::Semantic(SemanticKind::ReadonlyVariable)),
                    false => token_colour(kind),
                };
                let struck = token.modifiers & deprecated != 0;
                if colour.is_none() && !struck {
                    return None;
                }
                let end = Position::new(token.line, token.start + token.length);
                let start = encoding.offset(&text, Position::new(token.line, token.start));
                let end = encoding.offset(&text, end);
                (start < end).then_some((start..end, colour, struck))
            };
            let tokens = semantic_tokens(&answer)
                .into_iter()
                .filter_map(token)
                .collect();
            let _ = sender.send_blocking(Some(tokens));
        });
        Some(answer)
    }

    /// The words the server's tokens colour in the document of `editor`, and as what, for
    /// tests.
    #[cfg(test)]
    pub(crate) fn semantic_colours(
        &self,
        editor: &Entity<Editor>,
        cx: &gpui::App,
    ) -> Vec<(Range<usize>, Color)> {
        let document = editor.read(cx).document().read(cx);
        let coloured = document.range_decorations(&owner()).iter();
        let colour = |it: &RangeDecoration| Some((it.range.clone(), it.style.foreground?));
        coloured.filter_map(colour).collect()
    }

    /// The words the server's tokens strike through in the document of `editor`, for
    /// tests.
    #[cfg(test)]
    pub(crate) fn semantic_struck(
        &self,
        editor: &Entity<Editor>,
        cx: &gpui::App,
    ) -> Vec<Range<usize>> {
        let document = editor.read(cx).document().read(cx);
        let tokens = document.range_decorations(&owner()).iter();
        let struck = tokens.filter(|it| it.style.struck);
        struck.map(|it| it.range.clone()).collect()
    }
}
