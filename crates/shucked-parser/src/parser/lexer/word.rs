use super::*;

impl<'a> Lexer<'a> {
    /// Check if this is a file descriptor redirect (e.g., 2>, 2>>, 2>&1)
    /// or just a regular word starting with a digit
    pub(in crate::parser) fn read_word_or_fd_redirect(&mut self) -> Option<LexedToken<'a>> {
        if let Some(first_digit) = self.peek_char().filter(|ch| ch.is_ascii_digit()) {
            let Some(fd) = first_digit.to_digit(10) else {
                unreachable!("peeked ASCII digit should convert to a base-10 digit");
            };
            let fd = fd as i32;

            match (self.second_char(), self.third_char()) {
                (Some('>'), Some('>')) => {
                    let fourth = self.fourth_char();
                    if self.zsh_syntax_enabled() && fourth == Some('&') {
                        let suffix = self.lookahead_chars().nth(4);
                        let len = 4 + usize::from(self.is_zsh_clobber_suffix(suffix));
                        self.consume_ascii_chars(len);
                        return Some(LexedToken::fd(TokenKind::RedirectBothAppend, fd));
                    }
                    let clobber = self.is_zsh_clobber_suffix(fourth);
                    self.consume_ascii_chars(3 + usize::from(clobber));
                    return Some(LexedToken::fd(TokenKind::RedirectFdAppend, fd));
                }
                (Some('>'), Some('|')) => {
                    self.consume_ascii_chars(3);
                    return Some(LexedToken::fd(TokenKind::Clobber, fd));
                }
                (Some('>'), third) if self.is_zsh_clobber_suffix(third) => {
                    self.consume_ascii_chars(3);
                    return Some(LexedToken::fd(TokenKind::Clobber, fd));
                }
                (Some('>'), Some('&')) if self.is_zsh_clobber_suffix(self.fourth_char()) => {
                    self.consume_ascii_chars(4);
                    return Some(LexedToken::fd(TokenKind::RedirectBoth, fd));
                }
                (Some('&'), Some('>')) if self.zsh_syntax_enabled() => {
                    self.consume_ascii_chars(3);
                    let kind = if self.peek_char() == Some('>') {
                        self.consume_ascii_chars(1);
                        TokenKind::RedirectBothAppend
                    } else {
                        TokenKind::RedirectBoth
                    };
                    if matches!(self.peek_char(), Some('|' | '!')) {
                        self.consume_ascii_chars(1);
                    }
                    return Some(LexedToken::fd(kind, fd));
                }
                (Some('>'), Some('&')) => {
                    self.consume_ascii_chars(3);

                    let mut target_str = String::with_capacity(4);
                    while let Some(c) = self.peek_char() {
                        if c.is_ascii_digit() {
                            target_str.push(c);
                            self.advance();
                        } else {
                            break;
                        }
                    }

                    if target_str.is_empty() {
                        return Some(LexedToken::fd(TokenKind::RedirectFd, fd));
                    }

                    let target_fd: i32 = target_str.parse().unwrap_or(1);
                    return Some(LexedToken::fd_pair(TokenKind::DupFd, fd, target_fd));
                }
                (Some('>'), _) => {
                    self.consume_ascii_chars(2);
                    return Some(LexedToken::fd(TokenKind::RedirectFd, fd));
                }
                (Some('<'), _) if self.zsh_numeric_range_len(1).is_some() => {}
                (Some('<'), Some('&')) => {
                    self.consume_ascii_chars(3);

                    let mut target_str = String::with_capacity(4);
                    while let Some(c) = self.peek_char() {
                        if c.is_ascii_digit() || c == '-' {
                            target_str.push(c);
                            self.advance();
                            if c == '-' {
                                break;
                            }
                        } else {
                            break;
                        }
                    }

                    if target_str == "-" {
                        return Some(LexedToken::fd(TokenKind::DupFdClose, fd));
                    }
                    let target_fd: i32 = target_str.parse().unwrap_or(0);
                    return Some(LexedToken::fd_pair(TokenKind::DupFdIn, fd, target_fd));
                }
                (Some('<'), Some('>')) => {
                    self.consume_ascii_chars(3);
                    return Some(LexedToken::fd(TokenKind::RedirectFdReadWrite, fd));
                }
                (Some('<'), Some('<')) => {}
                (Some('<'), _) => {
                    self.consume_ascii_chars(2);
                    return Some(LexedToken::fd(TokenKind::RedirectFdIn, fd));
                }
                _ => {}
            }
        }

