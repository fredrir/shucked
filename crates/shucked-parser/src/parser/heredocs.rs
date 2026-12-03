use super::*;
use smallvec::SmallVec;

impl<'a> Parser<'a> {
    pub(super) fn current_static_heredoc_delimiter(&mut self) -> Option<(Word, String, bool)> {
        let word = self.current_word_ref()?.clone();
        let token_is_synthetic = self
            .current_token
            .as_ref()
            .is_some_and(|token| token.flags.is_synthetic());
        // Alias-expanded tokens carry spans that do not address their own text.
        let quoted = word.has_quoted_parts()
            || if token_is_synthetic {
                self.current_token_has_quoting()
            } else {
                heredoc_delimiter_source_is_quoted(word.span.slice(self.input))
            };
        let delimiter_text = match self.current_static_token_text() {
            Some(text) => text,
            None => self.literal_word_text(&word)?,
        };
        Some((word, delimiter_text, quoted))
    }

    pub(super) fn strip_heredoc_tabs(content: String) -> String {
        let had_trailing_newline = content.ends_with('\n');
        let mut stripped: String = content
            .lines()
            .map(|line: &str| line.trim_start_matches('\t'))
            .collect::<Vec<_>>()
            .join("\n");
        if had_trailing_newline {
            stripped.push('\n');
        }
        stripped
    }

    pub(super) fn consume_heredoc_redirect(
        &mut self,
        strip_tabs: bool,
        redirects: &mut SmallVec<[Redirect; 1]>,
        fd_var: Option<Name>,
        fd_var_span: Option<Span>,
        strict: bool,
        collect_trailing_redirects: bool,
    ) -> Result<bool> {
        let token_span = self.current_span;
        let operator_span = self.current_redirect_operator_span();
        self.advance();
        let Some((raw_delimiter, delimiter_text, quoted)) = self.current_static_heredoc_delimiter()
        else {
            if strict {
                return Err(Error::parse(
                    "expected static heredoc delimiter".to_string(),
                ));
            }
            return Ok(false);
        };

        let delimiter_span = raw_delimiter.span;
        let delimiter = HeredocDelimiter {
            raw: raw_delimiter,
            cooked: delimiter_text.as_str().into(),
            span: delimiter_span,
            quoted,
            expands_body: !quoted,
            strip_tabs,
        };

        let alias_heredoc = self
            .current_token
            .as_ref()
            .is_some_and(|token| token.flags.is_synthetic())
            .then(|| {
                self.alias_replays
                    .last_mut()
                    .and_then(AliasReplay::take_heredoc)
            })
            .flatten();
        let source_backed = alias_heredoc.is_none();
        // Where the body text that comes from an open alias heredoc is replayed, and its length.
        let mut alias_text = None;
        let heredoc = match alias_heredoc {
            Some(AliasHeredoc::Closed(heredoc)) => heredoc,
            Some(AliasHeredoc::Open {
                complete_lines,
                mut last_line,
            }) => {
                // zsh puts a space between the alias text and the rest of the line.
                if self.dialect == ShellDialect::Zsh {
                    last_line.push(' ');
                }
                alias_text = self
                    .alias_replays
                    .last()
                    .map(|replay| (replay.base, complete_lines.len() + last_line.len()));
                self.lexer.read_heredoc_after_alias_text(
                    complete_lines,
                    last_line,
                    &delimiter_text,
                    strip_tabs,
                )
            }
            None => self.lexer.read_heredoc(&delimiter_text, strip_tabs),
        };
        let mut content_span = heredoc.content_span;
        let raw_content = heredoc.content;
        let alias_text = alias_text.map(|(base, len): (Position, usize)| {
            // A closer on the joined line leaves only the complete alias lines in the body.
            let len = len.min(raw_content.len());
            let span = Span::from_positions(base, base.advanced_by(&raw_content[..len]));
            content_span = Span::from_positions(span.start, content_span.end);
            (span, len)
        });
        let stripped_content = strip_tabs.then(|| Self::strip_heredoc_tabs(raw_content.clone()));

        let body = if quoted {
            HeredocBody::literal_with_span(stripped_content.unwrap_or(raw_content), content_span)
                .with_source_backed(source_backed && !strip_tabs)
        } else {
            let mut body = match alias_text {
                Some((alias_span, len)) => {
                    let mut body =
                        self.decode_heredoc_body_text(&raw_content[..len], alias_span, false);
                    let input_span =
                        Span::from_positions(heredoc.content_span.start, content_span.end);
                    let mut rest =
                        self.decode_heredoc_body_text(&raw_content[len..], input_span, false);
                    // The body is not source backed as a whole, so its input parts own their text.
                    let owning = SourceOwningRebase {
                        base: Position::new(),
                        source: self.input,
                    };
                    for part in &mut rest.parts {
                        Self::rebase_heredoc_body_part(part, owning);
                    }
                    body.parts.extend(rest.parts);
                    body.span = content_span;
                    body
                }
                None => self.decode_heredoc_body_text(&raw_content, content_span, source_backed),
            };
            if strip_tabs {
                self.strip_tab_indentation_from_heredoc_body(&mut body);
                body.source_backed = false;
            }
            body
        };

        redirects.push(Redirect {
            fd: None,
            fd_var,
            fd_var_span,
            kind: if strip_tabs {
                RedirectKind::HereDocStrip
            } else {
                RedirectKind::HereDoc
            },
            operator_span,
            span: self.hull(token_span, delimiter.span),
            target: RedirectTarget::Heredoc(Box::new(Heredoc {
                delimiter,
                body,
                terminated: heredoc.terminated,
                closer_trailing_blanks: heredoc.closer_trailing_blanks,
            })),
        });

        // Advance so re-injected rest-of-line tokens are picked up.
        self.advance();

        if collect_trailing_redirects {
            self.collect_trailing_redirects(redirects)?;
        }

        Ok(true)
    }

