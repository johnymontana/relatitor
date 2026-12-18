//! The only Query inputs eligible for a correction request (#723).
use std::time::Duration;

use super::Draft;
use crate::cypher::error_position;
use crate::engine::mask::masked_statement;
use crate::query::QueryFailure;
use crate::session::{Rejection, SessionError};

/// The editable attachment. Never copy a diagnostic line, even its summary:
/// it can echo literals, parameter contents, a source excerpt or a local path.
pub fn failure_question(failure: &QueryFailure) -> String {
    let statement = &failure.request.statement;
    let reason = match &failure.error {
        SessionError::Rejected { reason, code, .. } => match reason {
            Rejection::ReadOnly => "Write rejected in read-only mode",
            Rejection::SafeMode => "Safe mode refused the statement",
            Rejection::Invalid => match code.as_deref() {
                Some("Neo.ClientError.Statement.SyntaxError") => "Syntax error",
                Some("Neo.ClientError.Statement.SemanticError") => "Semantic error",
                Some("Neo.ClientError.Statement.TypeError") => "Type error",
                Some("Neo.ClientError.Statement.ArithmeticError") => "Arithmetic error",
                _ => "Invalid statement",
            },
        },
        SessionError::TimedOut { .. } => "Statement timed out",
        SessionError::Cancelled => "Statement cancelled",
        _ => "Statement failed",
    };
    let location = error_position(statement, &failure.error).map_or_else(String::new, |p| {
        format!(" at line {}, column {} of the original", p.line, p.column)
    });
    format!(
        "Suggest a correction. Keep parameter names and use placeholders for masked values.\n\
         Query · failed {}\nStatement\n{}\nDiagnostic\n{reason}{location}",
        failure.request.kind.title(),
        masked_statement(statement)
            .as_deref()
            .unwrap_or("[incomplete or ambiguous statement masked]")
    )
}

impl Draft {
    /// Show the change to the current local editor, including edits made
    /// after the failure. The diff is never part of the provider request.
    pub fn correction_diff(&self, editor: &str) -> String {
        similar::TextDiff::configure()
            .timeout(Duration::from_millis(50))
            .diff_lines(editor, &self.statement)
            .unified_diff()
            .missing_newline_hint(false)
            .header("Editor", "Checked suggestion")
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{QueryRequest, RunKind};
    use crate::result::Value;
    use crate::session::Params;

    fn failure(statement: &str) -> QueryFailure {
        QueryFailure {
            request: QueryRequest {
                statement: statement.into(),
                params: Params::from([("name".into(), Value::String("private".into()))]),
                kind: RunKind::Run,
                ranked_origin: None,
                options: Default::default(),
            },
            error: SessionError::Rejected {
                reason: Rejection::Invalid,
                message: format!("private unquoted error\n{statement}"),
                code: Some("private".into()),
                span: Some(6..7),
            },
            took: Duration::ZERO,
        }
    }

    #[test]
    fn masks_values_and_does_not_quote_the_engine_or_parameters() {
        let statement = r#"MATCH (p:Person WHERE p.name = $name AND p.city = 'Don\'t send' // private
RETURN "private", s'private {p}', 0xfeed, -1.2e5, true, FALSE, null, NaN, Inf /* private */"#;
        let text = failure_question(&failure(statement));
        assert!(
            text.contains("MATCH (p:Person WHERE p.name = $name"),
            "{text}"
        );
        assert!(text.contains("Invalid statement at line 1, column 7"));
        for secret in [
            "private", "send", "feed", "1.2", "true", "FALSE", "null", "NaN", "Inf",
        ] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[test]
    fn masks_unicode_literals_and_comments_without_losing_token_boundaries() {
        let statement = "RETURN '東京🌏' /* 秘密 */ AS city, $name // privé\nLIMIT 12";
        let question = failure_question(&failure(statement));
        assert!(
            question.contains("RETURN [masked] AS city, $name\nLIMIT [masked]"),
            "{question}"
        );
    }

    #[test]
    fn ambiguous_tokens_cannot_leak_a_suffix() {
        for text in [
            "RETURN 'private",
            r#"RETURN "private"#,
            "RETURN 'O'private'",
            "RETURN 'Ticket '123-private' closed'",
            "RETURN 'Ticket '123-private + ' closed'",
            "RETURN 'Ticket ' true-private' closed'",
            "RETURN 'Ticket '$private' closed'",
            "RETURN 'Ticket '-private' closed'",
            "RETURN 0xprivate",
            "RETURN 5eprivate",
            "RETURN /* private",
            "RETURN `private",
            "RETURN 'O'private + 'more'",
            "RETURN 'bad\\qprivate'",
            "RETURN s'private {",
        ] {
            let question = failure_question(&failure(text));
            assert!(
                !question.contains("private"),
                "{text} leaked into {question}"
            );
        }
    }

    #[test]
    fn checks_one_reviewed_request_without_running_or_forwarding_a_new_diagnostic() {
        use crate::ask::{AskError, CorrectionPreview, Outcome, Question};
        use crate::engine::RelateEngine;
        use crate::model::{Message, RecordedClient, RecordedReply, RecordedRequest};
        use crate::session::{Location, Session};
        use std::{sync::Arc, time::Instant};

        let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        for (statement, valid) in [("RETURN $name", true), ("RETURN $name +", false)] {
            let mut preview = CorrectionPreview::new(
                &session,
                Question {
                    text: failure_question(&failure("RETURN 'Ticket '123-private' closed'")),
                    model: "recorded".into(),
                    switches: Default::default(),
                    options: Default::default(),
                },
            );
            let reply = serde_json::json!({"statement": statement, "params":{"name":"example"}});
            let client = Arc::new(RecordedClient::new([RecordedReply::text(
                reply.to_string(),
            )]));
            let start = Instant::now();
            while !preview.poll() {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
            let expected = preview.preview().request().unwrap().unwrap().prompt();
            assert!(client.take_requests().is_empty());
            let Ok(mut turn) = preview.check(client.clone()) else {
                panic!("preview ready")
            };
            let answer = loop {
                if let Some(answer) = turn.try_take(&session) {
                    break answer;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            };
            let requests = client.take_requests();
            let [RecordedRequest::Prompt(prompt)] = &requests[..] else {
                panic!("expected one correction request")
            };
            assert!(prompt == &expected);
            let [Message::User(question)] = &prompt.messages[..] else {
                panic!("expected only the failed question")
            };
            assert!(question.contains("[incomplete or ambiguous statement masked]"));
            assert!(!question.contains("private"));
            assert_eq!(answer.trace.attempts.len(), 1);
            assert!(answer.trace.attempts[0].explain.is_some());
            assert!(answer.trace.run_time.is_none());
            if valid {
                assert!(matches!(answer.outcome, Ok(Outcome::Suggestion)));
            } else {
                assert!(matches!(answer.outcome, Err(AskError::SuggestionRejected)));
                assert!(answer.trace.final_draft().is_none());
            }
        }
    }

    #[test]
    fn compares_the_current_editor_to_the_planned_text() {
        let draft = Draft {
            statement: "RETURN $name".into(),
            params: Params::new(),
        };
        let diff = draft.correction_diff("RETUR $name");
        assert!(diff.contains("-RETUR $name"));
        assert!(diff.contains("+RETURN $name"));
    }
}
