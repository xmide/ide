//! Diagnostics that are asked for (`textDocument/diagnostic`, `workspace/diagnostic`), of
//! servers that wait to be asked instead of publishing them.

use std::collections::HashMap;

use lsp_types::{
    Diagnostic, DiagnosticOptions, DiagnosticServerCapabilities, DocumentDiagnosticReport,
    ServerCapabilities, Uri, WorkspaceDocumentDiagnosticReport,
};
use serde_json::{Value, json};

use crate::RequestError;

/// Whether, and how, a server is to be asked for the diagnostics of a document.
pub fn asked_diagnostics(capabilities: &ServerCapabilities) -> Option<&DiagnosticOptions> {
    capabilities
        .diagnostic_provider
        .as_ref()
        .map(|it| match it {
            DiagnosticServerCapabilities::Options(options) => options,
            DiagnosticServerCapabilities::RegistrationOptions(all) => &all.diagnostic_options,
        })
}

/// The parameters to ask about `document` with. `known` is the id the server gave the
/// report that is still held, if one is: it may then answer that nothing changed.
pub fn diagnostics_params(
    document: &Uri,
    options: &DiagnosticOptions,
    known: Option<&str>,
) -> Value {
    let mut params = json!({"textDocument": {"uri": document}});
    if let Some(identifier) = &options.identifier {
        params["identifier"] = json!(identifier);
    }
    if let Some(known) = known {
        params["previousResultId"] = json!(known);
    }
    params
}

/// What a server answered about the diagnostics of a document.
#[derive(Debug, PartialEq)]
pub enum DiagnosticsAnswer {
    /// All that is wrong in it, and the id of this report, if it has one.
    Found(Vec<Diagnostic>, Option<String>),
    /// The report it was told of still holds, under this id from now on.
    Unchanged(String),
    /// It gave up, because something changed meanwhile: ask again.
    AskAgain,
    /// It cannot say.
    Nothing,
}

pub fn diagnostics_answer(answer: Result<Value, RequestError>) -> DiagnosticsAnswer {
    let report = match answer {
        Ok(report) => report,
        Err(error) if wants_asking_again(&error) => return DiagnosticsAnswer::AskAgain,
        Err(_) => return DiagnosticsAnswer::Nothing,
    };
    match serde_json::from_value(report) {
        Ok(DocumentDiagnosticReport::Full(report)) => {
            let report = report.full_document_diagnostic_report;
            DiagnosticsAnswer::Found(report.items, report.result_id)
        }
        Ok(DocumentDiagnosticReport::Unchanged(report)) => {
            DiagnosticsAnswer::Unchanged(report.unchanged_document_diagnostic_report.result_id)
        }
        Err(_) => DiagnosticsAnswer::Nothing,
    }
}

/// Whether the server gave up on a question because something changed meanwhile.
fn wants_asking_again(error: &RequestError) -> bool {
    // `ServerCancelled` and `ContentModified` of the protocol.
    const GAVE_UP: [i64; 2] = [-32802, -32801];
    let RequestError::Response(error) = error else {
        return false;
    };
    // Asking again is what it wants unless it says otherwise.
    let data = error.data.as_ref();
    let again = data.and_then(|data| data["retriggerRequest"].as_bool());
    GAVE_UP.contains(&error.code) && again != Some(false)
}

/// The parameters to ask about the whole project with. `held` has the id the server gave
/// the last report of each file, by the address it gave the file.
pub fn project_params(options: &DiagnosticOptions, held: &HashMap<String, String>) -> Value {
    let held = held
        .iter()
        .map(|(uri, id)| json!({"uri": uri, "value": id}));
    let mut params = json!({"previousResultIds": held.collect::<Vec<_>>()});
    if let Some(identifier) = &options.identifier {
        params["identifier"] = json!(identifier);
    }
    params
}

/// What a server answered about one file of the project.
#[derive(Debug, PartialEq)]
pub struct FileReport {
    pub uri: Uri,
    /// The id of this report from now on, if it has one.
    pub id: Option<String>,
    /// All that is wrong in the file. `None` if the report that is held still holds.
    pub found: Option<Vec<Diagnostic>>,
}

/// What a server answered about the whole project.
#[derive(Debug, PartialEq)]
pub enum ProjectAnswer {
    /// Of a file that is not among them nothing new is said.
    Reports(Vec<FileReport>),
    /// It gave up, because something changed meanwhile: ask again.
    AskAgain,
    /// It cannot say.
    Nothing,
}