    fn strip_tab_indentation_from_heredoc_body(&self, body: &mut HeredocBody) {
        let mut at_line_start = true;
        let mut parts = Vec::with_capacity(body.parts.len());

        for mut part in body.parts.drain(..) {
            match &mut part.kind {
                HeredocBodyPart::Literal(text) => {
                    let original = text.as_str(self.input, part.span);
                    let stripped = strip_heredoc_literal_indentation(original, &mut at_line_start);
                    if stripped.is_empty() {
                        continue;
                    }
                    *text = LiteralText::owned(stripped);
                }
                _ => {
                    update_line_start_state(part.span.slice(self.input), &mut at_line_start);
                }
            }
            parts.push(part);
        }

        body.parts = parts;
    }
    /// Parse redirections that follow a compound command (>, >>, 2>, etc.)
    pub(super) fn parse_heredoc_redirect(
        &mut self,
        strip_tabs: bool,
        redirects: &mut SmallVec<[Redirect; 1]>,
        fd_var: Option<Name>,
        fd_var_span: Option<Span>,
    ) -> Result<()> {
        self.consume_heredoc_redirect(strip_tabs, redirects, fd_var, fd_var_span, true, true)?;
        Ok(())
    }

    /// Consume redirect tokens that follow a heredoc on the same line.
    pub(super) fn collect_trailing_redirects(
        &mut self,
        redirects: &mut SmallVec<[Redirect; 1]>,
    ) -> Result<()> {
        while self.consume_non_heredoc_redirect(redirects, None, None, false)? {}
        Ok(())
    }
}

fn heredoc_delimiter_source_is_quoted(raw: &str) -> bool {
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' | '"' => return true,
            '\\' if chars.next() != Some('\n') => return true,
            _ => {}
        }
    }
    false
}

fn strip_heredoc_literal_indentation(text: &str, at_line_start: &mut bool) -> String {
    let mut stripped = String::with_capacity(text.len());

    for ch in text.chars() {
        if *at_line_start && ch == '\t' {
            continue;
        }

        stripped.push(ch);
        *at_line_start = ch == '\n';
    }

    stripped
}

fn update_line_start_state(text: &str, at_line_start: &mut bool) {
    for ch in text.chars() {
        *at_line_start = ch == '\n';
    }
}
