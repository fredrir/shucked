use super::*;

impl<'a> Parser<'a> {
    pub(super) fn parse_if(&mut self) -> Result<CompoundCommand> {
        let start_span = self.current_span;
        self.push_depth()?;
        let result = self.parse_if_branches(start_span);
        self.pop_depth();
        result
    }

    fn parse_if_branches(&mut self, start_span: Span) -> Result<CompoundCommand> {
        self.advance(); // consume 'if'
        self.skip_newlines()?;

        let zsh_forms = self.zsh_brace_if_enabled();
        let condition = self.parse_if_condition_seq(zsh_forms)?;
        let (then_branch, first) =
            self.parse_if_branch_body(zsh_forms, &condition, "syntax error: empty then clause")?;
        if let IfBranchSyntax::Brace {
            left_brace_span, ..
        } = first
        {
            self.record_zsh_brace_if_span(left_brace_span);
        }
        let mut branches = vec![first];

        let mut elif_branches = Vec::new();
        while !matches!(branches.last(), Some(IfBranchSyntax::Short))
            && self.is_keyword(Keyword::Elif)
        {
            self.advance(); // consume 'elif'
            self.skip_newlines()?;
            let elif_condition = self.parse_if_condition_seq(zsh_forms)?;
            let (body, syntax) = self.parse_if_branch_body(
                zsh_forms,
                &elif_condition,
                "syntax error: empty elif clause",
            )?;
            branches.push(syntax);
            elif_branches.push((elif_condition, body));
        }

        // `else` and the closing `fi` follow the spelling of the last condition branch.
        let last_condition_branch = branches.last().copied().unwrap_or(IfBranchSyntax::Short);
        let mut else_branch = None;
        if !matches!(last_condition_branch, IfBranchSyntax::Short) && self.is_keyword(Keyword::Else)
        {
            let else_span = self.current_span;
            self.advance(); // consume 'else'
            self.skip_newlines()?;
            if matches!(last_condition_branch, IfBranchSyntax::Brace { .. }) {
                self.split_zsh_command_position_left_brace();
                if !self.at(TokenKind::LeftBrace) {
                    return Err(self.error("expected '{' to start else clause"));
                }
                let (body, left_brace_span, right_brace_span) = self
                    .parse_brace_enclosed_stmt_seq(
                        "syntax error: empty else clause",
                        BraceBodyContext::IfClause,
                    )?;
                branches.push(IfBranchSyntax::Brace {
                    left_brace_span,
                    right_brace_span,
                });
                else_branch = Some(body);
            } else {
                let else_start = self.current_span.start;
                let body = self.parse_compound_list(Keyword::Fi)?;
                if body.is_empty() && !self.dialect.features().zsh_empty_bodies {
                    return Err(self.error("syntax error: empty else clause"));
                }
                let else_body_span = Span::from_positions(else_start, self.current_span.start);
                branches.push(IfBranchSyntax::Then {
                    then_span: else_span,
                });
                else_branch = Some(Self::stmt_seq_with_span(else_body_span, body));
            }
        }

        let fi_span = if matches!(branches.last(), Some(IfBranchSyntax::Then { .. })) {
            if !self.is_keyword(Keyword::Fi) {
                return Err(self.error("expected 'fi'"));
            }
            let fi_span = self.current_span;
            self.advance();
            Some(fi_span)
        } else {
            None
        };

        let last_body = else_branch
            .as_ref()
            .or_else(|| elif_branches.last().map(|(_, body)| body))
            .unwrap_or(&then_branch);
        let end_span = match (fi_span, branches.last()) {
            (Some(fi_span), _) => fi_span,
            (
                None,
                Some(IfBranchSyntax::Brace {
                    right_brace_span, ..
                }),
            ) => *right_brace_span,
            _ => last_body.span,
        };
        let (syntax, branch_syntax) = Self::if_syntax(branches, fi_span);

        Ok(CompoundCommand::If(Box::new(IfCommand {
            condition,
            then_branch,
            elif_branches,
            else_branch,
            syntax,
            branch_syntax,
            span: self.hull(start_span, end_span),
        })))
    }

    fn parse_if_condition_seq(&mut self, zsh_forms: bool) -> Result<StmtSeq> {
        let condition_start = self.current_span.start;
        let condition = self.parse_if_condition_until_body_start(zsh_forms)?;
        let condition_span = Span::from_positions(condition_start, self.current_span.start);
        Ok(Self::stmt_seq_with_span(condition_span, condition))
    }

    /// One branch body: `then list`, or in zsh `{ list }` or a short sublist after a delimited test.
    fn parse_if_branch_body(
        &mut self,
        zsh_forms: bool,
        condition: &StmtSeq,
        empty_error: &'static str,
    ) -> Result<(StmtSeq, IfBranchSyntax)> {
        // Without SHORT_LOOPS zsh accepts neither the brace nor the short form of `if`.
        if zsh_forms && self.zsh_short_loops_enabled() && !self.is_keyword(Keyword::Then) {
            self.split_zsh_command_position_left_brace();
            if self.at(TokenKind::LeftBrace) {
                let (body, left_brace_span, right_brace_span) =
                    self.parse_brace_enclosed_stmt_seq(empty_error, BraceBodyContext::IfClause)?;
                return Ok((
                    body,
                    IfBranchSyntax::Brace {
                        left_brace_span,
                        right_brace_span,
                    },
                ));
            }
            if self.current_token_starts_command()
                && self.follows_delimited_command_on_line(condition.as_slice())
            {
                let stmt = self.parse_sublist()?;
                return Ok((
                    Self::stmt_seq_with_span(stmt.span, vec![stmt]),
                    IfBranchSyntax::Short,
                ));
            }
        }

        let then_span = self.current_span;
        self.expect_keyword(Keyword::Then)?;
        self.skip_newlines()?;
        let body_start = self.current_span.start;
        let body = self.parse_compound_list_until(IF_BODY_TERMINATORS)?;
        if body.is_empty() && !self.dialect.features().zsh_empty_bodies {
            return Err(self.error(empty_error));
        }
        let body_span = Span::from_positions(body_start, self.current_span.start);
        Ok((
            Self::stmt_seq_with_span(body_span, body),
            IfBranchSyntax::Then { then_span },
        ))
    }

    /// Uniform `then ... fi` and all-brace forms keep their own variants; anything else is mixed.
    fn if_syntax(
        branches: Vec<IfBranchSyntax>,
        fi_span: Option<Span>,
    ) -> (IfSyntax, Vec<IfBranchSyntax>) {
        match (branches.first().copied(), fi_span) {
            (Some(IfBranchSyntax::Then { then_span }), Some(fi_span))
                if branches
                    .iter()
                    .all(|branch| matches!(branch, IfBranchSyntax::Then { .. })) =>
            {
                (IfSyntax::ThenFi { then_span, fi_span }, Vec::new())
            }
            (
                Some(IfBranchSyntax::Brace {
                    left_brace_span,
                    right_brace_span,
                }),
                None,
            ) if branches
                .iter()
                .all(|branch| matches!(branch, IfBranchSyntax::Brace { .. })) =>
            {
                (
                    IfSyntax::Brace {
                        left_brace_span,
                        right_brace_span,
                    },
                    Vec::new(),
                )
            }
            _ => (IfSyntax::Mixed { fi_span }, branches),
        }
    }
}
