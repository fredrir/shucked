use super::*;

#[cfg_attr(shuck_profiling, inline(never))]
pub(crate) fn build_heredoc_fact_summary(
    commands: &[CommandFact<'_>],
    locator: Locator<'_>,
) -> HeredocFactSummary {
    let source = locator.source();
    let mut summary = HeredocFactSummary::default();

    for command in commands {
        let unused_heredoc_command = command.literal_name() == Some("")
            && command.body_span().start.offset() == command.body_span().end.offset();
        let echo_here_doc_command = command.effective_name_is("echo")
            && command
                .redirects()
                .iter()
                .any(|redirect| is_heredoc_redirect_kind(redirect.kind));

        if echo_here_doc_command {
            summary
                .echo_here_doc_spans
                .push(command.span_in_source(source));
        }

        for redirect in command.redirects() {
            if !is_heredoc_redirect_kind(redirect.kind) {
                continue;
            }

            if unused_heredoc_command {
                summary.unused_heredoc_spans.push(redirect.span);
            }

            let Some(heredoc) = redirect.heredoc() else {
                continue;
            };
            if !heredoc.terminated {
                summary
                    .heredoc_missing_end_facts
                    .push((redirect.span, heredoc.body.span.end.offset()));
            }
            if let Some(blanks) = heredoc.closer_trailing_blanks {
                summary.heredoc_end_space_spans.push(Span::at(blanks.start));
                summary
                    .heredoc_trailing_blank_closer_facts
                    .push((redirect.span, blanks));
            }

            let delimiter = heredoc.delimiter.cooked.as_str();
            if delimiter.is_empty() {
                continue;
            }

            if redirect.kind == RedirectKind::HereDocStrip {
                summary
                    .spaced_tabstrip_close_spans
                    .extend(spaced_tabstrip_close_spans(
                        heredoc.body.span,
                        delimiter,
                        locator,
                    ));
            }

            if heredoc.terminated {
                continue;
            }

            if let Some(span) = heredoc_closer_not_alone_span(
                heredoc.body.span,
                delimiter,
                heredoc.delimiter.strip_tabs,
                locator,
            ) {
                summary.heredoc_closer_not_alone_spans.push(span);
            }

            if has_misquoted_heredoc_close(
                heredoc.body.span,
                delimiter,
                heredoc.delimiter.strip_tabs,
                source,
            ) {
                summary.misquoted_heredoc_close_spans.push(redirect.span);
            }
        }
    }

    summary
}

pub(crate) fn is_heredoc_redirect_kind(kind: RedirectKind) -> bool {
    matches!(kind, RedirectKind::HereDoc | RedirectKind::HereDocStrip)
}

fn redirect_uses_tab_stripping_heredoc(redirect: &Redirect) -> bool {
    redirect.kind == RedirectKind::HereDocStrip
}

pub(crate) fn build_indented_heredoc_close_facts(
    commands: &[CommandFact<'_>],
    locator: Locator<'_>,
) -> Vec<(Span, Span)> {
    let mut facts = Vec::new();

    for command in commands {
        for redirect in command.redirects() {
            if !is_heredoc_redirect_kind(redirect.kind) {
                continue;
            }
            let Some(heredoc) = redirect.heredoc() else {
                continue;
            };
            let delimiter = heredoc.delimiter.cooked.as_str();
            if delimiter.is_empty() || redirect_uses_tab_stripping_heredoc(redirect) {
                continue;
            }
            facts.extend(indented_heredoc_close_facts(
                heredoc.body.span,
                delimiter,
                locator,
            ));
        }
    }

    facts
}

pub(crate) fn heredoc_closer_not_alone_span(
    body_span: Span,
    delimiter: &str,
    strip_tabs: bool,
    locator: Locator<'_>,
) -> Option<Span> {
    let source = locator.source();
    let mut line_start_offset = body_span.start.offset();
    for raw_line in body_span.slice(source).split_inclusive('\n') {
        let (candidate_line, tab_prefix_len) = normalized_heredoc_line(raw_line, strip_tabs);
        if !candidate_line.ends_with(delimiter)
            || is_quoted_delimiter_variant(candidate_line, delimiter)
        {
            line_start_offset += raw_line.len();
            continue;
        }

        let prefix = &candidate_line[..candidate_line.len() - delimiter.len()];
        if !prefix.chars().any(|ch| !ch.is_whitespace()) {
            line_start_offset += raw_line.len();
            continue;
        }

        let delimiter_start_offset = line_start_offset + tab_prefix_len + prefix.len();
        let delimiter_end_offset = delimiter_start_offset + delimiter.len();
        let start = locator.position_at_offset(delimiter_start_offset)?;
        let end = locator.position_at_offset(delimiter_end_offset)?;
        return Some(Span::from_positions(start, end));
    }

    None
}

pub(crate) fn has_misquoted_heredoc_close(
    body_span: Span,
    delimiter: &str,
    strip_tabs: bool,
    source: &str,
) -> bool {
    body_span
        .slice(source)
        .split_inclusive('\n')
        .map(|raw_line| normalized_heredoc_line(raw_line, strip_tabs).0)
        .filter(|candidate_line| *candidate_line != delimiter)
        .any(|candidate_line| is_quoted_delimiter_variant(candidate_line, delimiter))
}

pub(crate) fn spaced_tabstrip_close_spans(
    body_span: Span,
    delimiter: &str,
    locator: Locator<'_>,
) -> Vec<(Span, Box<[Span]>)> {
    let source = locator.source();
    let mut spans = Vec::new();
    let mut line_start_offset = body_span.start.offset();
    for raw_line in body_span.slice(source).split_inclusive('\n') {
        let line_without_newline = raw_line.trim_end_matches('\n').trim_end_matches('\r');
        if is_spaced_tabstrip_close_line(line_without_newline, delimiter)
            && let Some(position) = locator.position_at_offset(line_start_offset)
        {
            let blanks = tabstrip_closer_blanks(line_without_newline, delimiter)
                .filter_map(|(start, end)| {
                    let start = locator.position_at_offset(line_start_offset + start)?;
                    let end = locator.position_at_offset(line_start_offset + end)?;
                    Some(Span::from_positions(start, end))
                })
                .collect();
            spans.push((Span::from_positions(position, position), blanks));
        }
        line_start_offset += raw_line.len();
    }

    spans
}

/// Byte ranges to delete so a `<<-` closer line keeps only leading tabs and the delimiter.
fn tabstrip_closer_blanks<'a>(
    line: &'a str,
    delimiter: &'a str,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let leading_spaces = line[..indent_len]
        .match_indices(' ')
        .map(|(start, _)| (start, start + 1));
    let trailing_start = indent_len + delimiter.len();
    let trailing = (trailing_start < line.len()).then_some((trailing_start, line.len()));
    leading_spaces.chain(trailing)
}

fn indented_heredoc_close_facts(
    body_span: Span,
    delimiter: &str,
    locator: Locator<'_>,
) -> Vec<(Span, Span)> {
    let source = locator.source();
    let mut facts = Vec::new();
    let mut line_start_offset = body_span.start.offset();
    for raw_line in body_span.slice(source).split_inclusive('\n') {
        let line_without_newline = raw_line.trim_end_matches('\n').trim_end_matches('\r');
        let trimmed = line_without_newline.trim_start_matches([' ', '\t']);
        let indent_len = line_without_newline.len() - trimmed.len();
        if indent_len > 0
            && trimmed == delimiter
            && let Some(start) = locator.position_at_offset(line_start_offset)
            && let Some(indent_end) = locator.position_at_offset(line_start_offset + indent_len)
        {
            facts.push((
                Span::from_positions(start, start),
                Span::from_positions(start, indent_end),
            ));
        }
        line_start_offset += raw_line.len();
    }

    facts
}

pub(crate) fn normalized_heredoc_line(raw_line: &str, strip_tabs: bool) -> (&str, usize) {
    let line_without_newline = raw_line.trim_end_matches('\n').trim_end_matches('\r');
    if strip_tabs {
        let trimmed = line_without_newline.trim_start_matches('\t');
        (trimmed, line_without_newline.len() - trimmed.len())
    } else {
        (line_without_newline, 0)
    }
}

pub(crate) fn is_quoted_delimiter_variant(candidate_line: &str, delimiter: &str) -> bool {
    candidate_line != delimiter && trim_quote_like_wrappers(candidate_line) == delimiter
}

pub(crate) fn trim_quote_like_wrappers(text: &str) -> &str {
    text.trim_matches(|ch| matches!(ch, '\'' | '"' | '\\'))
}

pub(crate) fn is_spaced_tabstrip_close_line(line: &str, delimiter: &str) -> bool {
    if line.trim_start_matches('\t') == delimiter {
        return false;
    }

    let line_without_trailing_ws = line.trim_end_matches([' ', '\t']);
    let leading_len = line_without_trailing_ws.len()
        - line_without_trailing_ws
            .trim_start_matches([' ', '\t'])
            .len();
    if leading_len == 0 {
        return false;
    }

    let leading = &line_without_trailing_ws[..leading_len];
    let rest = &line_without_trailing_ws[leading_len..];
    leading.contains(' ') && rest == delimiter
}
