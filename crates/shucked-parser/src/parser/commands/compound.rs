use super::*;

impl<'a> Parser<'a> {
    pub(super) fn parse_time(&mut self) -> Result<CompoundCommand> {
        let start_span = self.current_span;
        self.advance(); // consume 'time'
        self.skip_newlines()?;

        // Check for -p flag (POSIX format)
        let mut header_end = start_span.end;
        let posix_format = if self.at(TokenKind::Word) && self.current_word_str() == Some("-p") {
            header_end = self.current_span.end;
            self.advance();
            self.skip_newlines()?;
            true
        } else {
            false
        };

        // Parse the command to time (if any)
        // time with no command is valid in bash (just outputs timing header)
        let command = self.parse_pipeline()?.map(Box::new);
        let end = command
            .as_ref()
            .map_or(header_end, |command| command.span.end);

        Ok(CompoundCommand::Time(Box::new(TimeCommand {
            posix_format,
            command,
            span: Span::from_positions(start_span.start, end),
        })))
    }

    /// Parse a coproc command: `coproc [NAME] command`
    ///
    /// If the token after `coproc` is a simple word followed by a compound
    /// command (`{`, `(`, `while`, `for`, etc.), it is treated as the coproc
    /// name. Otherwise the command starts immediately and the default name
    /// "COPROC" is used.
    pub(super) fn parse_coproc(&mut self) -> Result<CompoundCommand> {
        self.ensure_coproc()?;
        let start_span = self.current_span;
        self.advance(); // consume 'coproc'
        self.skip_newlines()?;

        // Determine if next token is a NAME (simple word that is NOT a compound-
        // command keyword and is followed by a compound command start).
        let (name, name_span) = if self.at(TokenKind::Word) {
            if let Some(word) = self.current_word_str() {
                let word = word.to_string();
                let word_span = self.current_span;
                let is_compound_keyword = matches!(
                    word.as_str(),
                    "if" | "for" | "while" | "until" | "case" | "select" | "time" | "coproc"
                );
                let next_is_compound_start = matches!(
                    self.peek_next_kind(),
                    Some(TokenKind::LeftBrace | TokenKind::LeftParen)
                );
                if !is_compound_keyword && next_is_compound_start {
                    self.advance(); // consume the NAME
                    self.skip_newlines()?;
                    (Name::from(word), Some(word_span))
                } else {
                    (Name::new_static("COPROC"), None)
                }
            } else {
                (Name::new_static("COPROC"), None)
            }
        } else {
            (Name::new_static("COPROC"), None)
        };

        // Parse the command body (could be simple, compound, or pipeline)
        let body = self.parse_pipeline()?;
        let body = body.ok_or_else(|| self.error("coproc: missing command"))?;

        Ok(CompoundCommand::Coproc(Box::new(CoprocCommand {
            name,
            name_span,
            span: self.hull(start_span, body.span),
            body: Box::new(body),
        })))
    }

    /// Check if current token is ;; (case terminator)
    pub(super) fn is_case_terminator(&self) -> bool {
        matches!(
            self.current_token_kind,
            Some(TokenKind::DoubleSemicolon | TokenKind::SemiAmp | TokenKind::DoubleSemiAmp)
        ) || (self.dialect == ShellDialect::Zsh
            && self.current_token_kind == Some(TokenKind::SemiPipe))
    }

    /// Parse case terminator: `;;` (break), `;&` (fallthrough),
    /// `;;&` / `;|` (continue matching)
    pub(super) fn parse_case_terminator(&mut self) -> (CaseTerminator, Option<Span>) {
        match self.current_token_kind {
            Some(TokenKind::SemiAmp) => {
                let span = self.current_span;
                self.advance();
                (CaseTerminator::FallThrough, Some(span))
            }
            Some(TokenKind::SemiPipe) => {
                let span = self.current_span;
                self.advance();
                (CaseTerminator::ContinueMatching, Some(span))
            }
            Some(TokenKind::DoubleSemiAmp) => {
                let span = self.current_span;
                self.advance();
                (CaseTerminator::Continue, Some(span))
            }
            Some(TokenKind::DoubleSemicolon) => {
                let span = self.current_span;
                self.advance();
                (CaseTerminator::Break, Some(span))
            }
            _ => (CaseTerminator::Break, None),
        }
    }

