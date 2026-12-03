use shucked_ast::Span;

use crate::{Checker, Diagnostic, Edit, Fix, FixAvailability, Rule, Violation};

pub struct HeredocMissingEnd;

impl Violation for HeredocMissingEnd {
    const FIX_AVAILABILITY: FixAvailability = FixAvailability::Sometimes;

    fn rule() -> Rule {
        Rule::HeredocMissingEnd
    }

    fn message(&self) -> String {
        "this here-document is missing its closing marker".to_owned()
    }

    fn fix_title(&self) -> Option<String> {
        Some("append the missing heredoc closing marker".to_owned())
    }
}

pub fn heredoc_missing_end(checker: &mut Checker) {
    let source = checker.source();
    let source_facts = checker.facts().source_facts();
    let mut diagnostics = source_facts
        .heredoc_missing_end_facts()
        .iter()
        .map(|&(span, body_end)| {
            let diagnostic = Diagnostic::new(HeredocMissingEnd, span);
            match heredoc_closer_fix(span, body_end, source) {
                Some(fix) => diagnostic.with_fix(fix),
                None => diagnostic,
            }
        })
        .collect::<Vec<_>>();
    // The shells never match a closer with trailing blanks, so the body runs to end of file.
    diagnostics.extend(
        source_facts
            .heredoc_trailing_blank_closer_facts()
            .iter()
            .map(|&(redirect_span, blanks)| {
                Diagnostic::new(HeredocMissingEnd, redirect_span).with_fix(Fix::unsafe_edit(
                    Edit::deletion_at(blanks.start.offset(), blanks.end.offset()),
                ))
            }),
    );

    for diagnostic in diagnostics {
        checker.report_diagnostic_dedup(diagnostic);
    }
}

fn heredoc_closer_fix(span: Span, body_end: usize, source: &str) -> Option<Fix> {
    let marker = heredoc_marker_from_redirect_span(span, source)?;
    let before_end = source.get(..body_end)?;
    if marker.is_empty() {
        return None;
    }
    let prefix = if before_end.is_empty() || before_end.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Some(Fix::safe_edit(Edit::insertion(
        body_end,
        format!("{prefix}{marker}\n"),
    )))
}

fn heredoc_marker_from_redirect_span(span: Span, source: &str) -> Option<String> {
    let text = span.slice(source).trim();
    let marker = text
        .strip_prefix("<<-")
        .or_else(|| text.strip_prefix("<<"))?
        .trim();
    Some(
        marker
            .trim_matches(|ch| matches!(ch, '\'' | '"' | '\\'))
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use crate::test::{test_snippet, test_snippet_with_fix};
    use crate::{Applicability, LinterSettings, Rule};

    #[test]
    fn reports_heredoc_without_a_closing_marker() {
        let source = "\
#!/bin/sh
cat <<MARK
line
";
        let diagnostics = test_snippet(source, &LinterSettings::for_rule(Rule::HeredocMissingEnd));

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].span.start.line(), 2);
        assert_eq!(diagnostics[0].span.slice(source), "<<MARK");
    }

    #[test]
    fn applies_safe_fix_by_appending_missing_heredoc_marker() {
        let source = "#!/bin/sh\ncat <<MARK\nline\n";
        let result = test_snippet_with_fix(
            source,
            &LinterSettings::for_rule(Rule::HeredocMissingEnd),
            Applicability::Safe,
        );

        assert_eq!(result.fixes_applied, 1);
        assert_eq!(result.fixed_source, "#!/bin/sh\ncat <<MARK\nline\nMARK\n");
        assert!(result.fixed_diagnostics.is_empty());
    }

    #[test]
    fn closes_heredoc_left_open_at_the_end_of_backticks() {
        let source = "#!/bin/bash\nx=`cat <<MARK\nline`\necho \"$x\"\n";
        let result = test_snippet_with_fix(
            source,
            &LinterSettings::for_rule(Rule::HeredocMissingEnd),
            Applicability::Safe,
        );

        assert_eq!(result.fixes_applied, 1);
        assert_eq!(
            result.fixed_source,
            "#!/bin/bash\nx=`cat <<MARK\nline\nMARK\n`\necho \"$x\"\n"
        );
        assert!(result.fixed_diagnostics.is_empty());
    }

    #[test]
    fn reports_unclosed_empty_delimiter_heredoc() {
        let source = "\
#!/bin/sh
cat <<''
line
";
        let diagnostics = test_snippet(source, &LinterSettings::for_rule(Rule::HeredocMissingEnd));

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].span.start.line(), 2);
        assert_eq!(diagnostics[0].span.slice(source), "<<''");
    }

    #[test]
    fn ignores_closed_heredoc_even_when_delimiter_has_no_trailing_newline() {
        let source = "#!/bin/sh\ncat <<MARK\nline\nMARK";
        let diagnostics = test_snippet(source, &LinterSettings::for_rule(Rule::HeredocMissingEnd));

        assert!(diagnostics.is_empty());
    }

    #[test]
    fn reports_closer_with_trailing_blanks_that_the_shell_skips() {
        let source = "\
#!/bin/bash
cat <<MARK
line
MARK \t
cat <<-'TAB'
\tline
\tTAB\t
echo after
";
        let diagnostics = test_snippet(source, &LinterSettings::for_rule(Rule::HeredocMissingEnd));

        assert_eq!(
            diagnostics
                .iter()
                .map(|diagnostic| diagnostic.span.slice(source))
                .collect::<Vec<_>>(),
            ["<<MARK", "<<-'TAB'"]
        );
    }

    #[test]
    fn reports_blank_line_with_spaces_after_empty_delimiter_heredoc() {
        let source = "#!/bin/bash\ncat <<''\nline\n  \necho after\n";
        let result = test_snippet_with_fix(
            source,
            &LinterSettings::for_rule(Rule::HeredocMissingEnd),
            Applicability::Unsafe,
        );

        assert_eq!(result.fixes_applied, 1);
        assert_eq!(
            result.fixed_source,
            "#!/bin/bash\ncat <<''\nline\n\necho after\n"
        );
        assert!(result.fixed_diagnostics.is_empty());
    }

    #[test]
    fn applies_unsafe_fix_by_trimming_blanks_after_the_closer() {
        let source = "#!/bin/sh\ncat <<MARK\nline\nMARK  \necho after\n";
        let result = test_snippet_with_fix(
            source,
            &LinterSettings::for_rule(Rule::HeredocMissingEnd),
            Applicability::Unsafe,
        );

        assert_eq!(result.fixes_applied, 1);
        assert_eq!(
            result.fixed_source,
            "#!/bin/sh\ncat <<MARK\nline\nMARK\necho after\n"
        );
        assert!(result.fixed_diagnostics.is_empty());
    }
}
