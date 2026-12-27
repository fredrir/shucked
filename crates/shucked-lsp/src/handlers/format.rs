use lsp_types as types;
use shucked_ast::{
    BraceGroupCommand, Command, CompoundCommand, Position, Span, Stmt, StmtSeq, SubshellCommand,
    TextRange,
};
use shucked_formatter::{FormatError, FormattedSource};

use crate::edit::RangeExt;
use crate::session::{Client, DocumentSnapshot};

pub(crate) type FormatResponse = Option<Vec<types::TextEdit>>;

pub(crate) fn format_document(
    snapshot: DocumentSnapshot,
    client: &Client,
    _params: types::DocumentFormattingParams,
) -> crate::server::Result<FormatResponse> {
    if crate::handlers::commands::dialect(&snapshot) == "fish" {
        return Ok(None);
    }
    let query = snapshot.query();
    let file_path = query.file_path();
    if snapshot
        .shuck_settings()
        .is_format_excluded(file_path.as_deref())
    {
        return Ok(None);
    }
    if let Some(error) = snapshot.shuck_settings().format_dialect_error() {
        log_format_error(
            client,
            file_path.as_deref(),
            query.file_url(),
            types::MessageType::WARNING,
            error,
        );
        return Ok(None);
    }
    let source = query.document().contents();
    let formatted = match shucked_formatter::format_source(
        source,
        file_path.as_deref(),
        snapshot.shuck_settings().formatter(),
    ) {
        Ok(formatted) => formatted,
        Err(error) => {
            log_format_error(
                client,
                file_path.as_deref(),
                query.file_url(),
                format_error_message_type(&error),
                &error,
            );
            return Ok(None);
        }
    };

    Ok(Some(match formatted {
        FormattedSource::Unchanged => Vec::new(),
        FormattedSource::Formatted(code) => crate::edit::single_replacement_edit(
            source,
            &code,
            query.document().index(),
            snapshot.encoding(),
        )
        .into_iter()
        .collect(),
    }))
}

pub(crate) fn format_range(
    snapshot: DocumentSnapshot,
    client: &Client,
    params: types::DocumentRangeFormattingParams,
) -> crate::server::Result<FormatResponse> {
    if crate::handlers::commands::dialect(&snapshot) == "fish" {
        return Ok(None);
    }
    let query = snapshot.query();
    let file_path = query.file_path();
    if snapshot
        .shuck_settings()
        .is_format_excluded(file_path.as_deref())
    {
        return Ok(None);
    }
    if let Some(error) = snapshot.shuck_settings().format_dialect_error() {
        log_format_error(
            client,
            file_path.as_deref(),
            query.file_url(),
            types::MessageType::WARNING,
            error,
        );
        return Ok(None);
    }
    let Some(analysis) = snapshot.analysis() else {
        return Ok(None);
    };
    let source = analysis.source();
    let requested = params
        .range
        .to_text_range(source, analysis.line_index(), snapshot.encoding());
    let Some(statement_span) =
        smallest_statement_span_containing(&analysis.parse_result().file.body, requested)
    else {
        return Ok(None);
    };
    let statement_range = statement_span.to_range();
    let statement_source =
        &source[usize::from(statement_range.start())..usize::from(statement_range.end())];
    let formatted = match shucked_formatter::format_source(
        statement_source,
        file_path.as_deref(),
        snapshot.shuck_settings().formatter(),
    ) {
        Ok(formatted) => statement_without_final_line_break(statement_source, formatted),
        Err(error) => {
            let adjusted = adjust_range_format_error(error, statement_span.start);
            log_format_error(
                client,
                file_path.as_deref(),
                query.file_url(),
                format_error_message_type(&adjusted),
                &adjusted,
            );
            return Ok(None);
        }
    };

    Ok(Some(format_response_for_range(
        source,
        statement_range,
        formatted,
        analysis.line_index(),
        snapshot.encoding(),
    )))
}

const fn format_error_message_type(error: &FormatError) -> types::MessageType {
    match error {
        FormatError::Parse { .. } => types::MessageType::WARNING,
        FormatError::Internal(_) => types::MessageType::ERROR,
    }
}

fn adjust_range_format_error(error: FormatError, statement_start: Position) -> FormatError {
    match error {
        FormatError::Parse {
            message,
            line,
            column,
        } if line > 0 => {
            let adjusted_line = statement_start.line() + line - 1;
            let adjusted_column = if line == 1 {
                statement_start.column() + column.saturating_sub(1)
            } else {
                column
            };
            FormatError::Parse {
                message,
                line: adjusted_line,
                column: adjusted_column,
            }
        }
        other => other,
    }
}

