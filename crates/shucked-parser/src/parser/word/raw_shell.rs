use super::super::*;

impl<'a> Parser<'a> {
    pub(in crate::parser) fn current_zsh_glob_word_from_source(&mut self) -> Option<Word> {
        let kind = self.current_token_kind?;
        // Outside zsh `(#` is an unexpected `(` followed by a comment, as bash reads it.
        if !matches!(kind, TokenKind::LeftParen | TokenKind::Word)
            || !self.dialect.features().zsh_glob_qualifiers
        {
            return None;
        }

        let start = self.current_span.start;
        if !self.source_word_contains_zsh_glob_control(start) {
            return None;
        }
        let (text, end) = self.scan_source_word(start)?;
        if !text.contains("(#") {
            return None;
        }
        let span = Span::from_positions(start, end);
        if self.zsh_glob_word_parsing_enabled_at(span.start.offset())
            && let Some(word) = self.maybe_parse_zsh_qualified_glob_word(&text, span, true)
        {
            return Some(word);
        }

        Some(self.parse_word_with_context(&text, span, start, true))
    }

    /// In zsh argument position a leading `(` starts a glob-group word, not a subshell.
    pub(in crate::parser) fn relex_current_paren_as_zsh_glob_word(&mut self) -> bool {
        let open_depth = match self.current_token_kind {
            Some(TokenKind::LeftParen) => 1,
            Some(TokenKind::DoubleLeftParen) => 2,
            _ => return false,
        };
        if self.dialect != ShellDialect::Zsh || !self.lookahead_comes_from_lexer() {
            return false;
        }

        let start = self.current_span.start;
        let Some(token) = self
            .lexer
            .read_zsh_glob_group_word_after_open_paren(start, open_depth)
        else {
            return false;
        };

        self.discard_lookahead_from(start.offset());
        self.set_current_spanned(token);
        true
    }

    /// Restarts lexing at a boundary a source scan settled inside the current token.
    pub(in crate::parser) fn relex_from_source_offset(&mut self, offset: usize) -> bool {
        if !self.lookahead_comes_from_lexer()
            || !self.lexer.rewind_from_cursor_to_source_offset(offset)
        {
            return false;
        }

        self.discard_lookahead_from(offset);
        self.advance();
        true
    }

    /// Advances the token cursor to `end`, splitting a straddling `))` or re-lexing from `end`.
    pub(in crate::parser) fn advance_to_source_offset(&mut self, end: usize) {
        while self.current_token.is_some() && self.current_span.start.offset() < end {
            if self.current_span.end.offset() > end {
                if self.at(TokenKind::DoubleRightParen) {
                    let (_, second_span) = Self::split_double_right_paren(self.current_span);
                    self.set_current_kind(TokenKind::RightParen, second_span);
                    break;
                }
                if self.relex_from_source_offset(end) {
                    break;
                }
            }
            self.advance();
        }
    }

    pub(in crate::parser) fn lookahead_comes_from_lexer(&self) -> bool {
        self.synthetic_tokens.is_empty()
            && self.alias_replays.is_empty()
            && self
                .current_token
                .as_ref()
                .is_some_and(|token| !token.flags.is_synthetic())
            && self
                .peeked_token
                .as_ref()
                .is_none_or(|token| !token.flags.is_synthetic())
    }

    pub(in crate::parser) fn discard_lookahead_from(&mut self, offset: usize) {
        self.peeked_token = None;
        while self
            .comments
            .last()
            .is_some_and(|comment| usize::from(comment.range.start()) >= offset)
        {
            self.comments.pop();
        }
    }

