use super::*;

impl<'a> Parser<'a> {
    pub(super) fn nested_stmt_seq_from_source(&mut self, source: &str, base: Position) -> StmtSeq {
        let remaining_depth = self.max_depth.saturating_sub(self.current_depth);
        let nested_profile = self
            .current_zsh_options()
            .cloned()
            .map(|options| ShellProfile::with_zsh_options(self.dialect, options))
            .unwrap_or_else(|| self.shell_profile.clone());
        let mut inner_parser =
            Parser::with_limits_and_profile(source, remaining_depth, self.fuel, nested_profile);
        inner_parser.aliases = Arc::clone(&self.aliases);
        inner_parser.expand_aliases = self.expand_aliases;
        let mut output = inner_parser.parse();
        // A broken body still yields its recovered statements; its errors surface on the outer parse.
        self.deferred_diagnostics
            .get_mut()
            .extend(Self::rebased_diagnostics(&output.diagnostics, base));
        if is_alias_position(base) {
            Self::rebase_file(&mut output.file, SourceOwningRebase { base, source });
        } else {
            Self::materialize_stmt_seq_source_backing(&mut output.file.body, source);
            Self::rebase_file(&mut output.file, base);
            self.nested_alias_expansions.extend(
                output
                    .file
                    .alias_expansions
                    .iter()
                    .map(|span| span.rebased(base)),
            );
        }
        output.file.body
    }

