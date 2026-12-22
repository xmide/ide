//! Diagnostics that are asked for (`textDocument/diagnostic`), of servers that wait to be
//! asked instead of publishing them.

use lsp_types::{
    Diagnostic, DiagnosticOptions, DiagnosticServerCapabilities, DocumentDiagnosticReport,
    ServerCapabilities, Uri,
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
    // `ServerCancelled` and `ContentModified` of the protocol.
    const GAVE_UP: [i64; 2] = [-32802, -32801];
    let report = match answer {
        Ok(report) => report,
        Err(RequestError::Response(error)) if GAVE_UP.contains(&error.code) => {
            // Asking again is what it wants unless it says otherwise.
            let again = error
                .data
                .and_then(|data| data["retriggerRequest"].as_bool());
            return match again {
                Some(false) => DiagnosticsAnswer::Nothing,
                _ => DiagnosticsAnswer::AskAgain,
            };
        }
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
}