    /// Parse a subshell (commands in parentheses)
    pub(super) fn parse_subshell(&mut self) -> Result<CompoundCommand> {
        self.push_depth()?;
        let left_paren_span = self.current_span;
        self.advance(); // consume '('
        self.skip_newlines()?;
        if self.dialect.features().zsh_empty_bodies {
            self.skip_command_separators()?;
        }

        let body_start = self.current_span.start;
        let mut commands = Vec::new();
        while !matches!(
            self.current_token_kind,
            Some(TokenKind::RightParen | TokenKind::DoubleRightParen) | None
        ) {
            self.skip_newlines()?;
            if matches!(
                self.current_token_kind,
                Some(TokenKind::RightParen | TokenKind::DoubleRightParen)
            ) {
                break;
            }
            commands.extend(self.parse_separated_command_list()?);
        }

        if commands.is_empty() && !self.dialect.features().zsh_empty_bodies {
            self.pop_depth();
            return Err(self.error("syntax error: empty subshell"));
        }

        let body_end = self.current_span.start;
        let right_paren_span = if self.at(TokenKind::DoubleRightParen) {
            // `))` at end of nested subshells: consume as single `)`, leave `)` for parent
            let (first_span, second_span) = Self::split_double_right_paren(self.current_span);
            self.set_current_kind(TokenKind::RightParen, second_span);
            first_span
        } else if !self.at(TokenKind::RightParen) {
            self.pop_depth();
            return Err(Error::parse("expected ')' to close subshell".to_string()));
        } else {
            let span = self.current_span;
            self.advance(); // consume ')'
            span
        };

        self.pop_depth();
        Ok(CompoundCommand::Subshell(SubshellCommand {
            body: Self::stmt_seq_with_span(Span::from_positions(body_start, body_end), commands),
            span: Span::from_positions(left_paren_span.start, right_paren_span.end),
        }))
    }

    /// Parse a brace group
    pub(super) fn parse_brace_group(
        &mut self,
        context: BraceBodyContext,
    ) -> Result<CompoundCommand> {
        let (compound, _) = self.parse_brace_group_with_close_span(context)?;
        Ok(compound)
    }

    pub(super) fn parse_brace_group_with_close_span(
        &mut self,
        context: BraceBodyContext,
    ) -> Result<(CompoundCommand, Span)> {
        self.push_depth()?;
        let (body, left_brace_span, right_brace_span) =
            self.parse_brace_enclosed_stmt_seq("syntax error: empty brace group", context)?;

        let always_span = self.peek_zsh_always_span();
        if let Some(span) = always_span {
            self.record_zsh_always_span(span);
        }

        let (compound, close_span) = if self.dialect.features().zsh_always
            && self.is_keyword(Keyword::Always)
        {
            self.record_zsh_always_span(self.current_span);
            self.advance();
            self.skip_newlines()?;
            if !self.at(TokenKind::LeftBrace) {
                self.pop_depth();
                return Err(self.error("expected '{' after always"));
            }
            let (always_body, _, always_right_brace_span) = self.parse_brace_enclosed_stmt_seq(
                "syntax error: empty always clause",
                BraceBodyContext::Ordinary,
            )?;
            (
                CompoundCommand::Always(Box::new(AlwaysCommand {
                    body,
                    always_body,
                    span: self.hull(left_brace_span, always_right_brace_span),
                })),
                always_right_brace_span,
            )
        } else {
            (
                CompoundCommand::BraceGroup(BraceGroupCommand {
                    body,
                    span: self.hull(left_brace_span, right_brace_span),
                }),
                right_brace_span,
            )
        };

        self.pop_depth();
        Ok((compound, close_span))
    }

    pub(super) fn parse_brace_enclosed_stmt_seq(
        &mut self,
        empty_error: &str,
        context: BraceBodyContext,
    ) -> Result<(StmtSeq, Span, Span)> {
        let left_brace_span = self.current_span;
        self.advance();
        self.brace_group_depth += 1;
        self.brace_body_stack.push(context);
        self.skip_command_separators()?;

        let body_start = self.current_span.start;
        let mut commands = Vec::new();
        while !matches!(self.current_token_kind, Some(TokenKind::RightBrace) | None) {
            self.skip_command_separators()?;
            if self.at(TokenKind::RightBrace) {
                break;
            }
            commands.extend(self.parse_separated_command_list()?);
        }

        if !self.at(TokenKind::RightBrace) {
            self.brace_body_stack.pop();
            self.brace_group_depth -= 1;
            return Err(Error::parse(
                "expected '}' to close brace group".to_string(),
            ));
        }

        if commands.is_empty() && !self.dialect.features().zsh_empty_bodies {
            self.brace_body_stack.pop();
            self.brace_group_depth -= 1;
            return Err(self.error(empty_error));
        }

        let right_brace_span = self.current_span;
        self.advance();
        self.brace_body_stack.pop();
        self.brace_group_depth -= 1;
        let body_start = if commands.is_empty() {
            left_brace_span.end
        } else {
            body_start
        };
        Ok((
            Self::stmt_seq_with_span(
                Span::from_positions(body_start, right_brace_span.start),
                commands,
            ),
            left_brace_span,
            right_brace_span,
        ))
    }

