use super::*;
use smallvec::SmallVec;

impl<'a> Parser<'a> {
    pub(super) fn fd_var_gap_allows_attachment(gap: &str) -> bool {
        if gap.is_empty() {
            return true;
        }

        let mut remaining = gap;
        while !remaining.is_empty() {
            if let Some(stripped) = remaining.strip_prefix("\\\r\n") {
                remaining = stripped;
                continue;
            }
            if let Some(stripped) = remaining.strip_prefix("\\\n") {
                remaining = stripped;
                continue;
            }
            return false;
        }

        true
    }

    pub(super) fn fd_var_from_text(text: &str, span: Span) -> Option<(Name, Span)> {
        if !text.starts_with('{') || !text.ends_with('}') || text.len() <= 2 {
            return None;
        }

        let inner = &text[1..text.len() - 1];
        if !inner.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return None;
        }

        let start = span.start.advanced_by("{");
        let span = Span::from_positions(start, start.advanced_by(inner));
        Some((Name::from(inner), span))
    }

    pub(super) fn current_fd_var(&mut self) -> Option<(Name, Span)> {
        if let Some(token) = self.current_token.as_ref()
            && token.kind == TokenKind::Word
            && let Some(word) = token.word()
            && let Some(segment) = word.single_segment()
            && segment.kind() == LexedWordSegmentKind::Plain
            && !Self::word_text_needs_parse(segment.as_str())
            && let Some(fd_var) = Self::fd_var_from_text(
                segment.as_str(),
                segment.span().unwrap_or(self.current_span),
            )
        {
            return Some(fd_var);
        }

        let word = self.current_word_ref()?.clone();
        let text = self.literal_word_text(&word)?;
        Self::fd_var_from_text(&text, word.span)
    }

    pub(super) fn is_redirect_kind(kind: TokenKind) -> bool {
        REDIRECT_TOKENS.contains(kind)
    }

    pub(super) fn current_fd_value(&self) -> Option<i32> {
        self.current_token.as_ref().and_then(LexedToken::fd_value)
    }

    pub(super) fn current_fd_pair(&self) -> Option<(i32, i32)> {
        self.current_token
            .as_ref()
            .and_then(LexedToken::fd_pair_value)
    }
    pub(super) fn redirect_supports_fd_var(&self, kind: TokenKind) -> bool {
        match kind {
            TokenKind::RedirectOut
            | TokenKind::Clobber
            | TokenKind::RedirectAppend
            | TokenKind::RedirectIn
            | TokenKind::RedirectReadWrite
            | TokenKind::HereString
            | TokenKind::DupOutput
            | TokenKind::DupInput => true,
            TokenKind::RedirectBoth | TokenKind::RedirectBothAppend => {
                self.dialect == ShellDialect::Zsh
            }
            _ => false,
        }
    }

    pub(super) fn maybe_expect_word(&mut self, strict: bool) -> Result<Option<Word>> {
        if strict {
            self.expect_word().map(Some)
        } else {
            Ok(self.expect_word().ok())
        }
    }

    /// Span of the current redirect operator as written, without a leading descriptor number.
    pub(super) fn current_redirect_operator_span(&self) -> Span {
        let span = self.current_span;
        let text = span.slice(self.input);
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        let operator = &text[digits..];
        let operator = match self.current_token_kind {
            Some(TokenKind::DupFd | TokenKind::DupFdIn | TokenKind::DupFdClose) => {
                operator.get(..2).unwrap_or(operator)
            }
            _ => operator,
        };
        let start = span.start.advanced_by(&text[..digits]);
        Span::from_positions(start, start.advanced_by(operator))
    }

    pub(super) fn consume_non_heredoc_redirect(
        &mut self,
        redirects: &mut SmallVec<[Redirect; 1]>,
        fd_var: Option<Name>,
        fd_var_span: Option<Span>,
        strict: bool,
    ) -> Result<bool> {
        let Some(token_kind) = self.current_token_kind else {
            return Ok(false);
        };
        let token_fd = self.current_fd_value();
        let (kind, fd) = match token_kind {
            TokenKind::RedirectOut => (RedirectKind::Output, token_fd),
            TokenKind::Clobber => (RedirectKind::Clobber, token_fd),
            TokenKind::RedirectAppend => (RedirectKind::Append, None),
            TokenKind::RedirectIn => (RedirectKind::Input, None),
            TokenKind::RedirectReadWrite => (RedirectKind::ReadWrite, None),
            TokenKind::HereString => (RedirectKind::HereString, None),
            TokenKind::RedirectBoth => (RedirectKind::OutputBoth, token_fd),
            TokenKind::RedirectBothAppend => (RedirectKind::AppendBoth, token_fd),
            TokenKind::DupOutput => (RedirectKind::DupOutput, Some(1)),
            TokenKind::DupInput => (RedirectKind::DupInput, Some(0)),
            TokenKind::RedirectFd => (RedirectKind::Output, Some(token_fd.unwrap_or_default())),
            TokenKind::RedirectFdAppend => {
                (RedirectKind::Append, Some(token_fd.unwrap_or_default()))
            }
            TokenKind::RedirectFdReadWrite => {
                (RedirectKind::ReadWrite, Some(token_fd.unwrap_or_default()))
            }
            TokenKind::RedirectFdIn => (RedirectKind::Input, Some(token_fd.unwrap_or_default())),
            TokenKind::DupFd | TokenKind::DupFdIn => {
                let kind = if token_kind == TokenKind::DupFd {
                    RedirectKind::DupOutput
                } else {
                    RedirectKind::DupInput
                };
                (kind, Some(self.current_fd_pair().unwrap_or_default().0))
            }
            TokenKind::DupFdClose => (RedirectKind::DupInput, Some(token_fd.unwrap_or_default())),
            _ => return Ok(false),
        };
        let fd = if fd_var.is_some() { None } else { fd };
        let synthetic_target = match token_kind {
            TokenKind::DupFd | TokenKind::DupFdIn => {
                let (_, target_fd) = self.current_fd_pair().unwrap_or_default();
                Some(Word::literal(target_fd.to_string()))
            }
            TokenKind::DupFdClose => Some(Word::literal("-")),
            _ => None,
        };
        let token_span = self.current_span;
        let operator_span = self.current_redirect_operator_span();
        self.advance();

        let (target, span) = match synthetic_target {
            Some(target) => (target, token_span),
            None => {
                let Some(target) = self.maybe_expect_word(strict)? else {
                    return Ok(true);
                };
                let span = Self::redirect_span(token_span, &target);
                (target, span)
            }
        };
        redirects.push(Redirect {
            fd,
            fd_var,
            fd_var_span,
            kind,
            operator_span,
            span,
            target: RedirectTarget::Word(target),
        });
        Ok(true)
    }

    pub(super) fn parse_trailing_redirects(&mut self) -> SmallVec<[Redirect; 1]> {
        let mut redirects = SmallVec::<[Redirect; 1]>::new();
        let mut pending_fd_var = None;
        loop {
            let current_end = self.current_span.end.offset();
            let next_token = self
                .peek_next()
                .map(|token| (token.kind, token.span.start.offset()));
            let input_len = self.input.len();
            if pending_fd_var.is_none()
                && let Some((fd_var, fd_var_span)) = self.current_fd_var()
                && let Some((next_kind, next_start)) = next_token
                && Self::is_redirect_kind(next_kind)
                && current_end <= next_start
                && next_start <= input_len
                && Self::fd_var_gap_allows_attachment(&self.input[current_end..next_start])
            {
                pending_fd_var = Some((fd_var, fd_var_span));
                self.advance();
                continue;
            }

            match self.current_token_kind {
                Some(TokenKind::HereDoc) | Some(TokenKind::HereDocStrip) => {
                    let strip_tabs = self.at(TokenKind::HereDocStrip);
                    let (fd_var, fd_var_span) = pending_fd_var.take().unzip();
                    if !self
                        .consume_heredoc_redirect(
                            strip_tabs,
                            &mut redirects,
                            fd_var,
                            fd_var_span,
                            false,
                            false,
                        )
                        .unwrap_or(false)
                    {
                        break;
                    }
                    continue;
                }
                Some(kind) => {
                    let (fd_var, fd_var_span) = if self.redirect_supports_fd_var(kind) {
                        pending_fd_var.take().unzip()
                    } else {
                        let _ = pending_fd_var.take();
                        (None, None)
                    };

                    if self
                        .consume_non_heredoc_redirect(&mut redirects, fd_var, fd_var_span, false)
                        .unwrap_or(false)
                    {
                        continue;
                    }
                    break;
                }
                None => break,
            }
        }
        redirects
    }
}
