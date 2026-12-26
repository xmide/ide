//! Plugins that suggest what to write next (decision-126), as sources of the workspaces.

use gpui::App;
use xm_editor::SuggestionFate;
use xm_plugin_api::Manifest;
use xm_plugin_host::suggestions::{Suggestion, SuggestionOutcome, SuggestionRequest};
use xm_workspace::{GivenSuggestion, SuggestionAsk, SuggestionNews};

use crate::Plugins;

/// Makes a plugin that was just activated and gives suggestions a source of them, under its id:
/// what it is asked and told goes to the plugin, on its thread.
pub(crate) fn register(manifest: &Manifest, cx: &mut App) {
    let Some(suggestions) = manifest.suggestions.clone() else {
        return;
    };
    let plugin_id = manifest.id.clone();
    let tell = move |news: SuggestionNews, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) else {
            return;
        };
        match news {
            SuggestionNews::Asked(ask) => runtime.suggest(&plugin_id, request(ask)),
            SuggestionNews::Unwanted(request) => runtime.cancel_suggestion(&plugin_id, request),
            SuggestionNews::Became(request, fate) => {
                runtime.suggestion_outcome(&plugin_id, request, outcome(fate));
            }
            SuggestionNews::FileClosed(file) => runtime.close_suggestion_file(&plugin_id, file),
        }
    };
    let suggests = move |language: Option<&str>| suggestions.suggests_in(language);
    xm_workspace::register_suggestions(&manifest.id, suggests, tell, cx);
}

/// A plugin answered a request. Not at once: what is told to plugins for it needs [`Plugins`],
/// which has the answer in its hands.
pub(crate) fn given(plugin_id: String, request: u64, suggestion: Option<Suggestion>, cx: &mut App) {
    let suggestion = suggestion.map(|it| GivenSuggestion {
        range: it.start as usize..it.end as usize,
        text: it.text,
    });
    cx.defer(move |cx| xm_workspace::give_suggestion(&plugin_id, request, suggestion, cx));
}

fn request(ask: SuggestionAsk) -> SuggestionRequest {
    SuggestionRequest {
        id: ask.request,
        file: ask.file,
        path: ask.path.to_string_lossy().into_owned(),
        language: ask.language.map(|language| language.to_string()),
        root: ask.root.map(|root| root.to_string_lossy().into_owned()),
        version: ask.version,
        text: ask.text.to_string(),
        cursor: ask.cursor as u32,
        tab_size: ask.tab_size as u32,
        insert_spaces: ask.insert_spaces,
    }
}

fn outcome(fate: SuggestionFate) -> SuggestionOutcome {
    match fate {
        SuggestionFate::Shown => SuggestionOutcome::Shown,
        SuggestionFate::AcceptedPart(bytes) => SuggestionOutcome::AcceptedPart(bytes as u32),
        SuggestionFate::Accepted => SuggestionOutcome::Accepted,
        SuggestionFate::Rejected => SuggestionOutcome::Rejected,
        SuggestionFate::Gone => SuggestionOutcome::Gone,
    }
}