fn log_format_error(
    client: &Client,
    file_path: Option<&std::path::Path>,
    file_url: &types::Url,
    message_type: types::MessageType,
    error: impl std::fmt::Display,
) {
    let target = file_path
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| file_url.to_string());
    let message = format!("Failed to format {target}: {error}");
    tracing::debug!("{message}");
    if let Err(send_err) = client.log_message(&message, message_type) {
        tracing::debug!("Failed to send format error log message to client: {send_err}");
    }
}

fn format_response_for_range(
    source: &str,
    range: TextRange,
    formatted: FormattedSource,
    line_index: &shucked_indexer::LineIndex,
    encoding: crate::PositionEncoding,
) -> Vec<types::TextEdit> {
    match formatted {
        FormattedSource::Unchanged => Vec::new(),
        FormattedSource::Formatted(code) => crate::edit::single_replacement_edit_in_range(
            source, range, &code, line_index, encoding,
        )
        .into_iter()
        .collect(),
    }
}

// Statement spans end at their last token, but formatted files end with a line break.
fn statement_without_final_line_break(
    statement_source: &str,
    formatted: FormattedSource,
) -> FormattedSource {
    let FormattedSource::Formatted(code) = formatted else {
        return formatted;
    };
    let trimmed = code
        .strip_suffix("\r\n")
        .or_else(|| code.strip_suffix('\n'))
        .unwrap_or(&code);
    if trimmed == statement_source {
        FormattedSource::Unchanged
    } else {
        FormattedSource::Formatted(trimmed.to_owned())
    }
}

fn smallest_statement_span_containing(body: &StmtSeq, range: TextRange) -> Option<Span> {
    let mut best = None;
    collect_statement_span(body, range, &mut best);
    best
}

fn collect_statement_span(body: &StmtSeq, range: TextRange, best: &mut Option<Span>) {
    for stmt in body.as_slice() {
        if !span_contains_text_range(stmt.span, range) {
            continue;
        }
        record_smaller_span(best, stmt.span);
        collect_nested_statement_spans(stmt, range, best);
    }
}

fn collect_nested_statement_spans(stmt: &Stmt, range: TextRange, best: &mut Option<Span>) {
    match &stmt.command {
        Command::Binary(command) => {
            collect_nested_statement_spans(&command.left, range, best);
            collect_nested_statement_spans(&command.right, range, best);
        }
        Command::Compound(command) => collect_compound_statement_spans(command, range, best),
        Command::Function(command) => collect_nested_statement_spans(&command.body, range, best),
        Command::AnonymousFunction(command) => {
            collect_nested_statement_spans(&command.body, range, best);
        }
        Command::Simple(_) | Command::Builtin(_) | Command::Decl(_) => {}
    }
}

fn collect_compound_statement_spans(
    command: &CompoundCommand,
    range: TextRange,
    best: &mut Option<Span>,
) {
    match command {
        CompoundCommand::If(command) => {
            collect_statement_span(&command.condition, range, best);
            collect_statement_span(&command.then_branch, range, best);
            for (condition, body) in &command.elif_branches {
                collect_statement_span(condition, range, best);
                collect_statement_span(body, range, best);
            }
            if let Some(body) = &command.else_branch {
                collect_statement_span(body, range, best);
            }
        }
        CompoundCommand::For(command) => collect_statement_span(&command.body, range, best),
        CompoundCommand::Repeat(command) => collect_statement_span(&command.body, range, best),
        CompoundCommand::Foreach(command) => collect_statement_span(&command.body, range, best),
        CompoundCommand::ArithmeticFor(command) => {
            collect_statement_span(&command.body, range, best)
        }
        CompoundCommand::While(command) => {
            collect_statement_span(&command.condition, range, best);
            collect_statement_span(&command.body, range, best);
        }
        CompoundCommand::Until(command) => {
            collect_statement_span(&command.condition, range, best);
            collect_statement_span(&command.body, range, best);
        }
        CompoundCommand::Case(command) => {
            for item in &command.cases {
                collect_statement_span(&item.body, range, best);
            }
        }
        CompoundCommand::Select(command) => collect_statement_span(&command.body, range, best),
        CompoundCommand::Subshell(SubshellCommand { body, .. })
        | CompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) => {
            collect_statement_span(body, range, best);
        }
        CompoundCommand::Time(command) => {
            if let Some(command) = &command.command {
                collect_nested_statement_spans(command, range, best);
            }
        }
        CompoundCommand::Coproc(command) => {
            collect_nested_statement_spans(&command.body, range, best);
        }
        CompoundCommand::Always(command) => {
            collect_statement_span(&command.body, range, best);
            collect_statement_span(&command.always_body, range, best);
        }
        CompoundCommand::Arithmetic(_) | CompoundCommand::Conditional(_) => {}
    }
}