    pub(in crate::parser) fn source_word_contains_zsh_glob_control(&self, start: Position) -> bool {
        if start.offset() >= self.input.len() {
            return false;
        }

        let source = &self.input[start.offset()..];
        let mut chars = source.chars().peekable();
        let mut cursor = start;
        let mut paren_depth = 0_i32;
        let mut brace_depth = 0_i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut in_backtick = false;
        let mut escaped = false;
        let mut prev_char = None;

        while let Some(&ch) = chars.peek() {
            if !in_single
                && !in_double
                && !in_backtick
                && paren_depth == 0
                && brace_depth == 0
                && matches!(ch, ' ' | '\t' | '\n' | ';' | '|' | '&' | '>' | '<' | ')')
            {
                let Some(range_len) = self.zsh_numeric_range_len_at(ch, cursor) else {
                    break;
                };
                for _ in 0..range_len {
                    prev_char = Some(Self::next_word_char_unwrap(&mut chars, &mut cursor));
                }
                continue;
            }

            let ch = Self::next_word_char_unwrap(&mut chars, &mut cursor);
            if !in_single && !in_double && !in_backtick && prev_char == Some('(') && ch == '#' {
                return true;
            }

            if escaped {
                escaped = false;
                prev_char = Some(ch);
                continue;
            }

            match ch {
                '\\' if !in_single => escaped = true,
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '`' if !in_single => in_backtick = !in_backtick,
                '(' if !in_single && !in_double => paren_depth += 1,
                ')' if !in_single && !in_double && paren_depth > 0 => paren_depth -= 1,
                '{' if !in_single && !in_double => brace_depth += 1,
                '}' if !in_single && !in_double && brace_depth > 0 => brace_depth -= 1,
                _ => {}
            }

            prev_char = Some(ch);
        }

        false
    }

    fn zsh_numeric_range_len_at(&self, ch: char, cursor: Position) -> Option<usize> {
        if ch != '<' || self.dialect != ShellDialect::Zsh {
            return None;
        }
        lexer::zsh_numeric_range_prefix_len(self.input.get(cursor.offset()..)?)
    }

    pub(in crate::parser) fn scan_source_word(
        &self,
        start: Position,
    ) -> Option<(String, Position)> {
        if start.offset() >= self.input.len() {
            return None;
        }

        let source = &self.input[start.offset()..];
        let mut chars = source.chars().peekable();
        let mut cursor = start;
        let mut text = String::new();
        let mut paren_depth = 0_i32;
        let mut brace_depth = 0_i32;
        let mut in_single = false;
        let mut in_double = false;
        let mut in_backtick = false;
        let mut escaped = false;

        while let Some(&ch) = chars.peek() {
            if !in_single
                && !in_double
                && !in_backtick
                && paren_depth == 0
                && brace_depth == 0
                && matches!(ch, ' ' | '\t' | '\n' | ';' | '|' | '&' | '>' | '<' | ')')
            {
                let Some(range_len) = self.zsh_numeric_range_len_at(ch, cursor) else {
                    break;
                };
                for _ in 0..range_len {
                    text.push(Self::next_word_char_unwrap(&mut chars, &mut cursor));
                }
                continue;
            }

            let ch = Self::next_word_char_unwrap(&mut chars, &mut cursor);
            text.push(ch);

            if escaped {
                escaped = false;
                continue;
            }

            match ch {
                '\\' if !in_single => escaped = true,
                '\'' if !in_double => in_single = !in_single,
                '"' if !in_single => in_double = !in_double,
                '`' if !in_single => in_backtick = !in_backtick,
                '(' if !in_single && !in_double => paren_depth += 1,
                ')' if !in_single && !in_double && paren_depth > 0 => paren_depth -= 1,
                '{' if !in_single && !in_double => brace_depth += 1,
                '}' if !in_single && !in_double && brace_depth > 0 => brace_depth -= 1,
                _ => {}
            }
        }

        (!text.is_empty()).then_some((text, cursor))
    }

    pub(in crate::parser) fn token_source_like_word_text(
        &self,
        token: &LexedToken<'a>,
    ) -> Option<Cow<'a, str>> {
        token
            .source_slice(self.input)
            .map(Cow::Borrowed)
            .or_else(|| {
                (token.span.start.offset() <= token.span.end.offset()
                    && token.span.end.offset() <= self.input.len())
                .then(|| {
                    Cow::Borrowed(&self.input[token.span.start.offset()..token.span.end.offset()])
                })
            })
            .or_else(|| token.word_string().map(Cow::Owned))
    }

    pub(in crate::parser) fn current_source_like_word_text(&self) -> Option<Cow<'a, str>> {
        self.current_token_kind
            .filter(|kind| kind.is_word_like())
            .and(self.current_token.as_ref())
            .and_then(|token| self.token_source_like_word_text(token))
    }

    pub(in crate::parser) fn current_source_like_word_text_or_error(
        &self,
        context: &'static str,
    ) -> Result<Cow<'a, str>> {
        self.current_source_like_word_text().ok_or_else(|| {
            self.error(format!(
                "internal parser error: missing source text for {context}"
            ))
        })
    }
}