    pub(super) fn rebased_diagnostics(
        diagnostics: &[ParseDiagnostic],
        base: Position,
    ) -> impl Iterator<Item = ParseDiagnostic> + '_ {
        diagnostics.iter().map(move |diagnostic| ParseDiagnostic {
            message: diagnostic.message.clone(),
            span: diagnostic.span.rebased(base),
        })
    }

    pub(super) fn nested_stmt_seq_from_current_input(
        &mut self,
        start: Position,
        end: Position,
    ) -> StmtSeq {
        if start.offset() > end.offset() || end.offset() > self.input.len() {
            return StmtSeq {
                leading_comments: Vec::new(),
                stmts: Vec::new(),
                trailing_comments: Vec::new(),
                span: Span::from_positions(start, start),
            };
        }
        let source = &self.input[start.offset()..end.offset()];
        self.nested_stmt_seq_from_source(source, start)
    }

    pub(super) fn merge_optional_span(primary: Span, other: Span) -> Span {
        if other == Span::new() {
            primary
        } else {
            primary.merge(other)
        }
    }

    pub(super) fn redirect_span(&self, operator_span: Span, target: &Word) -> Span {
        self.optional_hull(operator_span, target.span)
    }

    pub(super) fn optional_span(start: Position, end: Position) -> Option<Span> {
        (start.offset() < end.offset()).then(|| Span::from_positions(start, end))
    }

    pub(super) fn split_nested_arithmetic_close(&mut self, context: &'static str) -> Result<Span> {
        let right_paren_start = self.current_span.start.advanced_by(")");
        self.advance();

        if self.at(TokenKind::RightParen) {
            let right_paren_span = Span::from_positions(right_paren_start, self.current_span.end);
            self.advance();
            Ok(right_paren_span)
        } else {
            Err(Error::parse(format!(
                "expected ')' after '))' in {context}"
            )))
        }
    }

    pub(super) fn split_double_semicolon(span: Span) -> (Span, Span) {
        let middle = span.start.advanced_by(";");
        (
            Span::from_positions(span.start, middle),
            Span::from_positions(middle, span.end),
        )
    }

    pub(super) fn split_double_left_paren(span: Span) -> (Span, Span) {
        let middle = span.start.advanced_by("(");
        (
            Span::from_positions(span.start, middle),
            Span::from_positions(middle, span.end),
        )
    }

    pub(super) fn split_double_right_paren(span: Span) -> (Span, Span) {
        let middle = span.start.advanced_by(")");
        (
            Span::from_positions(span.start, middle),
            Span::from_positions(middle, span.end),
        )
    }

    pub(super) fn record_arithmetic_for_separator(
        semicolon_span: Span,
        segment_start: &mut Position,
        init_span: &mut Option<Span>,
        first_semicolon_span: &mut Option<Span>,
        condition_span: &mut Option<Span>,
        second_semicolon_span: &mut Option<Span>,
    ) -> Result<()> {
        if first_semicolon_span.is_none() {
            *init_span = Self::optional_span(*segment_start, semicolon_span.start);
            *first_semicolon_span = Some(semicolon_span);
            *segment_start = semicolon_span.end;
            return Ok(());
        }

        if second_semicolon_span.is_none() {
            *condition_span = Self::optional_span(*segment_start, semicolon_span.start);
            *second_semicolon_span = Some(semicolon_span);
            *segment_start = semicolon_span.end;
            return Ok(());
        }

        Err(Error::parse(
            "unexpected ';' in arithmetic for header".to_string(),
        ))
    }

    pub(super) fn rebase_file<M: SpanMap>(file: &mut File, map: M) {
        file.span = map.span(file.span);
        Self::rebase_stmt_seq(&mut file.body, map);
    }

    pub(super) fn rebase_stmt_seq<M: SpanMap>(sequence: &mut StmtSeq, map: M) {
        sequence.span = map.span(sequence.span);
        map.comments(&mut sequence.leading_comments);
        for stmt in &mut sequence.stmts {
            Self::rebase_stmt(stmt, map);
        }
        map.comments(&mut sequence.trailing_comments);
    }

    pub(super) fn rebase_stmt<M: SpanMap>(stmt: &mut Stmt, map: M) {
        stmt.span = map.span(stmt.span);
        map.comments(&mut stmt.leading_comments);
        map.comments(&mut stmt.interior_comments);
        stmt.terminator_span = stmt.terminator_span.map(|span| map.span(span));
        map.inline_comment(&mut stmt.inline_comment);
        Self::rebase_redirects(&mut stmt.redirects, map);
        Self::rebase_ast_command(&mut stmt.command, map);
    }

    pub(super) fn rebase_ast_command<M: SpanMap>(command: &mut AstCommand, map: M) {
        match command {
            AstCommand::Simple(simple) => {
                simple.span = map.span(simple.span);
                Self::rebase_word(&mut simple.name, map);
                Self::rebase_words(&mut simple.args, map);
                Self::rebase_assignments(&mut simple.assignments, map);
                for argument in &mut simple.arithmetic_args {
                    Self::rebase_arithmetic_expr(&mut argument.expression, map);
                }
            }
            AstCommand::Builtin(builtin) => match builtin {
                AstBuiltinCommand::Break(command) => {
                    command.span = map.span(command.span);
                    if let Some(depth) = &mut command.depth {
                        Self::rebase_word(depth, map);
                    }
                    Self::rebase_words(&mut command.extra_args, map);
                    Self::rebase_assignments(&mut command.assignments, map);
                }
                AstBuiltinCommand::Continue(command) => {
                    command.span = map.span(command.span);
                    if let Some(depth) = &mut command.depth {
                        Self::rebase_word(depth, map);
                    }
                    Self::rebase_words(&mut command.extra_args, map);
                    Self::rebase_assignments(&mut command.assignments, map);
                }
                AstBuiltinCommand::Return(command) => {
                    command.span = map.span(command.span);
                    if let Some(code) = &mut command.code {
                        Self::rebase_word(code, map);
                    }
                    Self::rebase_words(&mut command.extra_args, map);
                    Self::rebase_assignments(&mut command.assignments, map);
                }
                AstBuiltinCommand::Exit(command) => {
                    command.span = map.span(command.span);
                    if let Some(code) = &mut command.code {
                        Self::rebase_word(code, map);
                    }
                    Self::rebase_words(&mut command.extra_args, map);
                    Self::rebase_assignments(&mut command.assignments, map);
                }
            },
            AstCommand::Decl(decl) => {
                decl.span = map.span(decl.span);
                decl.variant_span = map.span(decl.variant_span);
                Self::rebase_assignments(&mut decl.assignments, map);
                for operand in &mut decl.operands {
                    match operand {
                        DeclOperand::Flag(word) | DeclOperand::Dynamic(word) => {
                            Self::rebase_word(word, map);
                        }
                        DeclOperand::Name(name) => Self::rebase_var_ref(name, map),
                        DeclOperand::Assignment(assignment) => {
                            Self::rebase_assignments(std::slice::from_mut(assignment), map);
                        }
                    }
                }
            }
            AstCommand::Binary(binary) => {
                binary.span = map.span(binary.span);
                binary.op_span = map.span(binary.op_span);
                Self::rebase_stmt(binary.left.as_mut(), map);
                Self::rebase_stmt(binary.right.as_mut(), map);
            }
            AstCommand::Compound(compound) => Self::rebase_compound(compound, map),
            AstCommand::Function(function) => {
                function.span = map.span(function.span);
                if let Some(span) = &mut function.header.function_keyword_span {
                    *span = map.span(*span);
                }
                if let Some(span) = &mut function.header.trailing_parens_span {
                    *span = map.span(*span);
                }
                for entry in &mut function.header.entries {
                    Self::rebase_word(&mut entry.word, map);
                }
                Self::rebase_stmt(function.body.as_mut(), map);
            }
            AstCommand::AnonymousFunction(function) => {
                function.span = map.span(function.span);
                function.surface = match function.surface {
                    AnonymousFunctionSurface::FunctionKeyword {
                        function_keyword_span,
                    } => AnonymousFunctionSurface::FunctionKeyword {
                        function_keyword_span: map.span(function_keyword_span),
                    },
                    AnonymousFunctionSurface::Parens { parens_span } => {
                        AnonymousFunctionSurface::Parens {
                            parens_span: map.span(parens_span),
                        }
                    }
                };
                Self::rebase_stmt(function.body.as_mut(), map);
                Self::rebase_words(&mut function.args, map);
            }
        }
    }

    pub(super) fn rebase_subscript<M: SpanMap>(subscript: &mut Subscript, map: M) {
        map.source_text(&mut subscript.text);
        if let Some(raw) = &mut subscript.raw {
            map.source_text(raw);
        }
        if let Some(word) = &mut subscript.word_ast {
            Self::rebase_word(word, map);
        }
        if let Some(expr) = &mut subscript.arithmetic_ast {
            Self::rebase_arithmetic_expr(expr, map);
        }
    }

    pub(super) fn rebase_var_ref<M: SpanMap>(reference: &mut VarRef, map: M) {
        reference.span = map.span(reference.span);
        reference.name_span = map.span(reference.name_span);
        if let Some(subscript) = &mut reference.subscript {
            Self::rebase_subscript(subscript, map);
        }
    }

    pub(super) fn rebase_array_expr<M: SpanMap>(array: &mut ArrayExpr, map: M) {
        array.span = map.span(array.span);
        for element in &mut array.elements {
            match element {
                ArrayElem::Sequential(word) => Self::rebase_word(word, map),
                ArrayElem::Keyed { key, value } | ArrayElem::KeyedAppend { key, value } => {
                    Self::rebase_subscript(key, map);
                    Self::rebase_word(value, map);
                }
            }
        }
    }

    pub(super) fn rebase_compound<M: SpanMap>(compound: &mut CompoundCommand, map: M) {
        match compound {
            CompoundCommand::If(command) => {
                command.span = map.span(command.span);
                command.syntax = match command.syntax {
                    IfSyntax::ThenFi { then_span, fi_span } => IfSyntax::ThenFi {
                        then_span: map.span(then_span),
                        fi_span: map.span(fi_span),
                    },
                    IfSyntax::Brace {
                        left_brace_span,
                        right_brace_span,
                    } => IfSyntax::Brace {
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                    IfSyntax::Mixed { fi_span } => IfSyntax::Mixed {
                        fi_span: fi_span.map(|span| map.span(span)),
                    },
                };
                for branch in &mut command.branch_syntax {
                    *branch = match *branch {
                        IfBranchSyntax::Then { then_span } => IfBranchSyntax::Then {
                            then_span: map.span(then_span),
                        },
                        IfBranchSyntax::Brace {
                            left_brace_span,
                            right_brace_span,
                        } => IfBranchSyntax::Brace {
                            left_brace_span: map.span(left_brace_span),
                            right_brace_span: map.span(right_brace_span),
                        },
                        IfBranchSyntax::Short => IfBranchSyntax::Short,
                    };
                }
                Self::rebase_stmt_seq(&mut command.condition, map);
                Self::rebase_stmt_seq(&mut command.then_branch, map);
                for (condition, body) in &mut command.elif_branches {
                    Self::rebase_stmt_seq(condition, map);
                    Self::rebase_stmt_seq(body, map);
                }
                if let Some(else_branch) = &mut command.else_branch {
                    Self::rebase_stmt_seq(else_branch, map);
                }
            }
            CompoundCommand::For(command) => {
                command.span = map.span(command.span);
                for target in &mut command.targets {
                    target.span = map.span(target.span);
                    Self::rebase_word(&mut target.word, map);
                }
                if let Some(words) = &mut command.words {
                    Self::rebase_words(words, map);
                }
                command.syntax = match command.syntax {
                    ForSyntax::InDoDone {
                        in_span,
                        do_span,
                        done_span,
                    } => ForSyntax::InDoDone {
                        in_span: in_span.map(|span| map.span(span)),
                        do_span: map.span(do_span),
                        done_span: map.span(done_span),
                    },
                    ForSyntax::InDirect { in_span } => ForSyntax::InDirect {
                        in_span: in_span.map(|span| map.span(span)),
                    },
                    ForSyntax::InBrace {
                        in_span,
                        left_brace_span,
                        right_brace_span,
                    } => ForSyntax::InBrace {
                        in_span: in_span.map(|span| map.span(span)),
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                    ForSyntax::ParenDoDone {
                        left_paren_span,
                        right_paren_span,
                        do_span,
                        done_span,
                    } => ForSyntax::ParenDoDone {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                        do_span: map.span(do_span),
                        done_span: map.span(done_span),
                    },
                    ForSyntax::ParenDirect {
                        left_paren_span,
                        right_paren_span,
                    } => ForSyntax::ParenDirect {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                    },
                    ForSyntax::ParenBrace {
                        left_paren_span,
                        right_paren_span,
                        left_brace_span,
                        right_brace_span,
                    } => ForSyntax::ParenBrace {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                };
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::Repeat(command) => {
                command.span = map.span(command.span);
                Self::rebase_word(&mut command.count, map);
                command.syntax = match command.syntax {
                    RepeatSyntax::DoDone { do_span, done_span } => RepeatSyntax::DoDone {
                        do_span: map.span(do_span),
                        done_span: map.span(done_span),
                    },
                    RepeatSyntax::Direct => RepeatSyntax::Direct,
                    RepeatSyntax::Brace {
                        left_brace_span,
                        right_brace_span,
                    } => RepeatSyntax::Brace {
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                };
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::Foreach(command) => {
                command.span = map.span(command.span);
                for target in &mut command.targets {
                    target.span = map.span(target.span);
                    Self::rebase_word(&mut target.word, map);
                }
                Self::rebase_words(&mut command.words, map);
                command.syntax = match command.syntax {
                    ForeachSyntax::ParenBrace {
                        left_paren_span,
                        right_paren_span,
                        left_brace_span,
                        right_brace_span,
                    } => ForeachSyntax::ParenBrace {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                    ForeachSyntax::ParenDoDone {
                        left_paren_span,
                        right_paren_span,
                        do_span,
                        done_span,
                    } => ForeachSyntax::ParenDoDone {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                        do_span: map.span(do_span),
                        done_span: map.span(done_span),
                    },
                    ForeachSyntax::ParenEnd {
                        left_paren_span,
                        right_paren_span,
                        end_span,
                    } => ForeachSyntax::ParenEnd {
                        left_paren_span: map.span(left_paren_span),
                        right_paren_span: map.span(right_paren_span),
                        end_span: map.span(end_span),
                    },
                    ForeachSyntax::InDoDone {
                        in_span,
                        do_span,
                        done_span,
                    } => ForeachSyntax::InDoDone {
                        in_span: map.span(in_span),
                        do_span: map.span(do_span),
                        done_span: map.span(done_span),
                    },
                    ForeachSyntax::InBrace {
                        in_span,
                        left_brace_span,
                        right_brace_span,
                    } => ForeachSyntax::InBrace {
                        in_span: map.span(in_span),
                        left_brace_span: map.span(left_brace_span),
                        right_brace_span: map.span(right_brace_span),
                    },
                    ForeachSyntax::InEnd { in_span, end_span } => ForeachSyntax::InEnd {
                        in_span: map.span(in_span),
                        end_span: map.span(end_span),
                    },
                };
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::ArithmeticFor(command) => {
                command.span = map.span(command.span);
                command.left_paren_span = map.span(command.left_paren_span);
                command.init_span = command.init_span.map(|span| map.span(span));
                if let Some(expr) = &mut command.init_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
                command.first_semicolon_span = map.span(command.first_semicolon_span);
                command.condition_span = command.condition_span.map(|span| map.span(span));
                if let Some(expr) = &mut command.condition_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
                command.second_semicolon_span = map.span(command.second_semicolon_span);
                command.step_span = command.step_span.map(|span| map.span(span));
                if let Some(expr) = &mut command.step_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
                command.right_paren_span = map.span(command.right_paren_span);
                command.done_span = command.done_span.map(|span| map.span(span));
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::While(command) => {
                command.span = map.span(command.span);
                command.done_span = command.done_span.map(|span| map.span(span));
                Self::rebase_stmt_seq(&mut command.condition, map);
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::Until(command) => {
                command.span = map.span(command.span);
                command.done_span = command.done_span.map(|span| map.span(span));
                Self::rebase_stmt_seq(&mut command.condition, map);
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::Case(command) => {
                command.span = map.span(command.span);
                command.esac_span = map.span(command.esac_span);
                Self::rebase_word(&mut command.word, map);
                for case in &mut command.cases {
                    Self::rebase_patterns(&mut case.patterns, map);
                    Self::rebase_stmt_seq(&mut case.body, map);
                    case.terminator_span = case.terminator_span.map(|span| map.span(span));
                }
            }
            CompoundCommand::Select(command) => {
                command.span = map.span(command.span);
                command.variable_span = map.span(command.variable_span);
                command.done_span = command.done_span.map(|span| map.span(span));
                Self::rebase_words(&mut command.words, map);
                Self::rebase_stmt_seq(&mut command.body, map);
            }
            CompoundCommand::Subshell(SubshellCommand { body, span })
            | CompoundCommand::BraceGroup(BraceGroupCommand { body, span }) => {
                *span = map.span(*span);
                Self::rebase_stmt_seq(body, map);
            }
            CompoundCommand::Arithmetic(command) => {
                command.span = map.span(command.span);
                command.left_paren_span = map.span(command.left_paren_span);
                command.expr_span = command.expr_span.map(|span| map.span(span));
                if let Some(expr) = &mut command.expr_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
                command.right_paren_span = map.span(command.right_paren_span);
            }
            CompoundCommand::Time(command) => {
                command.span = map.span(command.span);
                if let Some(inner) = &mut command.command {
                    Self::rebase_stmt(inner.as_mut(), map);
                }
            }
            CompoundCommand::Conditional(command) => {
                command.span = map.span(command.span);
                command.left_bracket_span = map.span(command.left_bracket_span);
                command.right_bracket_span = map.span(command.right_bracket_span);
                Self::rebase_conditional_expr(&mut command.expression, map);
            }
            CompoundCommand::Coproc(command) => {
                command.span = map.span(command.span);
                command.name_span = command.name_span.map(|span| map.span(span));
                Self::rebase_stmt(command.body.as_mut(), map);
            }
            CompoundCommand::Always(command) => {
                command.span = map.span(command.span);
                Self::rebase_stmt_seq(&mut command.body, map);
                Self::rebase_stmt_seq(&mut command.always_body, map);
            }
        }
    }

    pub(super) fn materialize_stmt_seq_source_backing(sequence: &mut StmtSeq, source: &str) {
        for stmt in &mut sequence.stmts {
            Self::materialize_stmt_source_backing(stmt, source);
        }
    }

    pub(super) fn materialize_stmt_source_backing(stmt: &mut Stmt, source: &str) {
        Self::materialize_ast_command_source_backing(&mut stmt.command, source);
    }

    pub(super) fn materialize_ast_command_source_backing(command: &mut AstCommand, source: &str) {
        match command {
            AstCommand::Simple(simple) => {
                Self::materialize_word_source_backing(&mut simple.name, source);
            }
            AstCommand::Builtin(_) | AstCommand::Decl(_) => {}
            AstCommand::Binary(binary) => {
                Self::materialize_stmt_source_backing(binary.left.as_mut(), source);
                Self::materialize_stmt_source_backing(binary.right.as_mut(), source);
            }
            AstCommand::Compound(compound) => {
                Self::materialize_compound_source_backing(compound, source);
            }
            AstCommand::Function(function) => {
                Self::materialize_stmt_source_backing(function.body.as_mut(), source);
            }
            AstCommand::AnonymousFunction(function) => {
                Self::materialize_stmt_source_backing(function.body.as_mut(), source);
            }
        }
    }

    pub(super) fn materialize_compound_source_backing(
        compound: &mut CompoundCommand,
        source: &str,
    ) {
        match compound {
            CompoundCommand::If(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.condition, source);
                Self::materialize_stmt_seq_source_backing(&mut command.then_branch, source);
                for (condition, body) in &mut command.elif_branches {
                    Self::materialize_stmt_seq_source_backing(condition, source);
                    Self::materialize_stmt_seq_source_backing(body, source);
                }
                if let Some(else_branch) = &mut command.else_branch {
                    Self::materialize_stmt_seq_source_backing(else_branch, source);
                }
            }
            CompoundCommand::For(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source)
            }
            CompoundCommand::Repeat(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source)
            }
            CompoundCommand::Foreach(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source)
            }
            CompoundCommand::ArithmeticFor(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source)
            }
            CompoundCommand::While(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.condition, source);
                Self::materialize_stmt_seq_source_backing(&mut command.body, source);
            }
            CompoundCommand::Until(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.condition, source);
                Self::materialize_stmt_seq_source_backing(&mut command.body, source);
            }
            CompoundCommand::Case(command) => {
                for case in &mut command.cases {
                    Self::materialize_stmt_seq_source_backing(&mut case.body, source);
                }
            }
            CompoundCommand::Select(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source)
            }
            CompoundCommand::Subshell(SubshellCommand { body, .. })
            | CompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) => {
                Self::materialize_stmt_seq_source_backing(body, source);
            }
            CompoundCommand::Arithmetic(_) => {}
            CompoundCommand::Time(command) => {
                if let Some(inner) = &mut command.command {
                    Self::materialize_stmt_source_backing(inner.as_mut(), source);
                }
            }
            CompoundCommand::Conditional(_) => {}
            CompoundCommand::Coproc(command) => {
                Self::materialize_stmt_source_backing(command.body.as_mut(), source);
            }
            CompoundCommand::Always(command) => {
                Self::materialize_stmt_seq_source_backing(&mut command.body, source);
                Self::materialize_stmt_seq_source_backing(&mut command.always_body, source);
            }
        }
    }

    pub(super) fn rebase_words<M: SpanMap>(words: &mut [Word], map: M) {
        for word in words {
            Self::rebase_word(word, map);
        }
    }

    pub(super) fn rebase_patterns<M: SpanMap>(patterns: &mut [Pattern], map: M) {
        for pattern in patterns {
            Self::rebase_pattern(pattern, map);
        }
    }

    pub(super) fn materialize_literal_text_source_backing(
        text: &mut LiteralText,
        span: Span,
        source: &str,
    ) {
        match text {
            LiteralText::Source => {
                *text = LiteralText::owned(span.slice(source).to_string());
            }
            LiteralText::CookedSource(cooked) => {
                *text = LiteralText::owned(cooked.to_string());
            }
            LiteralText::Owned(_) => {}
        }
    }

    pub(super) fn materialize_source_text_source_backing(text: &mut SourceText, source: &str) {
        if text.is_source_backed() {
            let span = text.span();
            let cooked = text.slice(source).to_string();
            *text = SourceText::cooked(span, cooked);
        }
    }

    pub(super) fn materialize_word_source_backing(word: &mut Word, source: &str) {
        for part in &mut word.parts {
            Self::materialize_word_part_source_backing(part, source);
        }
    }

    pub(super) fn materialize_pattern_source_backing(pattern: &mut Pattern, source: &str) {
        for part in &mut pattern.parts {
            Self::materialize_pattern_part_source_backing(part, source);
        }
    }

    pub(super) fn materialize_pattern_part_source_backing(
        part: &mut PatternPartNode,
        source: &str,
    ) {
        match &mut part.kind {
            PatternPart::Literal(text) => {
                Self::materialize_literal_text_source_backing(text, part.span, source);
            }
            PatternPart::CharClass(text) => {
                Self::materialize_source_text_source_backing(text, source);
            }
            PatternPart::Group { patterns, .. } => {
                for pattern in patterns {
                    Self::materialize_pattern_source_backing(pattern, source);
                }
            }
            PatternPart::Word(word) => Self::materialize_word_source_backing(word, source),
            PatternPart::AnyString | PatternPart::AnyChar => {}
        }
    }

    pub(super) fn materialize_word_part_source_backing(part: &mut WordPartNode, source: &str) {
        match &mut part.kind {
            WordPart::Literal(text) => {
                Self::materialize_literal_text_source_backing(text, part.span, source);
            }
            WordPart::ZshQualifiedGlob(glob) => {
                Self::materialize_zsh_qualified_glob_source_backing(glob, source);
            }
            WordPart::SingleQuoted { value, .. } => {
                Self::materialize_source_text_source_backing(value, source);
            }
            WordPart::DoubleQuoted { parts, .. } => {
                for part in parts {
                    Self::materialize_word_part_source_backing(part, source);
                }
            }
            WordPart::Parameter(parameter) => {
                Self::materialize_source_text_source_backing(&mut parameter.raw_body, source);
                Self::materialize_parameter_expansion_syntax_source_backing(
                    &mut parameter.syntax,
                    source,
                );
            }
            WordPart::ParameterExpansion {
                reference,
                operator,
                operand,
                operand_word_ast,
                ..
            } => {
                Self::materialize_var_ref_source_backing(reference, source);
                Self::materialize_parameter_operator_source_backing(operator, source);
                if let Some(operand) = operand {
                    Self::materialize_source_text_source_backing(operand, source);
                }
                if let Some(word_ast) = operand_word_ast {
                    Self::materialize_word_source_backing(word_ast, source);
                }
            }
            WordPart::ArrayAccess(reference)
            | WordPart::Length(reference)
            | WordPart::ArrayLength(reference)
            | WordPart::ArrayIndices(reference)
            | WordPart::Transformation { reference, .. } => {
                Self::materialize_var_ref_source_backing(reference, source);
            }
            WordPart::Substring {
                reference,
                offset,
                offset_ast,
                offset_word_ast,
                length,
                length_ast,
                length_word_ast,
                ..
            }
            | WordPart::ArraySlice {
                reference,
                offset,
                offset_ast,
                offset_word_ast,
                length,
                length_ast,
                length_word_ast,
                ..
            } => {
                Self::materialize_var_ref_source_backing(reference, source);
                Self::materialize_source_text_source_backing(offset, source);
                Self::materialize_word_source_backing(offset_word_ast, source);
                if let Some(expr) = offset_ast {
                    Self::materialize_arithmetic_expr_source_backing(expr, source);
                }
                if let Some(length) = length {
                    Self::materialize_source_text_source_backing(length, source);
                }
                if let Some(word_ast) = length_word_ast {
                    Self::materialize_word_source_backing(word_ast, source);
                }
                if let Some(expr) = length_ast {
                    Self::materialize_arithmetic_expr_source_backing(expr, source);
                }
            }
            WordPart::IndirectExpansion {
                reference,
                operator,
                operand,
                operand_word_ast,
                ..
            } => {
                Self::materialize_var_ref_source_backing(reference, source);
                if let Some(operator) = operator {
                    Self::materialize_parameter_operator_source_backing(operator, source);
                }
                if let Some(operand) = operand {
                    Self::materialize_source_text_source_backing(operand, source);
                }
                if let Some(word_ast) = operand_word_ast {
                    Self::materialize_word_source_backing(word_ast, source);
                }
            }
            WordPart::ArithmeticExpansion {
                expression,
                expression_ast,
                expression_word_ast,
                ..
            } => {
                Self::materialize_source_text_source_backing(expression, source);
                Self::materialize_word_source_backing(expression_word_ast, source);
                if let Some(expr) = expression_ast {
                    Self::materialize_arithmetic_expr_source_backing(expr, source);
                }
            }
            WordPart::CommandSubstitution { .. }
            | WordPart::ProcessSubstitution { .. }
            | WordPart::Variable(_)
            | WordPart::PrefixMatch { .. } => {}
        }
    }

    pub(super) fn materialize_var_ref_source_backing(reference: &mut VarRef, source: &str) {
        if let Some(subscript) = &mut reference.subscript {
            Self::materialize_subscript_source_backing(subscript, source);
        }
    }

    pub(super) fn materialize_subscript_source_backing(subscript: &mut Subscript, source: &str) {
        Self::materialize_source_text_source_backing(&mut subscript.text, source);
        if let Some(raw) = &mut subscript.raw {
            Self::materialize_source_text_source_backing(raw, source);
        }
        if let Some(word_ast) = &mut subscript.word_ast {
            Self::materialize_word_source_backing(word_ast, source);
        }
        if let Some(expr) = &mut subscript.arithmetic_ast {
            Self::materialize_arithmetic_expr_source_backing(expr, source);
        }
    }

    pub(super) fn materialize_zsh_qualified_glob_source_backing(
        glob: &mut ZshQualifiedGlob,
        source: &str,
    ) {
        for segment in &mut glob.segments {
            match segment {
                ZshGlobSegment::Pattern(pattern) => {
                    Self::materialize_pattern_source_backing(pattern, source);
                }
                ZshGlobSegment::InlineControl(_) => {}
            }
        }
        if let Some(qualifiers) = &mut glob.qualifiers {
            for fragment in &mut qualifiers.fragments {
                match fragment {
                    ZshGlobQualifier::LetterSequence { text, .. } => {
                        Self::materialize_source_text_source_backing(text, source);
                    }
                    ZshGlobQualifier::NumericArgument { start, end, .. } => {
                        Self::materialize_source_text_source_backing(start, source);
                        if let Some(end) = end {
                            Self::materialize_source_text_source_backing(end, source);
                        }
                    }
                    ZshGlobQualifier::Negation { .. } | ZshGlobQualifier::Flag { .. } => {}
                }
            }
        }
    }

    pub(super) fn materialize_parameter_expansion_syntax_source_backing(
        syntax: &mut ParameterExpansionSyntax,
        source: &str,
    ) {
        match syntax {
            ParameterExpansionSyntax::Bourne(syntax) => match syntax {
                BourneParameterExpansion::Access { reference }
                | BourneParameterExpansion::Length { reference }
                | BourneParameterExpansion::Indices { reference }
                | BourneParameterExpansion::Transformation { reference, .. } => {
                    Self::materialize_var_ref_source_backing(reference, source);
                }
                BourneParameterExpansion::Indirect {
                    reference,
                    operator,
                    operand,
                    operand_word_ast,
                    ..
                } => {
                    Self::materialize_var_ref_source_backing(reference, source);
                    if let Some(operator) = operator {
                        Self::materialize_parameter_operator_source_backing(operator, source);
                    }
                    if let Some(operand) = operand {
                        Self::materialize_source_text_source_backing(operand, source);
                    }
                    if let Some(word_ast) = operand_word_ast {
                        Self::materialize_word_source_backing(word_ast, source);
                    }
                }
                BourneParameterExpansion::PrefixMatch { .. } => {}
                BourneParameterExpansion::Slice {
                    reference,
                    offset,
                    offset_ast,
                    offset_word_ast,
                    length,
                    length_ast,
                    length_word_ast,
                } => {
                    Self::materialize_var_ref_source_backing(reference, source);
                    Self::materialize_source_text_source_backing(offset, source);
                    Self::materialize_word_source_backing(offset_word_ast, source);
                    if let Some(expr) = offset_ast {
                        Self::materialize_arithmetic_expr_source_backing(expr, source);
                    }
                    if let Some(length) = length {
                        Self::materialize_source_text_source_backing(length, source);
                    }
                    if let Some(word_ast) = length_word_ast {
                        Self::materialize_word_source_backing(word_ast, source);
                    }
                    if let Some(expr) = length_ast {
                        Self::materialize_arithmetic_expr_source_backing(expr, source);
                    }
                }
                BourneParameterExpansion::Operation {
                    reference,
                    operator,
                    operand,
                    operand_word_ast,
                    ..
                } => {
                    Self::materialize_var_ref_source_backing(reference, source);
                    Self::materialize_parameter_operator_source_backing(operator, source);
                    if let Some(operand) = operand {
                        Self::materialize_source_text_source_backing(operand, source);
                    }
                    if let Some(word_ast) = operand_word_ast {
                        Self::materialize_word_source_backing(word_ast, source);
                    }
                }
            },
            ParameterExpansionSyntax::Zsh(syntax) => {
                match &mut syntax.target {
                    ZshExpansionTarget::Reference(reference) => {
                        Self::materialize_var_ref_source_backing(reference, source);
                    }
                    ZshExpansionTarget::Word(word) => {
                        Self::materialize_word_source_backing(word, source);
                    }
                    ZshExpansionTarget::Nested(parameter) => {
                        Self::materialize_source_text_source_backing(
                            &mut parameter.raw_body,
                            source,
                        );
                        Self::materialize_parameter_expansion_syntax_source_backing(
                            &mut parameter.syntax,
                            source,
                        );
                    }
                    ZshExpansionTarget::Empty => {}
                }
                for modifier in &mut syntax.modifiers {
                    if let Some(argument) = &mut modifier.argument {
                        Self::materialize_source_text_source_backing(argument, source);
                    }
                    if let Some(argument_word_ast) = &mut modifier.argument_word_ast {
                        Self::materialize_word_source_backing(argument_word_ast, source);
                    }
                }
                if let Some(operation) = &mut syntax.operation {
                    match operation {
                        ZshExpansionOperation::PatternOperation {
                            operand,
                            operand_word_ast,
                            ..
                        }
                        | ZshExpansionOperation::Defaulting {
                            operand,
                            operand_word_ast,
                            ..
                        }
                        | ZshExpansionOperation::TrimOperation {
                            operand,
                            operand_word_ast,
                            ..
                        } => {
                            Self::materialize_source_text_source_backing(operand, source);
                            Self::materialize_word_source_backing(operand_word_ast, source);
                        }
                        ZshExpansionOperation::Unknown { text, word_ast } => {
                            Self::materialize_source_text_source_backing(text, source);
                            Self::materialize_word_source_backing(word_ast, source);
                        }
                        ZshExpansionOperation::ReplacementOperation {
                            pattern,
                            pattern_word_ast,
                            replacement,
                            replacement_word_ast,
                            ..
                        } => {
                            Self::materialize_source_text_source_backing(pattern, source);
                            Self::materialize_word_source_backing(pattern_word_ast, source);
                            if let Some(replacement) = replacement {
                                Self::materialize_source_text_source_backing(replacement, source);
                            }
                            if let Some(replacement_word_ast) = replacement_word_ast {
                                Self::materialize_word_source_backing(replacement_word_ast, source);
                            }
                        }
                        ZshExpansionOperation::Slice {
                            offset,
                            offset_word_ast,
                            length,
                            length_word_ast,
                        } => {
                            Self::materialize_source_text_source_backing(offset, source);
                            Self::materialize_word_source_backing(offset_word_ast, source);
                            if let Some(length) = length {
                                Self::materialize_source_text_source_backing(length, source);
                            }
                            if let Some(length_word_ast) = length_word_ast {
                                Self::materialize_word_source_backing(length_word_ast, source);
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn materialize_parameter_operator_source_backing(
        operator: &mut ParameterOp,
        source: &str,
    ) {
        match operator {
            ParameterOp::RemovePrefixShort { pattern }
            | ParameterOp::RemovePrefixLong { pattern }
            | ParameterOp::RemoveSuffixShort { pattern }
            | ParameterOp::RemoveSuffixLong { pattern } => {
                Self::materialize_pattern_source_backing(pattern, source);
            }
            ParameterOp::ReplaceFirst {
                pattern,
                replacement,
                replacement_word_ast,
            }
            | ParameterOp::ReplaceAll {
                pattern,
                replacement,
                replacement_word_ast,
            } => {
                Self::materialize_pattern_source_backing(pattern, source);
                Self::materialize_source_text_source_backing(replacement, source);
                Self::materialize_word_source_backing(replacement_word_ast, source);
            }
            ParameterOp::UseDefault
            | ParameterOp::AssignDefault
            | ParameterOp::UseReplacement
            | ParameterOp::Error
            | ParameterOp::UpperFirst
            | ParameterOp::UpperAll
            | ParameterOp::LowerFirst
            | ParameterOp::LowerAll => {}
        }
    }

    pub(super) fn materialize_arithmetic_expr_source_backing(
        expr: &mut ArithmeticExprNode,
        source: &str,
    ) {
        match &mut expr.kind {
            ArithmeticExpr::Number(text) => {
                Self::materialize_source_text_source_backing(text, source);
            }
            ArithmeticExpr::Variable(_) => {}
            ArithmeticExpr::Indexed { index, .. } => {
                Self::materialize_arithmetic_expr_source_backing(index, source);
            }
            ArithmeticExpr::ShellWord(word) => {
                Self::materialize_word_source_backing(word, source);
            }
            ArithmeticExpr::Parenthesized { expression } => {
                Self::materialize_arithmetic_expr_source_backing(expression, source);
            }
            ArithmeticExpr::Unary { expr, .. } | ArithmeticExpr::Postfix { expr, .. } => {
                Self::materialize_arithmetic_expr_source_backing(expr, source);
            }
            ArithmeticExpr::Binary { left, right, .. } => {
                Self::materialize_arithmetic_expr_source_backing(left, source);
                Self::materialize_arithmetic_expr_source_backing(right, source);
            }
            ArithmeticExpr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                Self::materialize_arithmetic_expr_source_backing(condition, source);
                Self::materialize_arithmetic_expr_source_backing(then_expr, source);
                Self::materialize_arithmetic_expr_source_backing(else_expr, source);
            }
            ArithmeticExpr::Assignment { target, value, .. } => {
                Self::materialize_arithmetic_lvalue_source_backing(target, source);
                Self::materialize_arithmetic_expr_source_backing(value, source);
            }
        }
    }

    pub(super) fn materialize_arithmetic_lvalue_source_backing(
        target: &mut ArithmeticLvalue,
        source: &str,
    ) {
        match target {
            ArithmeticLvalue::Variable(_) => {}
            ArithmeticLvalue::Indexed { index, .. } => {
                Self::materialize_arithmetic_expr_source_backing(index, source);
            }
        }
    }

    pub(super) fn rebase_word<M: SpanMap>(word: &mut Word, map: M) {
        word.span = map.span(word.span);
        for brace in &mut word.brace_syntax {
            brace.span = map.span(brace.span);
        }
        Self::rebase_word_parts(&mut word.parts, map);
    }

    pub(super) fn rebase_heredoc_body<M: SpanMap>(body: &mut HeredocBody, map: M) {
        body.span = map.span(body.span);
        for part in &mut body.parts {
            Self::rebase_heredoc_body_part(part, map);
        }
    }

    pub(super) fn rebase_pattern<M: SpanMap>(pattern: &mut Pattern, map: M) {
        pattern.span = map.span(pattern.span);
        Self::rebase_pattern_parts(&mut pattern.parts, map);
    }

    pub(super) fn rebase_word_parts<M: SpanMap>(parts: &mut [WordPartNode], map: M) {
        for part in parts {
            Self::rebase_word_part(part, map);
        }
    }

    pub(super) fn rebase_pattern_parts<M: SpanMap>(parts: &mut [PatternPartNode], map: M) {
        for part in parts {
            if let PatternPart::Literal(text) = &mut part.kind {
                map.literal(text, part.span);
            }
            part.span = map.span(part.span);
            match &mut part.kind {
                PatternPart::CharClass(text) => map.source_text(text),
                PatternPart::Group { patterns, .. } => Self::rebase_patterns(patterns, map),
                PatternPart::Word(word) => Self::rebase_word(word, map),
                PatternPart::Literal(_) | PatternPart::AnyString | PatternPart::AnyChar => {}
            }
        }
    }

    pub(super) fn rebase_heredoc_body_part<M: SpanMap>(part: &mut HeredocBodyPartNode, map: M) {
        if let HeredocBodyPart::Literal(text) = &mut part.kind {
            map.literal(text, part.span);
        }
        part.span = map.span(part.span);
        match &mut part.kind {
            HeredocBodyPart::Literal(_) | HeredocBodyPart::Variable(_) => {}
            HeredocBodyPart::CommandSubstitution { body, .. } => Self::rebase_stmt_seq(body, map),
            HeredocBodyPart::ArithmeticExpansion {
                expression,
                expression_ast,
                expression_word_ast,
                ..
            } => {
                map.source_text(expression);
                Self::rebase_word(expression_word_ast, map);
                if let Some(expr) = expression_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
            }
            HeredocBodyPart::Parameter(parameter) => {
                parameter.span = map.span(parameter.span);
                map.source_text(&mut parameter.raw_body);
                Self::rebase_parameter_expansion_syntax(&mut parameter.syntax, map);
            }
        }
    }

    pub(super) fn rebase_word_part<M: SpanMap>(part: &mut WordPartNode, map: M) {
        if let WordPart::Literal(text) = &mut part.kind {
            map.literal(text, part.span);
        }
        part.span = map.span(part.span);
        match &mut part.kind {
            WordPart::ZshQualifiedGlob(glob) => Self::rebase_zsh_qualified_glob(glob, map),
            WordPart::SingleQuoted { value, .. } => map.source_text(value),
            WordPart::DoubleQuoted { parts, .. } => Self::rebase_word_parts(parts, map),
            WordPart::Parameter(parameter) => {
                parameter.span = map.span(parameter.span);
                map.source_text(&mut parameter.raw_body);
                Self::rebase_parameter_expansion_syntax(&mut parameter.syntax, map);
            }
            WordPart::ParameterExpansion {
                reference,
                operator,
                operand,
                operand_word_ast,
                ..
            } => {
                Self::rebase_var_ref(reference, map);
                match operator.as_mut() {
                    ParameterOp::RemovePrefixShort { pattern }
                    | ParameterOp::RemovePrefixLong { pattern }
                    | ParameterOp::RemoveSuffixShort { pattern }
                    | ParameterOp::RemoveSuffixLong { pattern } => {
                        Self::rebase_pattern(pattern, map);
                    }
                    ParameterOp::ReplaceFirst {
                        pattern,
                        replacement,
                        ..
                    }
                    | ParameterOp::ReplaceAll {
                        pattern,
                        replacement,
                        ..
                    } => {
                        Self::rebase_pattern(pattern, map);
                        map.source_text(replacement);
                    }
                    ParameterOp::UseDefault
                    | ParameterOp::AssignDefault
                    | ParameterOp::UseReplacement
                    | ParameterOp::Error
                    | ParameterOp::UpperFirst
                    | ParameterOp::UpperAll
                    | ParameterOp::LowerFirst
                    | ParameterOp::LowerAll => {}
                }
                if let Some(operand) = operand {
                    map.source_text(operand);
                }
                if let Some(word_ast) = operand_word_ast {
                    Self::rebase_word(word_ast, map);
                }
            }
            WordPart::ArrayAccess(reference)
            | WordPart::Length(reference)
            | WordPart::ArrayLength(reference)
            | WordPart::ArrayIndices(reference)
            | WordPart::Transformation { reference, .. } => Self::rebase_var_ref(reference, map),
            WordPart::Substring {
                reference,
                offset,
                offset_ast,
                offset_word_ast,
                length,
                length_ast,
                length_word_ast,
                ..
            }
            | WordPart::ArraySlice {
                reference,
                offset,
                offset_ast,
                offset_word_ast,
                length,
                length_ast,
                length_word_ast,
                ..
            } => {
                Self::rebase_var_ref(reference, map);
                map.source_text(offset);
                Self::rebase_word(offset_word_ast, map);
                if let Some(expr) = offset_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
                if let Some(length) = length {
                    map.source_text(length);
                }
                if let Some(word_ast) = length_word_ast {
                    Self::rebase_word(word_ast, map);
                }
                if let Some(expr) = length_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
            }
            WordPart::IndirectExpansion {
                reference,
                operator,
                operand,
                operand_word_ast,
                ..
            } => {
                Self::rebase_var_ref(reference, map);
                if let Some(operator) = operator {
                    Self::rebase_parameter_operator(operator, map);
                }
                if let Some(operand) = operand {
                    map.source_text(operand);
                }
                if let Some(word_ast) = operand_word_ast {
                    Self::rebase_word(word_ast, map);
                }
            }
            WordPart::ArithmeticExpansion {
                expression,
                expression_ast,
                expression_word_ast,
                ..
            } => {
                map.source_text(expression);
                Self::rebase_word(expression_word_ast, map);
                if let Some(expr) = expression_ast {
                    Self::rebase_arithmetic_expr(expr, map);
                }
            }
            WordPart::CommandSubstitution { body, .. }
            | WordPart::ProcessSubstitution { body, .. } => Self::rebase_stmt_seq(body, map),
            WordPart::Literal(_) | WordPart::Variable(_) | WordPart::PrefixMatch { .. } => {}
        }
    }

    pub(super) fn rebase_zsh_qualified_glob<M: SpanMap>(glob: &mut ZshQualifiedGlob, map: M) {
        glob.span = map.span(glob.span);
        for segment in &mut glob.segments {
            Self::rebase_zsh_glob_segment(segment, map);
        }
        if let Some(qualifiers) = &mut glob.qualifiers {
            Self::rebase_zsh_glob_qualifier_group(qualifiers, map);
        }
    }

    pub(super) fn rebase_zsh_glob_segment<M: SpanMap>(segment: &mut ZshGlobSegment, map: M) {
        match segment {
            ZshGlobSegment::Pattern(pattern) => Self::rebase_pattern(pattern, map),
            ZshGlobSegment::InlineControl(control) => {
                Self::rebase_zsh_inline_glob_control(control, map)
            }
        }
    }

    pub(super) fn rebase_zsh_inline_glob_control<M: SpanMap>(
        control: &mut ZshInlineGlobControl,
        map: M,
    ) {
        match control {
            ZshInlineGlobControl::CaseInsensitive { span }
            | ZshInlineGlobControl::Backreferences { span }
            | ZshInlineGlobControl::StartAnchor { span }
            | ZshInlineGlobControl::EndAnchor { span } => {
                *span = map.span(*span);
            }
        }
    }

    pub(super) fn rebase_zsh_glob_qualifier_group<M: SpanMap>(
        group: &mut ZshGlobQualifierGroup,
        map: M,
    ) {
        group.span = map.span(group.span);
        for fragment in &mut group.fragments {
            match fragment {
                ZshGlobQualifier::Negation { span } | ZshGlobQualifier::Flag { span, .. } => {
                    *span = map.span(*span);
                }
                ZshGlobQualifier::LetterSequence { text, span } => {
                    *span = map.span(*span);
                    map.source_text(text);
                }
                ZshGlobQualifier::NumericArgument { span, start, end } => {
                    *span = map.span(*span);
                    map.source_text(start);
                    if let Some(end) = end {
                        map.source_text(end);
                    }
                }
            }
        }
    }

    pub(super) fn rebase_parameter_expansion_syntax<M: SpanMap>(
        syntax: &mut ParameterExpansionSyntax,
        map: M,
    ) {
        match syntax {
            ParameterExpansionSyntax::Bourne(syntax) => match syntax {
                BourneParameterExpansion::Access { reference }
                | BourneParameterExpansion::Length { reference }
                | BourneParameterExpansion::Indices { reference }
                | BourneParameterExpansion::Transformation { reference, .. } => {
                    Self::rebase_var_ref(reference, map);
                }
                BourneParameterExpansion::Indirect {
                    reference,
                    operand,
                    operator,
                    operand_word_ast,
                    ..
                } => {
                    Self::rebase_var_ref(reference, map);
                    if let Some(operator) = operator {
                        Self::rebase_parameter_operator(operator, map);
                    }
                    if let Some(operand) = operand {
                        map.source_text(operand);
                    }
                    if let Some(word_ast) = operand_word_ast {
                        Self::rebase_word(word_ast, map);
                    }
                }
                BourneParameterExpansion::PrefixMatch { .. } => {}
                BourneParameterExpansion::Slice {
                    reference,
                    offset,
                    offset_ast,
                    offset_word_ast,
                    length,
                    length_ast,
                    length_word_ast,
                } => {
                    Self::rebase_var_ref(reference, map);
                    map.source_text(offset);
                    Self::rebase_word(offset_word_ast, map);
                    if let Some(expr) = offset_ast {
                        Self::rebase_arithmetic_expr(expr, map);
                    }
                    if let Some(length) = length {
                        map.source_text(length);
                    }
                    if let Some(word_ast) = length_word_ast {
                        Self::rebase_word(word_ast, map);
                    }
                    if let Some(expr) = length_ast {
                        Self::rebase_arithmetic_expr(expr, map);
                    }
                }
                BourneParameterExpansion::Operation {
                    reference,
                    operator,
                    operand,
                    operand_word_ast,
                    ..
                } => {
                    Self::rebase_var_ref(reference, map);
                    Self::rebase_parameter_operator(operator, map);
                    if let Some(operand) = operand {
                        map.source_text(operand);
                    }
                    if let Some(word_ast) = operand_word_ast {
                        Self::rebase_word(word_ast, map);
                    }
                }
            },
            ParameterExpansionSyntax::Zsh(syntax) => {
                match &mut syntax.target {
                    ZshExpansionTarget::Reference(reference) => {
                        Self::rebase_var_ref(reference, map)
                    }
                    ZshExpansionTarget::Word(word) => Self::rebase_word(word, map),
                    ZshExpansionTarget::Nested(parameter) => {
                        parameter.span = map.span(parameter.span);
                        map.source_text(&mut parameter.raw_body);
                        Self::rebase_parameter_expansion_syntax(&mut parameter.syntax, map);
                    }
                    ZshExpansionTarget::Empty => {}
                }
                for modifier in &mut syntax.modifiers {
                    modifier.span = map.span(modifier.span);
                    if let Some(argument) = &mut modifier.argument {
                        map.source_text(argument);
                    }
                    if let Some(argument_word_ast) = &mut modifier.argument_word_ast {
                        Self::rebase_word(argument_word_ast, map);
                    }
                }
                if let Some(length_prefix) = &mut syntax.length_prefix {
                    *length_prefix = map.span(*length_prefix);
                }
                if let Some(operation) = &mut syntax.operation {
                    match operation {
                        ZshExpansionOperation::PatternOperation {
                            operand,
                            operand_word_ast,
                            ..
                        }
                        | ZshExpansionOperation::Defaulting {
                            operand,
                            operand_word_ast,
                            ..
                        }
                        | ZshExpansionOperation::TrimOperation {
                            operand,
                            operand_word_ast,
                            ..
                        } => {
                            map.source_text(operand);
                            Self::rebase_word(operand_word_ast, map);
                        }
                        ZshExpansionOperation::Unknown { text, word_ast } => {
                            map.source_text(text);
                            Self::rebase_word(word_ast, map);
                        }
                        ZshExpansionOperation::ReplacementOperation {
                            pattern,
                            pattern_word_ast,
                            replacement,
                            replacement_word_ast,
                            ..
                        } => {
                            map.source_text(pattern);
                            Self::rebase_word(pattern_word_ast, map);
                            if let Some(replacement) = replacement {
                                map.source_text(replacement);
                            }
                            if let Some(replacement_word_ast) = replacement_word_ast {
                                Self::rebase_word(replacement_word_ast, map);
                            }
                        }
                        ZshExpansionOperation::Slice {
                            offset,
                            offset_word_ast,
                            length,
                            length_word_ast,
                        } => {
                            map.source_text(offset);
                            Self::rebase_word(offset_word_ast, map);
                            if let Some(length) = length {
                                map.source_text(length);
                            }
                            if let Some(length_word_ast) = length_word_ast {
                                Self::rebase_word(length_word_ast, map);
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn rebase_parameter_operator<M: SpanMap>(operator: &mut ParameterOp, map: M) {
        match operator {
            ParameterOp::RemovePrefixShort { pattern }
            | ParameterOp::RemovePrefixLong { pattern }
            | ParameterOp::RemoveSuffixShort { pattern }
            | ParameterOp::RemoveSuffixLong { pattern } => {
                Self::rebase_pattern(pattern, map);
            }
            ParameterOp::ReplaceFirst {
                pattern,
                replacement,
                replacement_word_ast,
            }
            | ParameterOp::ReplaceAll {
                pattern,
                replacement,
                replacement_word_ast,
            } => {
                Self::rebase_pattern(pattern, map);
                map.source_text(replacement);
                Self::rebase_word(replacement_word_ast, map);
            }
            ParameterOp::UseDefault
            | ParameterOp::AssignDefault
            | ParameterOp::UseReplacement
            | ParameterOp::Error
            | ParameterOp::UpperFirst
            | ParameterOp::UpperAll
            | ParameterOp::LowerFirst
            | ParameterOp::LowerAll => {}
        }
    }

    pub(super) fn rebase_conditional_expr<M: SpanMap>(expr: &mut ConditionalExpr, map: M) {
        match expr {
            ConditionalExpr::Binary(binary) => {
                binary.op_span = map.span(binary.op_span);
                Self::rebase_conditional_expr(&mut binary.left, map);
                Self::rebase_conditional_expr(&mut binary.right, map);
            }
            ConditionalExpr::Unary(unary) => {
                unary.op_span = map.span(unary.op_span);
                Self::rebase_conditional_expr(&mut unary.expr, map);
            }
            ConditionalExpr::Parenthesized(paren) => {
                paren.left_paren_span = map.span(paren.left_paren_span);
                paren.right_paren_span = map.span(paren.right_paren_span);
                Self::rebase_conditional_expr(&mut paren.expr, map);
            }
            ConditionalExpr::Word(word) | ConditionalExpr::Regex(word) => {
                Self::rebase_word(word, map);
            }
            ConditionalExpr::Pattern(pattern) => Self::rebase_pattern(pattern, map),
            ConditionalExpr::VarRef(var_ref) => Self::rebase_var_ref(var_ref, map),
            ConditionalExpr::Module(module) => {
                module.span = map.span(module.span);
                Self::rebase_word(&mut module.name, map);
                Self::rebase_words(&mut module.operands, map);
            }
        }
    }

    pub(super) fn rebase_arithmetic_expr<M: SpanMap>(expr: &mut ArithmeticExprNode, map: M) {
        expr.span = map.span(expr.span);
        match &mut expr.kind {
            ArithmeticExpr::Number(text) => map.source_text(text),
            ArithmeticExpr::Variable(_) => {}
            ArithmeticExpr::Indexed { index, .. } => Self::rebase_arithmetic_expr(index, map),
            ArithmeticExpr::ShellWord(word) => Self::rebase_word(word, map),
            ArithmeticExpr::Parenthesized { expression } => {
                Self::rebase_arithmetic_expr(expression, map)
            }
            ArithmeticExpr::Unary { expr, .. } | ArithmeticExpr::Postfix { expr, .. } => {
                Self::rebase_arithmetic_expr(expr, map)
            }
            ArithmeticExpr::Binary { left, right, .. } => {
                Self::rebase_arithmetic_expr(left, map);
                Self::rebase_arithmetic_expr(right, map);
            }
            ArithmeticExpr::Conditional {
                condition,
                then_expr,
                else_expr,
            } => {
                Self::rebase_arithmetic_expr(condition, map);
                Self::rebase_arithmetic_expr(then_expr, map);
                Self::rebase_arithmetic_expr(else_expr, map);
            }
            ArithmeticExpr::Assignment { target, value, .. } => {
                Self::rebase_arithmetic_lvalue(target, map);
                Self::rebase_arithmetic_expr(value, map);
            }
        }
    }

    pub(super) fn rebase_arithmetic_lvalue<M: SpanMap>(target: &mut ArithmeticLvalue, map: M) {
        match target {
            ArithmeticLvalue::Variable(_) => {}
            ArithmeticLvalue::Indexed { index, .. } => Self::rebase_arithmetic_expr(index, map),
        }
    }
}