fn record_smaller_span(best: &mut Option<Span>, candidate: Span) {
    if best.is_none_or(|current| span_width(candidate) < span_width(current)) {
        *best = Some(candidate);
    }
}

fn span_width(span: Span) -> usize {
    span.end.offset().saturating_sub(span.start.offset())
}

fn span_contains_text_range(span: Span, range: TextRange) -> bool {
    span.start.offset() <= usize::from(range.start())
        && usize::from(range.end()) <= span.end.offset()
}

#[cfg(test)]
mod tests {
    use crossbeam::channel;
    use lsp_types::{ClientCapabilities, PositionEncodingKind, Url};

    use super::*;
    use crate::{
        Client, GlobalOptions, PositionEncoding, Session, TextDocument, Workspace, Workspaces,
    };

    #[test]
    fn document_formatting_uses_shuck_formatter() {
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_root = std::env::temp_dir().join("shuck-server-format-document-tests");
        std::fs::create_dir_all(&workspace_root).expect("workspace dir should be created");
        std::fs::write(workspace_root.join("shucked.toml"), "")
            .expect("workspace config should be written");
        let workspace_uri =
            Url::from_file_path(&workspace_root).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(workspace_root.join("script.sh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("if true; then\necho ok\nfi".to_owned(), 1)
                .with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let edits = format_document(
            snapshot,
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return an edit list");

        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.start, types::Position::new(1, 0));
        assert_eq!(edits[0].range.end, types::Position::new(1, 0));
        assert_eq!(edits[0].new_text, "\t");
    }

    #[test]
    fn document_formatting_uses_shared_per_file_shell_config() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(
            tempdir.path().join("shucked.toml"),
            "[per-file-shell]\n'dot_z*' = 'zsh'\n",
        )
        .expect("config should be written");
        let source = "(($+commands[vivid]))";
        let file_path = tempdir.path().join("dot_zshenv");
        std::fs::write(&file_path, source).expect("source should be written");

        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(file_path).expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new(source.to_owned(), 1).with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let edits = format_document(
            snapshot,
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return an edit list");

        assert!(edits.is_empty());
    }

    #[test]
    fn document_formatting_strips_final_newline_by_default_and_honors_config() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(tempdir.path().join("shucked.toml"), "").expect("config should be written");
        let file_path = tempdir.path().join("script.sh");
        let source = "echo ok\n";
        std::fs::write(&file_path, source).expect("source should be written");

        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri.clone())]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(&file_path).expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new(source.to_owned(), 1).with_language_id("shellscript"),
        );

        let edits = format_document(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri: uri.clone() },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return edits");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.start, types::Position::new(0, 7));
        assert_eq!(edits[0].range.end, types::Position::new(1, 0));
        assert_eq!(edits[0].new_text, "");

        std::fs::write(
            tempdir.path().join("shucked.toml"),
            "[format]\nfinal-newline = true\n",
        )
        .expect("config should be updated");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut enabled_session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");
        enabled_session.open_text_document(
            uri.clone(),
            TextDocument::new(source.to_owned(), 1).with_language_id("shellscript"),
        );
        let enabled_edits = format_document(
            enabled_session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return edits");
        assert!(enabled_edits.is_empty());
    }

    #[test]
    fn document_formatting_client_final_newline_overrides_default_without_clobbering_config() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(
            tempdir.path().join("shucked.toml"),
            "[format]\nfinal-newline = true\n",
        )
        .expect("config should be written");
        let file_path = tempdir.path().join("script.sh");
        let source = "echo ok\n";
        std::fs::write(&file_path, source).expect("source should be written");
        let uri = Url::from_file_path(&file_path).expect("script path should convert to a URL");
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");

        // Untouched VS Code format section (`enable: true`, no `finalNewline`) preserves `.shucked.toml`.
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let global: GlobalOptions = serde_json::from_value(serde_json::json!({
            "format": { "enable": true }
        }))
        .expect("options should deserialize");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri.clone())]);
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global.into_settings(client.clone()),
            &workspaces,
            &client,
        )
        .expect("test session should initialize");
        session.open_text_document(
            uri.clone(),
            TextDocument::new(source.to_owned(), 1).with_language_id("shellscript"),
        );
        let edits = format_document(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri: uri.clone() },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return edits");
        assert!(edits.is_empty());

        // Explicit client `finalNewline: false` overrides `.shucked.toml`.
        let global_false: GlobalOptions = serde_json::from_value(serde_json::json!({
            "format": { "enable": true, "finalNewline": false }
        }))
        .expect("options should deserialize");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let mut override_session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global_false.into_settings(client.clone()),
            &workspaces,
            &client,
        )
        .expect("test session should initialize");
        override_session.open_text_document(
            uri.clone(),
            TextDocument::new(source.to_owned(), 1).with_language_id("shellscript"),
        );
        let override_edits = format_document(
            override_session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed")
        .expect("document formatting should return edits");
        assert_eq!(override_edits.len(), 1);
        assert_eq!(override_edits[0].new_text, "");
    }

    #[test]
    fn formatting_returns_none_for_config_excluded_document() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(
            tempdir.path().join("shucked.toml"),
            "[format]\nexclude = ['**/*p10k.zsh']\n",
        )
        .expect("config should be written");

        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(tempdir.path().join(".p10k.zsh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("if true; then\nprint ok\nfi\n".to_owned(), 1)
                .with_language_id("shellscript"),
        );

        let document_response = format_document(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri: uri.clone() },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("document formatting should succeed");
        assert!(document_response.is_none());

        let range_response = format_range(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentRangeFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                range: types::Range::new(types::Position::new(0, 0), types::Position::new(2, 2)),
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("range formatting should succeed");
        assert!(range_response.is_none());
    }

    #[test]
    fn range_formatting_returns_empty_edits_for_already_formatted_buffer() {
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_root = std::env::temp_dir().join("shuck-server-format-tests");
        let workspace_uri =
            Url::from_file_path(&workspace_root).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities {
                general: Some(lsp_types::GeneralClientCapabilities {
                    position_encodings: Some(vec![PositionEncodingKind::UTF16]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(workspace_root.join("script.sh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("echo hi\n".to_owned(), 1).with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let edits = format_range(
            snapshot,
            &client,
            types::DocumentRangeFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                range: types::Range::new(types::Position::new(0, 0), types::Position::new(0, 7)),
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("range formatting should succeed")
        .expect("range formatting should return an edit list");

        assert!(edits.is_empty());
    }

    #[test]
    fn range_formatting_returns_none_for_ranges_without_one_complete_statement() {
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, _client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_root = std::env::temp_dir().join("shuck-server-format-tests-partial");
        let workspace_uri =
            Url::from_file_path(&workspace_root).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(workspace_root.join("script.sh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("echo one\necho two\n".to_owned(), 1).with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let edits = format_range(
            snapshot,
            &client,
            types::DocumentRangeFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                range: types::Range::new(types::Position::new(0, 2), types::Position::new(1, 2)),
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("range formatting should succeed");

        assert!(edits.is_none());
    }

    #[test]
    fn range_formatting_edit_helper_does_not_escape_statement_range() {
        let source = "echo one\necho two\n";
        let index = shucked_indexer::LineIndex::new(source);
        let edits = format_response_for_range(
            source,
            TextRange::new(
                shucked_ast::TextSize::new(9),
                shucked_ast::TextSize::new(18),
            ),
            FormattedSource::Formatted("printf two\n".to_owned()),
            &index,
            PositionEncoding::UTF16,
        );

        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].range.start, types::Position::new(1, 0));
        assert_eq!(edits[0].range.end, types::Position::new(1, 4));
        assert_eq!(edits[0].new_text, "printf");
    }

    fn drain_notifications(
        receiver: &channel::Receiver<lsp_server::Message>,
    ) -> Vec<lsp_server::Notification> {
        receiver
            .try_iter()
            .filter_map(|message| match message {
                lsp_server::Message::Notification(notification) => Some(notification),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn document_formatting_logs_parse_error_and_returns_none() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(tempdir.path().join("shucked.toml"), "").expect("config should be written");
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(tempdir.path().join("broken.sh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("if true; then\necho broken\n".to_owned(), 1)
                .with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let response = format_document(
            snapshot,
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("parse error should not fail the LSP formatting request");
        assert!(response.is_none());

        let notifications = drain_notifications(&client_receiver);
        assert!(
            !notifications.iter().any(|n| n.method
                == <types::notification::ShowMessage as types::notification::Notification>::METHOD),
            "formatting parse errors must not send window/showMessage"
        );
        let log = notifications
            .iter()
            .find(|n| n.method == <types::notification::LogMessage as types::notification::Notification>::METHOD)
            .expect("formatting parse error should send window/logMessage");
        let params: types::LogMessageParams =
            serde_json::from_value(log.params.clone()).expect("log params should deserialize");
        assert_eq!(params.typ, types::MessageType::WARNING);
        assert!(params.message.contains("broken.sh"), "{}", params.message);
        assert!(
            params.message.contains("parse error at line"),
            "{}",
            params.message
        );
    }

    #[test]
    fn document_and_range_formatting_log_dialect_error_and_returns_none() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(
            tempdir.path().join(".shucked.toml"),
            "[per-file-shell]\n'*' = 'bash'\n'dot_z*' = 'zsh'\n",
        )
        .expect("config should be written");
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(tempdir.path().join("dot_zshenv"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new("echo ok\n".to_owned(), 1).with_language_id("shellscript"),
        );

        let document_response = format_document(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentFormattingParams {
                text_document: types::TextDocumentIdentifier { uri: uri.clone() },
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("dialect error should not fail the LSP formatting request");
        assert!(document_response.is_none());

        let range_response = format_range(
            session
                .take_snapshot(uri.clone())
                .expect("test document should produce a snapshot"),
            &client,
            types::DocumentRangeFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                range: types::Range::new(types::Position::new(0, 0), types::Position::new(0, 7)),
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("dialect error should not fail the LSP range formatting request");
        assert!(range_response.is_none());

        let notifications = drain_notifications(&client_receiver);
        assert!(
            !notifications.iter().any(|n| n.method
                == <types::notification::ShowMessage as types::notification::Notification>::METHOD),
            "dialect errors must not send window/showMessage"
        );
        let logs: Vec<types::LogMessageParams> = notifications
            .iter()
            .filter(|n| n.method == <types::notification::LogMessage as types::notification::Notification>::METHOD)
            .map(|n| serde_json::from_value(n.params.clone()).expect("log params should deserialize"))
            .collect();
        assert_eq!(logs.len(), 2);
        for log in logs {
            assert_eq!(log.typ, types::MessageType::WARNING);
            assert!(
                log.message.contains("conflicting per-file shell mappings"),
                "{}",
                log.message
            );
        }
    }

    #[test]
    fn range_formatting_logs_parse_error_with_document_position_and_returns_none() {
        let tempdir = tempfile::tempdir().expect("workspace should be created");
        std::fs::write(tempdir.path().join("shucked.toml"), "").expect("config should be written");
        let (main_loop_sender, _main_loop_receiver) = channel::unbounded();
        let (client_sender, client_receiver) = channel::unbounded();
        let client = Client::new(main_loop_sender, client_sender);
        let workspace_uri =
            Url::from_file_path(tempdir.path()).expect("workspace path should convert to a URL");
        let workspaces = Workspaces::new(vec![Workspace::default(workspace_uri)]);
        let global = GlobalOptions::default().into_settings(client.clone());
        let mut session = Session::new(
            &ClientCapabilities::default(),
            PositionEncoding::UTF16,
            global,
            &workspaces,
            &client,
        )
        .expect("test session should initialize");

        let uri = Url::from_file_path(tempdir.path().join("range_broken.sh"))
            .expect("script path should convert to a URL");
        session.open_text_document(
            uri.clone(),
            TextDocument::new(
                "echo ok\nif true; then\n  echo $(if true; then)\nfi\n".to_owned(),
                1,
            )
            .with_language_id("shellscript"),
        );
        let snapshot = session
            .take_snapshot(uri.clone())
            .expect("test document should produce a snapshot");

        let response = format_range(
            snapshot,
            &client,
            types::DocumentRangeFormattingParams {
                text_document: types::TextDocumentIdentifier { uri },
                range: types::Range::new(types::Position::new(1, 0), types::Position::new(3, 2)),
                options: types::FormattingOptions::default(),
                work_done_progress_params: types::WorkDoneProgressParams::default(),
            },
        )
        .expect("range parse error should not fail the LSP range formatting request");
        assert!(response.is_none());

        let notifications = drain_notifications(&client_receiver);
        assert!(
            !notifications.iter().any(|n| n.method
                == <types::notification::ShowMessage as types::notification::Notification>::METHOD),
            "range formatting parse errors must not send window/showMessage"
        );
        let log = notifications
            .iter()
            .find(|n| n.method == <types::notification::LogMessage as types::notification::Notification>::METHOD)
            .expect("range formatting parse error should send window/logMessage");
        let params: types::LogMessageParams =
            serde_json::from_value(log.params.clone()).expect("log params should deserialize");
        assert_eq!(params.typ, types::MessageType::WARNING);
        assert!(
            params.message.contains("range_broken.sh"),
            "{}",
            params.message
        );
        assert!(
            params.message.contains("parse error at line 3,"),
            "{}",
            params.message
        );
    }
}