    pub(super) fn parse_if_condition_until_body_start(
        &mut self,
        allow_brace_body: bool,
    ) -> Result<Vec<Stmt>> {
        let mut stmts = Vec::with_capacity(2);

        loop {
            self.skip_newlines()?;

            if !allow_brace_body
                && !stmts.is_empty()
                && self.current_brace_starts_zsh_if_body_fact()
            {
                self.record_zsh_brace_if_span(self.current_span);
            }

            if self.at(TokenKind::Semicolon) {
                let checkpoint = self.checkpoint();
                self.advance();
                if let Err(error) = self.skip_newlines() {
                    self.restore(checkpoint);
                    return Err(error);
                }
                let brace_if_span = (!allow_brace_body
                    && !stmts.is_empty()
                    && self.current_brace_starts_zsh_if_body_fact())
                .then_some(self.current_span);
                if self.is_keyword(Keyword::Then) {
                    if let Some(span) = brace_if_span {
                        self.record_zsh_brace_if_span(span);
                    }
                    break;
                }
                self.restore(checkpoint);
                if let Some(span) = brace_if_span {
                    self.record_zsh_brace_if_span(span);
                }
            }

            if self.is_keyword(Keyword::Then)
                || (allow_brace_body
                    && self.zsh_short_loops_enabled()
                    && self.follows_delimited_command_on_line(&stmts)
                    && (self.at(TokenKind::LeftBrace)
                        || self.current_word_opens_zsh_brace_body()
                        || self.current_token_starts_command()))
            {
                break;
            }

            if self.current_token.is_none() {
                break;
            }

            stmts.extend(self.parse_condition_command_list(!allow_brace_body)?);
        }

        self.require_condition(&stmts)?;
        Ok(stmts)
    }

    fn parse_condition_command_list(&mut self, note_brace_if: bool) -> Result<Vec<Stmt>> {
        let command_stmts = self.parse_command_list_required()?;
        self.apply_stmt_list_effects(&command_stmts);
        if self.dialect != ShellDialect::Zsh {
            if note_brace_if && self.current_brace_starts_zsh_if_body_fact() {
                self.record_zsh_brace_if_span(self.current_span);
            }
            self.require_separator_after(&command_stmts)?;
        }
        Ok(command_stmts)
    }

    /// Only zsh lets `if` and `while` run an empty condition.
    fn require_condition(&self, stmts: &[Stmt]) -> Result<()> {
        if stmts.is_empty() && !self.dialect.features().zsh_empty_bodies {
            return Err(self.error("syntax error: empty condition"));
        }
        Ok(())
    }

    pub(super) fn current_brace_starts_zsh_if_body_fact(&mut self) -> bool {
        if !self.at(TokenKind::LeftBrace) {
            return false;
        }

        let checkpoint = self.checkpoint();
        let reaches_then = loop {
            if self.skip_newlines().is_err() {
                break false;
            }
            if self.is_keyword(Keyword::Then) {
                break true;
            }
            if self.current_token.is_none() {
                break false;
            }
            if self.parse_command_list_required().is_err() {
                break false;
            }
        };
        self.restore(checkpoint);

        !reaches_then
    }

    pub(super) fn parse_loop_condition_until_body_start(
        &mut self,
        allow_brace_body: bool,
    ) -> Result<Vec<Stmt>> {
        let mut stmts = Vec::with_capacity(2);

        loop {
            self.skip_newlines()?;

            if stmts.is_empty()
                && self.at(TokenKind::Semicolon)
                && self.dialect.features().zsh_empty_bodies
            {
                self.advance();
                continue;
            }

            if self.is_keyword(Keyword::Do)
                || (allow_brace_body
                    && !stmts.is_empty()
                    && (self.at(TokenKind::LeftBrace) || self.current_word_opens_zsh_brace_body())
                    && self.current_brace_starts_zsh_loop_body_fact())
            {
                break;
            }

            if self.current_token.is_none() || self.zsh_loop_condition_ends(&stmts) {
                break;
            }

            stmts.extend(self.parse_condition_command_list(false)?);
        }

        self.require_condition(&stmts)?;
        Ok(stmts)
    }