        // Not a fd redirect pattern, read as regular word
        self.read_word()
    }

    pub(in crate::parser) fn read_word_starting_with(
        &mut self,
        _prefix: &str,
        start: Position,
    ) -> Option<LexedToken<'a>> {
        let segment = match self.read_unquoted_segment(start) {
            Ok(segment) => segment,
            Err(error) => return Some(LexedToken::error(error)),
        };
        if segment.as_str().is_empty() {
            return None;
        }
        let mut lexed_word = LexedWord::from_segment(segment);
        if let Err(error) = self.append_segmented_continuation(&mut lexed_word) {
            return Some(LexedToken::error(error));
        }
        Some(LexedToken::with_word_payload(TokenKind::Word, lexed_word))
    }

    pub(in crate::parser) fn read_word(&mut self) -> Option<LexedToken<'a>> {
        let start = self.current_position();

        if self.reinject_buf.is_empty() {
            let ascii_len = self.source_ascii_plain_word_len();
            let chunk = if ascii_len > 0
                && self
                    .cursor
                    .rest()
                    .as_bytes()
                    .get(ascii_len)
                    .is_none_or(|byte| byte.is_ascii())
            {
                self.consume_source_bytes(ascii_len);
                &self.input[start.offset()..self.offset]
            } else {
                let chunk = self.cursor.eat_while(Self::is_plain_word_char);
                self.advance_scanned_source_bytes(chunk.len());
                chunk
            };
            if !chunk.is_empty() {
                let next_is_numeric_range =
                    self.peek_char() == Some('<') && self.zsh_numeric_range_len(0).is_some();
                let takes_paren_suffix = self.peek_char() == Some('(')
                    && (chunk.ends_with('=')
                        || self.word_can_take_parenthesized_suffix(chunk)
                        || self.looks_like_zsh_alternative_glob_suffix(chunk)
                        || self.looks_like_zsh_glob_modifier_suffix(chunk)
                        || self.zsh_glob_group_char_len(0).is_some());
                let continues = takes_paren_suffix
                    || next_is_numeric_range
                    || matches!(
                        self.peek_char(),
                        Some(next)
                            if Self::is_word_char(next)
                                || next == '$'
                                || matches!(next, '\'' | '"' | '{' | '}')
                                || (next == '\\' && self.second_char() == Some('\n'))
                    );

                if !continues {
                    let end = self.current_position();
                    return Some(LexedToken::borrowed_word(
                        TokenKind::Word,
                        &self.input[start.offset()..self.offset],
                        Some(Span::from_positions(start, end)),
                    ));
                }

                if takes_paren_suffix || next_is_numeric_range {
                    return self.read_complex_word(start);
                }

                let end = self.current_position();
                return self.finish_segmented_word(LexedWord::borrowed(
                    LexedWordSegmentKind::Plain,
                    &self.input[start.offset()..self.offset],
                    Some(Span::from_positions(start, end)),
                ));
            }
        }

        self.read_complex_word(start)
    }

    pub(in crate::parser) fn finish_segmented_word(
        &mut self,
        mut lexed_word: LexedWord<'a>,
    ) -> Option<LexedToken<'a>> {
        if let Err(error) = self.append_segmented_continuation(&mut lexed_word) {
            return Some(LexedToken::error(error));
        }

        Some(LexedToken::with_word_payload(TokenKind::Word, lexed_word))
    }

    pub(in crate::parser) fn read_complex_word(
        &mut self,
        start: Position,
    ) -> Option<LexedToken<'a>> {
        match self.dollar_quote_after_continuations() {
            Some('\'') => return self.read_dollar_single_quoted_string(),
            Some('"') => return self.read_dollar_double_quoted_string(),
            _ => {}
        }

        let segment = match self.read_unquoted_segment(start) {
            Ok(segment) => segment,
            Err(error) => return Some(LexedToken::error(error)),
        };

        if segment.as_str().is_empty() {
            return None;
        }

        self.finish_segmented_word(LexedWord::from_segment(segment))
    }

    pub(in crate::parser) fn read_unquoted_segment(
        &mut self,
        start: Position,
    ) -> Result<LexedWordSegment<'a>, LexerError> {
        let mut word = (!self.reinject_buf.is_empty()).then(|| String::with_capacity(16));
        while let Some(ch) = self.peek_char() {
            if ch == '"' || ch == '\'' {
                break;
            } else if ch == '$' {
                let expansion_start = self.current_position();
                if self.dollar_quote_after_continuations().is_some()
                    && (self.current_position().offset() > start.offset()
                        || word.as_ref().is_some_and(|word| !word.is_empty()))
                {
                    break;
                }

                // Handle variable references and command substitution
                self.advance();

                Self::push_capture_char(&mut word, ch); // push the '$'
                self.skip_line_continuations_into(&mut word, start);

                // Check for $[ / $( / ${ forms before falling back to variable text.
                if self.peek_char() == Some('[') {
                    Self::push_capture_char(&mut word, '[');
                    self.advance();
                    if !self.read_legacy_arithmetic_into(&mut word, start) {
                        return Err(LexerError::new(
                            LexerErrorKind::CommandSubstitution,
                            expansion_start,
                        ));
                    }
                } else if self.peek_char() == Some('(') {
                    if self.second_char() == Some('(') {
                        if !self.read_arithmetic_expansion_into(&mut word) {
                            return Err(LexerError::new(
                                LexerErrorKind::CommandSubstitution,
                                expansion_start,
                            ));
                        }
                    } else {
                        Self::push_capture_char(&mut word, '(');
                        self.advance();
                        if !self.read_command_subst_into(&mut word) {
                            return Err(LexerError::new(
                                LexerErrorKind::CommandSubstitution,
                                expansion_start,
                            ));
                        }
                    }
                } else if self.peek_char() == Some('{') {
                    // ${VAR} format — track nested braces so ${a[${#b[@]}]}
                    // doesn't stop at the inner }.
                    Self::push_capture_char(&mut word, '{');
                    self.advance();
                    if let Err(kind) = self.read_param_expansion_into(&mut word, start, false) {
                        return Err(LexerError::new(kind, expansion_start));
                    }
                } else {
                    // Check for special single-character variables ($?, $#, $@, $*, $!, $$, $-, $0-$9)
                    if let Some(c) = self.peek_char() {
                        if matches!(c, '?' | '#' | '@' | '*' | '!' | '$' | '-')
                            || c.is_ascii_digit()
                        {
                            Self::push_capture_char(&mut word, c);
                            self.advance();
                        } else {
                            // Read variable name (alphanumeric + _)
                            while let Some(c) = self.peek_char() {
                                if c.is_ascii_alphanumeric() || c == '_' {
                                    Self::push_capture_char(&mut word, c);
                                    self.advance();
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                }
            } else if ch == '{' {
                self.word_brace_depth += 1;
                Self::push_capture_char(&mut word, ch);
                self.advance();
            } else if ch == '}' {
                if self.word_brace_depth > 0 {
                    self.word_brace_depth -= 1;
                } else if self.zsh_close_brace_ends_word() {
                    break;
                }
                Self::push_capture_char(&mut word, ch);
                self.advance();
            } else if ch == '`' {
                // Preserve legacy backticks verbatim so the parser can keep the
                // original syntax form.
                let capture_end = self.current_position();
                self.ensure_capture_from_source(&mut word, start, capture_end);
                Self::push_capture_char(&mut word, ch);
                self.advance(); // consume opening `
                let mut closed = false;
                while let Some(c) = self.peek_char() {
                    Self::push_capture_char(&mut word, c);
                    self.advance();
                    if c == '`' {
                        closed = true;
                        break;
                    }
                    if c == '\\'
                        && let Some(next) = self.peek_char()
                    {
                        Self::push_capture_char(&mut word, next);
                        self.advance();
                    }
                }
                if !closed {
                    return Err(LexerError::new(
                        LexerErrorKind::BacktickSubstitution,
                        capture_end,
                    ));
                }
            } else if ch == '\\' {
                let capture_end = self.current_position();
                self.ensure_capture_from_source(&mut word, start, capture_end);
                self.advance();
                if let Some(next) = self.peek_char() {
                    if next == '\n' {
                        // Line continuation: skip backslash + newline
                        self.advance();
                    } else {
                        // Escaped character: backslash quotes the next char
                        // (quote removal — only the literal char survives).
                        // Preserve source/decoded alignment with a sentinel so
                        // downstream word decoding keeps later spans anchored.
                        Self::push_capture_char(&mut word, '\x00');
                        Self::push_capture_char(&mut word, next);
                        self.advance();
                    }
                } else {
                    Self::push_capture_char(&mut word, '\\');
                }
            } else if ch == '('
                && self.current_word_surface_ends_with_char(start, &word, '=')
                && self.looks_like_assoc_assign()
            {
                // Associative compound assignment: var=([k]="v" ...) — keep entire
                // (...) as part of word so declare -A m=([k]="v") stays one token.
                Self::push_capture_char(&mut word, ch);
                self.advance();
                let mut depth = 1;
                while let Some(c) = self.peek_char() {
                    Self::push_capture_char(&mut word, c);
                    self.advance();
                    match c {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        '"' => {
                            while let Some(qc) = self.peek_char() {
                                Self::push_capture_char(&mut word, qc);
                                self.advance();
                                if qc == '"' {
                                    break;
                                }
                                if qc == '\\'
                                    && let Some(esc) = self.peek_char()
                                {
                                    Self::push_capture_char(&mut word, esc);
                                    self.advance();
                                }
                            }
                        }
                        '\'' => {
                            while let Some(qc) = self.peek_char() {
                                Self::push_capture_char(&mut word, qc);
                                self.advance();
                                if qc == '\'' {
                                    break;
                                }
                            }
                        }
                        '\\' => {
                            if let Some(esc) = self.peek_char() {
                                Self::push_capture_char(&mut word, esc);
                                self.advance();
                            }
                        }
                        _ => {}
                    }
                }
            } else if ch == '('
                && (self.current_word_surface_ends_with_extglob_prefix(start, &word)
                    || self.current_word_surface_can_take_zsh_glob_modifier_suffix(start, &word)
                    || self.zsh_syntax_enabled()
                        && text_ends_with_zsh_numeric_range(self.current_word_text(start, &word)))
            {
                // Extglob and zsh glob modifiers consume through matching )
                // including nested parens.
                Self::push_capture_char(&mut word, ch);
                self.advance();
                let mut depth = 1;
                while let Some(c) = self.peek_char() {
                    Self::push_capture_char(&mut word, c);
                    self.advance();
                    match c {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        '\\' => {
                            if let Some(esc) = self.peek_char() {
                                Self::push_capture_char(&mut word, esc);
                                self.advance();
                            }
                        }
                        _ => {}
                    }
                }
            } else if ch == '('
                && self
                    .current_word_surface_last_char(start, &word)
                    .is_some_and(|last| last != '=')
                && let Some(group_len) = self.zsh_glob_group_char_len(0)
            {
                for _ in 0..group_len {
                    let Some(group_char) = self.advance() else {
                        break;
                    };
                    Self::push_capture_char(&mut word, group_char);
                }
            } else if ch == '<'
                && let Some(range_len) = self.zsh_numeric_range_len(0)
            {
                for _ in 0..range_len {
                    if let Some(range_char) = self.advance() {
                        Self::push_capture_char(&mut word, range_char);
                    }
                }
            } else if Self::is_plain_word_char(ch) {
                if self.reinject_buf.is_empty() {
                    let ascii_len = self.source_ascii_plain_word_len();
                    let chunk = if ascii_len > 0
                        && self
                            .cursor
                            .rest()
                            .as_bytes()
                            .get(ascii_len)
                            .is_none_or(|byte| byte.is_ascii())
                    {
                        self.consume_source_bytes(ascii_len);
                        &self.input[self.offset - ascii_len..self.offset]
                    } else {
                        let chunk = self.cursor.eat_while(Self::is_plain_word_char);
                        self.advance_scanned_source_bytes(chunk.len());
                        chunk
                    };
                    Self::push_capture_str(&mut word, chunk);
                } else {
                    Self::push_capture_char(&mut word, ch);
                    self.advance();
                }
            } else {
                break;
            }
        }

        if let Some(word) = word {
            let span = Some(Span::from_positions(start, self.current_position()));
            Ok(LexedWordSegment::owned_with_spans(
                LexedWordSegmentKind::Plain,
                word,
                span,
                span,
            ))
        } else {
            let end = self.current_position();
            Ok(LexedWordSegment::borrowed(
                LexedWordSegmentKind::Plain,
                &self.input[start.offset()..self.offset],
                Some(Span::from_positions(start, end)),
            ))
        }
    }
    pub(in crate::parser) fn read_plain_continuation_segment(
        &mut self,
    ) -> Option<LexedWordSegment<'a>> {
        let start = self.current_position();

        if self.reinject_buf.is_empty() {
            let ascii_len = self.source_ascii_plain_word_len();
            let chunk = if ascii_len > 0
                && self
                    .cursor
                    .rest()
                    .as_bytes()
                    .get(ascii_len)
                    .is_none_or(|byte| byte.is_ascii())
            {
                self.consume_source_bytes(ascii_len);
                &self.input[start.offset()..self.offset]
            } else {
                let chunk = self.cursor.eat_while(Self::is_plain_word_char);
                self.advance_scanned_source_bytes(chunk.len());
                chunk
            };
            if chunk.is_empty() {
                return None;
            }

            let end = self.current_position();
            return Some(LexedWordSegment::borrowed(
                LexedWordSegmentKind::Plain,
                &self.input[start.offset()..self.offset],
                Some(Span::from_positions(start, end)),
            ));
        }

        let ch = self.peek_char()?;
        if !Self::is_plain_word_char(ch) {
            return None;
        }

        let mut text = String::with_capacity(16);
        while let Some(ch) = self.peek_char() {
            if !Self::is_plain_word_char(ch) {
                break;
            }
            text.push(ch);
            self.advance();
        }

        Some(LexedWordSegment::owned(LexedWordSegmentKind::Plain, text))
    }

    /// After a closing quote, read any adjacent quoted or unquoted word chars
    /// into `word`. Handles concatenation like `'foo'"bar"baz`.
    pub(in crate::parser) fn append_segmented_continuation(
        &mut self,
        word: &mut LexedWord<'a>,
    ) -> Result<(), LexerError> {
        loop {
            match self.peek_char() {
                Some('\\') if self.second_char() == Some('\n') => {
                    self.advance();
                    self.advance();
                    continue;
                }
                Some('\'') => {
                    word.push_segment(self.read_single_quoted_segment()?);
                }
                Some('"') => {
                    word.push_segment(self.read_double_quoted_segment()?);
                }
                Some('$') if self.dollar_quote_after_continuations() == Some('\'') => {
                    word.push_segment(self.read_dollar_single_quoted_segment()?);
                }
                Some('$') if self.dollar_quote_after_continuations() == Some('"') => {
                    word.push_segment(self.read_dollar_double_quoted_segment()?);
                }
                Some('(')
                    if self.lexed_word_can_take_parenthesized_suffix(word)
                        || self.looks_like_zsh_alternative_glob_suffix(&word.joined_text())
                        || self.looks_like_zsh_glob_modifier_suffix(&word.joined_text())
                        || self.lexed_word_has_zsh_numeric_range(word) =>
                {
                    let Some(segment) = self.read_parenthesized_word_suffix_segment() else {
                        unreachable!("peeked '(' should produce a suffix segment");
                    };
                    word.push_segment(segment);
                }
                Some('(') if !word.ends_with_plain_char('=') => {
                    let Some(group_len) = self.zsh_glob_group_char_len(0) else {
                        break;
                    };
                    word.push_segment(self.read_zsh_glob_group_segment(group_len));
                }
                _ => {
                    if let Some(segment) = self.read_plain_continuation_segment() {
                        word.push_segment(segment);
                        continue;
                    }

                    let start = self.current_position();
                    let plain = self.read_unquoted_segment(start)?;
                    if plain.as_str().is_empty() {
                        break;
                    }
                    word.push_segment(plain);
                }
            }
        }

        Ok(())
    }

    pub(in crate::parser) fn read_parenthesized_word_suffix_segment(
        &mut self,
    ) -> Option<LexedWordSegment<'a>> {
        debug_assert_eq!(self.peek_char(), Some('('));

        let start = self.current_position();
        let mut depth = 0usize;
        let mut escaped = false;
        let mut text = (!self.reinject_buf.is_empty()).then(|| String::with_capacity(16));

        while let Some(ch) = self.peek_char() {
            if let Some(text) = text.as_mut() {
                text.push(ch);
            }
            self.advance();

            if escaped {
                escaped = false;
                continue;
            }

            match ch {
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }

        let end = self.current_position();
        let span = Some(Span::from_positions(start, end));
        if let Some(text) = text {
            Some(LexedWordSegment::owned_with_spans(
                LexedWordSegmentKind::Plain,
                text,
                span,
                span,
            ))
        } else {
            Some(LexedWordSegment::borrowed_with_spans(
                LexedWordSegmentKind::Plain,
                &self.input[start.offset()..end.offset()],
                span,
                span,
            ))
        }
    }

    /// Check if { is followed by whitespace (brace group start)
    pub(in crate::parser) fn is_brace_group_start(&self) -> bool {
        let mut chars = self.lookahead_chars();
        // Skip the opening {
        if chars.next() != Some('{') {
            return false;
        }
        // If next char is whitespace or newline, it's a brace group
        matches!(chars.next(), Some(' ') | Some('\t') | Some('\n') | None)
    }

    /// Whether a `}` right after a word ends that word, which only happens in zsh.
    pub(in crate::parser) fn char_ends_brace_word(next: Option<char>) -> bool {
        matches!(
            next,
            None | Some(' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | ')')
        )
    }

    /// zsh splits an unmatched trailing `}` off a word as a closing brace, except in assignments.
    pub(in crate::parser) fn zsh_close_brace_ends_word(&mut self) -> bool {
        if self.current_zsh_options().is_none()
            || self.ignore_close_braces_enabled()
            || !Self::char_ends_brace_word(self.second_char())
        {
            return false;
        }
        !self.reinject_buf.is_empty()
            || !text_starts_with_assignment(
                self.input
                    .get(self.word_start_offset..self.offset)
                    .unwrap_or_default(),
            )
    }

    /// Peek ahead (without consuming) to see if `=(` starts an associative
    /// compound assignment like `([key]=val ...)`.  Returns true when the
    /// first non-whitespace char after `(` is `[`.
    pub(in crate::parser) fn looks_like_assoc_assign(&self) -> bool {
        let mut chars = self.lookahead_chars();
        // Skip the `(` we haven't consumed yet
        if chars.next() != Some('(') {
            return false;
        }
        // Skip optional whitespace
        for ch in chars {
            match ch {
                ' ' | '\t' => continue,
                '[' => return true,
                _ => return false,
            }
        }
        false
    }

    /// Extglob operators take a `(` in every dialect; glob qualifiers only exist in zsh.
    pub(in crate::parser) fn word_can_take_parenthesized_suffix(&self, text: &str) -> bool {
        text.ends_with(['@', '?', '*', '+', '!'])
            || self.zsh_syntax_enabled() && Self::looks_like_zsh_glob_qualifier_base(text)
    }

    pub(in crate::parser) fn looks_like_zsh_alternative_glob_suffix(
        &mut self,
        prefix: &str,
    ) -> bool {
        if self.current_zsh_options().is_none()
            || self.peek_char() != Some('(')
            || !prefix.ends_with('.')
        {
            return false;
        }

        let mut chars = self.lookahead_chars();
        if chars.next() != Some('(') {
            return false;
        }

        let mut depth = 1usize;
        let mut escaped = false;
        let mut saw_glob_marker = false;

        for ch in chars {
            if escaped {
                escaped = false;
                continue;
            }

            match ch {
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return saw_glob_marker;
                    }
                }
                '|' if depth == 1 => {
                    saw_glob_marker = true;
                }
                _ => {}
            }
        }

        false
    }

    pub(in crate::parser) fn looks_like_zsh_glob_modifier_suffix(&mut self, prefix: &str) -> bool {
        if self.current_zsh_options().is_none()
            || self.peek_char() != Some('(')
            || !prefix.contains('/')
        {
            return false;
        }

        let mut chars = self.lookahead_chars();
        matches!((chars.next(), chars.next()), (Some('('), Some(':')))
    }

    /// Chars from the cursor through the `)` closing a zsh glob group already `open_depth` deep.
    pub(in crate::parser) fn zsh_glob_group_char_len(
        &mut self,
        open_depth: usize,
    ) -> Option<usize> {
        if !self.zsh_bare_glob_groups_enabled() {
            return None;
        }
        scan_zsh_glob_group_char_len(self.lookahead_chars(), open_depth)
    }

    pub(in crate::parser) fn read_zsh_glob_group_segment(
        &mut self,
        char_len: usize,
    ) -> LexedWordSegment<'a> {
        let start = self.current_position();
        let mut text = (!self.reinject_buf.is_empty()).then(|| String::with_capacity(char_len));
        for _ in 0..char_len {
            let Some(ch) = self.advance() else {
                break;
            };
            Self::push_capture_char(&mut text, ch);
        }

        let end = self.current_position();
        let span = Some(Span::from_positions(start, end));
        match text {
            Some(text) => {
                LexedWordSegment::owned_with_spans(LexedWordSegmentKind::Plain, text, span, span)
            }
            None => LexedWordSegment::borrowed_with_spans(
                LexedWordSegmentKind::Plain,
                &self.input[start.offset()..end.offset()],
                span,
                span,
            ),
        }
    }

    /// Re-reads a `(` or `((` token in zsh argument position as a glob-group word.
    pub(in crate::parser) fn read_zsh_glob_group_word_after_open_paren(
        &mut self,
        start: Position,
        open_depth: usize,
    ) -> Option<LexedToken<'a>> {
        if !self.zsh_bare_glob_groups_enabled() {
            return None;
        }
        let body_offset = start.offset() + open_depth;
        let group_len =
            scan_zsh_glob_group_char_len(self.input.get(body_offset..)?.chars(), open_depth)?;
        if !self.rewind_from_cursor_to_source_offset(body_offset) {
            return None;
        }
        for _ in 0..open_depth {
            self.open_parens.pop();
        }
        for _ in 0..group_len {
            self.advance();
        }

        let token = match self.read_unquoted_segment(start) {
            Ok(segment) => self.finish_segmented_word(LexedWord::from_segment(segment))?,
            Err(error) => LexedToken::error(error),
        };
        let end = self.current_position();
        Some(token.with_span(Span::from_positions(start, end)))
    }

    pub(in crate::parser) fn lexed_word_can_take_parenthesized_suffix(
        &self,
        word: &LexedWord<'_>,
    ) -> bool {
        self.zsh_syntax_enabled()
            && word.segments().any(|segment| {
                matches!(
                    segment.kind(),
                    LexedWordSegmentKind::SingleQuoted
                        | LexedWordSegmentKind::DollarSingleQuoted
                        | LexedWordSegmentKind::DoubleQuoted
                        | LexedWordSegmentKind::DollarDoubleQuoted
                )
            })
            || self.word_can_take_parenthesized_suffix(&word.joined_text())
    }

    /// Byte length of a zsh numeric range glob (`<->`, `<1-9>`) starting `skip` chars ahead.
    pub(in crate::parser) fn zsh_numeric_range_len(&self, skip: usize) -> Option<usize> {
        if !self.zsh_syntax_enabled() {
            return None;
        }
        let mut chars = self.lookahead_chars().skip(skip);
        if chars.next() != Some('<') {
            return None;
        }
        zsh_numeric_range_body_len(chars).map(|len| len + 1)
    }

    pub(in crate::parser) fn lexed_word_has_zsh_numeric_range(&self, word: &LexedWord<'_>) -> bool {
        self.zsh_syntax_enabled()
            && word.segments().any(|segment| {
                segment.kind() == LexedWordSegmentKind::Plain
                    && text_has_zsh_numeric_range(segment.as_str())
            })
    }

    pub(in crate::parser) fn looks_like_zsh_glob_qualifier_base(text: &str) -> bool {
        text.contains(['*', '?'])
            || text.ends_with('}') && text.contains("${")
            || text.ends_with(']')
                && text
                    .rfind('[')
                    .is_some_and(|open_bracket| !text[..open_bracket].ends_with('$'))
    }

    pub(in crate::parser) fn is_word_char(ch: char) -> bool {
        !matches!(
            ch,
            ' ' | '\t' | '\n' | ';' | '|' | '&' | '>' | '<' | '(' | ')' | '{' | '}' | '\'' | '"'
        )
    }

    const fn is_ascii_word_byte(byte: u8) -> bool {
        !matches!(
            byte,
            b' ' | b'\t'
                | b'\n'
                | b';'
                | b'|'
                | b'&'
                | b'>'
                | b'<'
                | b'('
                | b')'
                | b'{'
                | b'}'
                | b'\''
                | b'"'
        )
    }

    pub(in crate::parser) const fn is_ascii_plain_word_byte(byte: u8) -> bool {
        Self::is_ascii_word_byte(byte) && !matches!(byte, b'$' | b'{' | b'`' | b'\\')
    }

    pub(in crate::parser) fn is_plain_word_char(ch: char) -> bool {
        Self::is_word_char(ch) && !matches!(ch, '$' | '{' | '`' | '\\')
    }
}