pub fn project_answer(answer: Result<Value, RequestError>) -> ProjectAnswer {
    let mut answer = match answer {
        Ok(answer) => answer,
        Err(error) if wants_asking_again(&error) => return ProjectAnswer::AskAgain,
        Err(_) => return ProjectAnswer::Nothing,
    };
    let Value::Array(items) = answer["items"].take() else {
        return ProjectAnswer::Nothing;
    };
    // One that cannot be read does not take the others with it.
    let reports = items.into_iter().filter_map(|item| {
        Some(match serde_json::from_value(item).ok()? {
            WorkspaceDocumentDiagnosticReport::Full(file) => FileReport {
                uri: file.uri,
                id: file.full_document_diagnostic_report.result_id,
                found: Some(file.full_document_diagnostic_report.items),
            },
            WorkspaceDocumentDiagnosticReport::Unchanged(file) => FileReport {
                uri: file.uri,
                id: Some(file.unchanged_document_diagnostic_report.result_id),
                found: None,
            },
        })
    });
    ProjectAnswer::Reports(reports.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ResponseError, file_uri};

    #[test]
    fn a_server_says_whether_and_how_it_is_asked() {
        let capabilities = |provider: Value| -> ServerCapabilities {
            serde_json::from_value(json!({"diagnosticProvider": provider})).unwrap()
        };
        assert_eq!(asked_diagnostics(&ServerCapabilities::default()), None);
        let simple = json!({"interFileDependencies": true, "workspaceDiagnostics": false});
        let simple = capabilities(simple);
        let options = asked_diagnostics(&simple).unwrap();
        assert!(options.inter_file_dependencies && options.identifier.is_none());
        let named = capabilities(json!({
            "identifier": "eslint", "interFileDependencies": false,
            "workspaceDiagnostics": false, "documentSelector": null, "id": "d1",
        }));
        let named = asked_diagnostics(&named).unwrap();

        let uri = file_uri(std::path::Path::new("/a.card")).unwrap();
        let params = diagnostics_params(&uri, options, None);
        assert_eq!(params, json!({"textDocument": {"uri": uri}}));
        let expected = json!({"textDocument": {"uri": uri}, "identifier": "eslint",
            "previousResultId": "7"});
        assert_eq!(diagnostics_params(&uri, named, Some("7")), expected);
    }

    #[test]
    fn an_answer_is_a_report_or_says_to_ask_again() {
        let place = json!({"line": 0, "character": 1});
        let wrong = json!({"range": {"start": place, "end": place}, "message": "wrong"});
        let full = json!({"kind": "full", "resultId": "7", "items": [wrong]});
        let wrong = vec![serde_json::from_value(wrong).unwrap()];
        let found = DiagnosticsAnswer::Found(wrong, Some("7".into()));
        assert_eq!(diagnostics_answer(Ok(full)), found);
        let none = json!({"kind": "full", "items": [], "relatedDocuments": {}});
        let clean = DiagnosticsAnswer::Found(Vec::new(), None);
        assert_eq!(diagnostics_answer(Ok(none)), clean);
        let same = json!({"kind": "unchanged", "resultId": "8"});
        let unchanged = DiagnosticsAnswer::Unchanged("8".into());
        assert_eq!(diagnostics_answer(Ok(same)), unchanged);
        assert_eq!(
            diagnostics_answer(Ok(Value::Null)),
            DiagnosticsAnswer::Nothing
        );

        let failed = |code, data| {
            let message = String::new();
            let error = ResponseError {
                code,
                message,
                data,
            };
            diagnostics_answer(Err(RequestError::Response(error)))
        };
        assert_eq!(failed(-32802, None), DiagnosticsAnswer::AskAgain);
        assert_eq!(failed(-32801, None), DiagnosticsAnswer::AskAgain);
        let never = Some(json!({"retriggerRequest": false}));
        assert_eq!(failed(-32802, never), DiagnosticsAnswer::Nothing);
        assert_eq!(failed(-32603, None), DiagnosticsAnswer::Nothing);
        let closed = diagnostics_answer(Err(RequestError::Closed));
        assert_eq!(closed, DiagnosticsAnswer::Nothing);
    }

    #[test]
    fn a_project_is_asked_about_with_what_is_held_and_answered_by_file() {
        let options = DiagnosticOptions {
            identifier: Some("ty".into()),
            ..DiagnosticOptions::default()
        };
        let held = HashMap::from([("file:///a".to_owned(), "7".to_owned())]);
        let expected = json!({"identifier": "ty",
            "previousResultIds": [{"uri": "file:///a", "value": "7"}]});
        assert_eq!(project_params(&options, &held), expected);
        let none = project_params(&DiagnosticOptions::default(), &HashMap::new());
        assert_eq!(none, json!({"previousResultIds": []}));

        let place = json!({"line": 0, "character": 1});
        let wrong = json!({"range": {"start": place, "end": place}, "message": "wrong"});
        let answer = project_answer(Ok(json!({"items": [
            {"kind": "full", "uri": "file:///a", "version": null, "resultId": "8", "items": [wrong]},
            {"kind": "a new one", "uri": "file:///b"},
            {"kind": "unchanged", "uri": "file:///c", "version": 3, "resultId": "9"},
        ]})));
        let report = |uri: &str, id: &str, found| FileReport {
            uri: uri.parse().unwrap(),
            id: Some(id.to_owned()),
            found,
        };
        let wrong = vec![serde_json::from_value(wrong).unwrap()];
        let expected = vec![
            report("file:///a", "8", Some(wrong)),
            report("file:///c", "9", None),
        ];
        assert_eq!(answer, ProjectAnswer::Reports(expected));
        assert_eq!(project_answer(Ok(Value::Null)), ProjectAnswer::Nothing);
        let closed = project_answer(Err(RequestError::Closed));
        assert_eq!(closed, ProjectAnswer::Nothing);
    }
}