    /// With SHORT_LOOPS a zsh loop condition stops before a command glued to a delimited command,
    /// which is the loop body, and before a token that cannot start a command.
    fn zsh_loop_condition_ends(&self, stmts: &[Stmt]) -> bool {
        if self.dialect != ShellDialect::Zsh || !self.zsh_short_loops_enabled() {
            return false;
        }
        !self.current_token_starts_command() && !self.at(TokenKind::Semicolon)
            || self.current_token_starts_command() && self.follows_delimited_command_on_line(stmts)
    }

    /// Whether the current token sits on the same line as a delimited command ending `stmts`.
    pub(super) fn follows_delimited_command_on_line(&self, stmts: &[Stmt]) -> bool {
        stmts.last().is_some_and(|stmt| {
            stmt.terminator.is_none()
                && !self
                    .input
                    .get(stmt.span.end.offset()..self.current_span.start.offset())
                    .is_none_or(|gap| gap.contains('\n'))
                && matches!(
                    &stmt.command,
                    AstCommand::Compound(
                        CompoundCommand::Subshell(_)
                            | CompoundCommand::BraceGroup(_)
                            | CompoundCommand::Conditional(_)
                            | CompoundCommand::Arithmetic(_)
                    )
                )
        })
    }

    /// zsh's short loop body: one sublist after a delimited condition, or nothing when the
    /// condition runs into the end of the enclosing list.
    pub(super) fn parse_zsh_short_loop_body(
        &mut self,
        condition: &StmtSeq,
    ) -> Result<Option<StmtSeq>> {
        if self.dialect != ShellDialect::Zsh
            || !self.zsh_short_loops_enabled()
            || self.is_keyword(Keyword::Do)
        {
            return Ok(None);
        }
        if self.current_token_starts_command() {
            if !self.follows_delimited_command_on_line(condition.as_slice()) {
                return Ok(None);
            }
            let stmt = self.parse_sublist()?;
            return Ok(Some(Self::stmt_seq_with_span(stmt.span, vec![stmt])));
        }
        let at = self.current_span.start;
        Ok(Some(Self::stmt_seq_with_span(
            Span::from_positions(at, at),
            Vec::new(),
        )))
    }

    /// Pipelines joined by `&&` and `||`, leaving any `;` or `&` to the enclosing list.
    pub(super) fn parse_sublist(&mut self) -> Result<Stmt> {
        let mut stmt = self
            .parse_pipeline()?
            .ok_or_else(|| self.error("expected command"))?;
        loop {
            let op = match self.current_token_kind {
                Some(TokenKind::And) => BinaryOp::And,
                Some(TokenKind::Or) => BinaryOp::Or,
                _ => return Ok(stmt),
            };
            let operator_span = self.current_span;
            self.advance();
            self.skip_newlines()?;
            let right = self
                .parse_pipeline()?
                .ok_or_else(|| self.error("expected command"))?;
            stmt = self.binary_stmt(stmt, op, operator_span, right);
        }
    }

    pub(super) fn current_brace_starts_zsh_loop_body_fact(&mut self) -> bool {
        let checkpoint = self.checkpoint();
        let reaches_do = loop {
            if self.skip_newlines().is_err() {
                break false;
            }
            if self.is_keyword(Keyword::Do) {
                break true;
            }
            if self.current_token.is_none() {
                break false;
            }
            if self.parse_command_list_required().is_err() {
                break false;
            }
        };
        self.restore(checkpoint);

        !reaches_do
    }

    /// zsh reads a word glued to a leading `{` as the brace that opens a group or body.
    pub(super) fn current_word_opens_zsh_brace_body(&self) -> bool {
        self.dialect == ShellDialect::Zsh
            && self.at(TokenKind::Word)
            && self.input[self.current_span.start.offset()..].starts_with('{')
            && self.zsh_brace_bodies_enabled()
    }

    pub(super) fn peek_zsh_always_span(&mut self) -> Option<Span> {
        if !self.is_keyword(Keyword::Always) {
            return None;
        }

        let always_span = self.current_span;
        let checkpoint = self.checkpoint();
        self.advance();
        let result = match self.skip_newlines() {
            Ok(()) if self.at(TokenKind::LeftBrace) => Some(always_span),
            Ok(()) => None,
            Err(_) => None,
        };
        self.restore(checkpoint);
        result
    }

    /// A standalone `}` after a command word is plain text unless zsh treats `}` as a closer anywhere.
    pub(in crate::parser) fn right_brace_argument_is_literal(&self) -> bool {
        self.dialect != ShellDialect::Zsh
            || !self.brace_syntax_enabled_at(self.current_span.start.offset())
    }
}