/// Whitespace and `|` stay inside a zsh glob group; `;`, `&` and redirections invalidate it.
fn scan_zsh_glob_group_char_len(
    chars: impl Iterator<Item = char>,
    open_depth: usize,
) -> Option<usize> {
    const MAX_LOOKAHEAD: usize = 10_000;

    let mut chars = chars.take(MAX_LOOKAHEAD);
    let mut count = 0usize;
    let mut depth = open_depth;
    if depth == 0 {
        if chars.next() != Some('(') {
            return None;
        }
        count = 1;
        depth = 1;
    }

    let mut expansion_depth = 0usize;
    let mut only_whitespace = true;
    let mut prev_char = None;

    while let Some(ch) = chars.next() {
        count += 1;
        match ch {
            '\\' => {
                chars.next()?;
                count += 1;
            }
            '\'' => loop {
                count += 1;
                if chars.next()? == '\'' {
                    break;
                }
            },
            '"' | '`' => loop {
                count += 1;
                match chars.next()? {
                    '\\' => {
                        chars.next()?;
                        count += 1;
                    }
                    close if close == ch => break,
                    _ => {}
                }
            },
            '(' | '{' if expansion_depth > 0 || prev_char == Some('$') => expansion_depth += 1,
            ')' | '}' if expansion_depth > 0 => expansion_depth -= 1,
            _ if expansion_depth > 0 => {}
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (!only_whitespace).then_some(count);
                }
            }
            ';' | '&' | '>' => return None,
            '<' => {
                let mut saw_dash = false;
                loop {
                    count += 1;
                    match chars.next()? {
                        '0'..='9' => {}
                        '-' if !saw_dash => saw_dash = true,
                        '>' if saw_dash => break,
                        _ => return None,
                    }
                }
            }
            _ => {}
        }

        only_whitespace &= ch.is_whitespace();
        prev_char = Some(ch);
    }

    None
}

/// Length of the `[0-9]*-[0-9]*>` body that follows the `<` of a zsh numeric range.
fn zsh_numeric_range_body_len(chars: impl Iterator<Item = char>) -> Option<usize> {
    let mut saw_hyphen = false;
    for (index, ch) in chars.enumerate() {
        match ch {
            '0'..='9' => {}
            '-' if !saw_hyphen => saw_hyphen = true,
            '>' if saw_hyphen => return Some(index + 1),
            _ => return None,
        }
    }
    None
}

/// Byte length of the zsh numeric range glob (`<->`, `<1-9>`) at the start of `text`.
pub(in crate::parser) fn zsh_numeric_range_prefix_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('<')?;
    zsh_numeric_range_body_len(body.chars()).map(|len| len + 1)
}

pub(in crate::parser) fn text_ends_with_zsh_numeric_range(text: &str) -> bool {
    text.rfind('<').is_some_and(|index| {
        !text[..index].ends_with(['\\', '\x00'])
            && zsh_numeric_range_body_len(text[index + 1..].chars()) == Some(text.len() - index - 1)
    })
}

fn text_has_zsh_numeric_range(text: &str) -> bool {
    text.match_indices('<').any(|(index, _)| {
        !text[..index].ends_with(['\\', '\x00'])
            && zsh_numeric_range_body_len(text[index + 1..].chars()).is_some()
    })
}

pub(in crate::parser) fn text_starts_with_assignment(text: &str) -> bool {
    let name_len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        .count();
    if name_len == 0 || text.as_bytes()[0].is_ascii_digit() {
        return false;
    }
    let rest = &text[name_len..];
    let rest = match rest.strip_prefix('[') {
        Some(subscript) => match subscript.find(']') {
            Some(close) => &subscript[close + 1..],
            None => return false,
        },
        None => rest,
    };
    rest.starts_with('=') || rest.starts_with("+=")
}
