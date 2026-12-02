use super::*;

impl<'a> Parser<'a> {
    pub(super) fn comment_start(comment: Comment) -> usize {
        usize::from(comment.range.start())
    }

    pub(super) fn is_inline_comment(source: &str, stmt: &Stmt, comment: Comment) -> bool {
        let comment_start = Self::comment_start(comment);
        if comment_start < stmt.span.end.offset() {
            return false;
        }
        source
            .get(stmt.span.end.offset()..comment_start)
            .is_some_and(|gap| !gap.contains('\n'))
    }

    pub(super) fn take_comments_before(
        comments: &mut VecDeque<Comment>,
        end_offset: usize,
    ) -> VecDeque<Comment> {
        let mut taken = VecDeque::new();
        while comments
            .front()
            .is_some_and(|comment| Self::comment_start(*comment) < end_offset)
        {
            let Some(comment) = comments.pop_front() else {
                unreachable!("front comment should exist while draining");
            };
            taken.push_back(comment);
        }
        taken
    }

    pub(super) fn attach_comments_to_file(&self, file: &mut File) {
        let mut comments = self.comments.iter().copied().collect::<VecDeque<_>>();
        Self::attach_comments_to_stmt_seq_with_source(self.input, &mut file.body, &mut comments);
        file.body.trailing_comments.extend(comments);
    }

    pub(super) fn attach_comments_to_stmt_seq_with_source(
        source: &str,
        sequence: &mut StmtSeq,
        comments: &mut VecDeque<Comment>,
    ) {
        if sequence.stmts.is_empty() {
            sequence
                .trailing_comments
                .extend(Self::take_comments_before(
                    comments,
                    sequence.span.end.offset(),
                ));
            sequence.span = Span::at(sequence.span.end);
            return;
        }

        for (index, stmt) in sequence.stmts.iter_mut().enumerate() {
            let leading = Self::take_comments_before(comments, stmt.span.start.offset());
            if index == 0 {
                sequence.leading_comments.extend(leading);
            } else {
                stmt.leading_comments.extend(leading);
            }

            let mut nested = Self::take_comments_before(comments, stmt.span.end.offset());
            Self::attach_comments_to_stmt_with_source(source, stmt, &mut nested);
            Self::keep_interior_comments(stmt, nested);

            if stmt.inline_comment.is_none()
                && comments
                    .front()
                    .is_some_and(|comment| Self::is_inline_comment(source, stmt, *comment))
            {
                stmt.inline_comment = comments.pop_front();
            }
        }

        sequence
            .trailing_comments
            .extend(Self::take_comments_before(
                comments,
                sequence.span.end.offset(),
            ));
        // Sequence spans cover the body region while comments are partitioned, then shrink to the statements.
        if let (Some(first), Some(last)) = (sequence.stmts.first(), sequence.stmts.last()) {
            sequence.span = Span::from_positions(first.span.start, last.span.end);
        }
    }

    /// Comments before `stmt` lead it; comments inside it go to nested owners or stay as interior comments.
    fn attach_comments_to_nested_stmt_with_source(
        source: &str,
        stmt: &mut Stmt,
        comments: &mut VecDeque<Comment>,
    ) {
        stmt.leading_comments.extend(Self::take_comments_before(
            comments,
            stmt.span.start.offset(),
        ));
        let mut nested = Self::take_comments_before(comments, stmt.span.end.offset());
        Self::attach_comments_to_stmt_with_source(source, stmt, &mut nested);
        Self::keep_interior_comments(stmt, nested);
    }

    /// Comments inside a command or process substitution already belong to that substitution's body.
    fn keep_interior_comments(stmt: &mut Stmt, comments: VecDeque<Comment>) {
        if comments.is_empty() {
            return;
        }
        let mut substitutions = Vec::new();
        collect_stmt_substitution_spans(stmt, &mut substitutions);
        stmt.interior_comments
            .extend(comments.into_iter().filter(|comment| {
                let start = Self::comment_start(*comment);
                !substitutions
                    .iter()
                    .any(|span| span.start.offset() <= start && start < span.end.offset())
            }));
    }

    pub(super) fn attach_comments_to_stmt_with_source(
        source: &str,
        stmt: &mut Stmt,
        comments: &mut VecDeque<Comment>,
    ) {
        match &mut stmt.command {
            AstCommand::Binary(binary) => {
                Self::attach_comments_to_nested_stmt_with_source(
                    source,
                    binary.left.as_mut(),
                    comments,
                );
                Self::attach_comments_to_nested_stmt_with_source(
                    source,
                    binary.right.as_mut(),
                    comments,
                );
            }
            AstCommand::Compound(compound) => {
                Self::attach_comments_to_compound_with_source(source, compound, comments);
            }
            AstCommand::Function(function) => {
                Self::attach_comments_to_nested_stmt_with_source(
                    source,
                    function.body.as_mut(),
                    comments,
                );
            }
            AstCommand::AnonymousFunction(function) => {
                Self::attach_comments_to_nested_stmt_with_source(
                    source,
                    function.body.as_mut(),
                    comments,
                );
            }
            AstCommand::Simple(_) | AstCommand::Builtin(_) | AstCommand::Decl(_) => {}
        }
    }

    pub(super) fn attach_comments_to_compound_with_source(
        source: &str,
        command: &mut CompoundCommand,
        comments: &mut VecDeque<Comment>,
    ) {
        match command {
            CompoundCommand::If(command) => {
                let mut condition =
                    Self::take_comments_before(comments, command.condition.span.end.offset());
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.condition,
                    &mut condition,
                );
                command.condition.trailing_comments.extend(condition);

                let mut then_branch =
                    Self::take_comments_before(comments, command.then_branch.span.end.offset());
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.then_branch,
                    &mut then_branch,
                );
                command.then_branch.trailing_comments.extend(then_branch);

                for (condition_seq, body_seq) in &mut command.elif_branches {
                    let mut elif_condition =
                        Self::take_comments_before(comments, condition_seq.span.end.offset());
                    Self::attach_comments_to_stmt_seq_with_source(
                        source,
                        condition_seq,
                        &mut elif_condition,
                    );
                    condition_seq.trailing_comments.extend(elif_condition);

                    let mut elif_body =
                        Self::take_comments_before(comments, body_seq.span.end.offset());
                    Self::attach_comments_to_stmt_seq_with_source(source, body_seq, &mut elif_body);
                    body_seq.trailing_comments.extend(elif_body);
                }

                if let Some(else_branch) = &mut command.else_branch {
                    let mut else_comments = std::mem::take(comments);
                    Self::attach_comments_to_stmt_seq_with_source(
                        source,
                        else_branch,
                        &mut else_comments,
                    );
                    else_branch.trailing_comments.extend(else_comments);
                }
            }
            CompoundCommand::For(command) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Repeat(command) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Foreach(command) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::ArithmeticFor(command) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::While(command) => {
                let mut condition =
                    Self::take_comments_before(comments, command.condition.span.end.offset());
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.condition,
                    &mut condition,
                );
                command.condition.trailing_comments.extend(condition);

                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Until(command) => {
                let mut condition =
                    Self::take_comments_before(comments, command.condition.span.end.offset());
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.condition,
                    &mut condition,
                );
                command.condition.trailing_comments.extend(condition);

                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Case(command) => {
                for case in &mut command.cases {
                    let mut body_comments =
                        Self::take_comments_before(comments, case.body.span.end.offset());
                    Self::attach_comments_to_stmt_seq_with_source(
                        source,
                        &mut case.body,
                        &mut body_comments,
                    );
                    case.body.trailing_comments.extend(body_comments);
                    if case.body.is_empty()
                        && let Some(terminator_span) = case.terminator_span
                    {
                        case.body.span = Span::at(terminator_span.start);
                    }
                }
            }
            CompoundCommand::Select(command) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Subshell(SubshellCommand { body, .. })
            | CompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) => {
                let mut body_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(source, body, &mut body_comments);
                body.trailing_comments.extend(body_comments);
            }
            CompoundCommand::Always(command) => {
                let mut body_comments =
                    Self::take_comments_before(comments, command.body.span.end.offset());
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.body,
                    &mut body_comments,
                );
                command.body.trailing_comments.extend(body_comments);

                let mut always_comments = std::mem::take(comments);
                Self::attach_comments_to_stmt_seq_with_source(
                    source,
                    &mut command.always_body,
                    &mut always_comments,
                );
                command
                    .always_body
                    .trailing_comments
                    .extend(always_comments);
            }
            CompoundCommand::Time(command) => {
                if let Some(inner) = &mut command.command {
                    Self::attach_comments_to_nested_stmt_with_source(
                        source,
                        inner.as_mut(),
                        comments,
                    );
                }
            }
            CompoundCommand::Coproc(command) => {
                Self::attach_comments_to_nested_stmt_with_source(
                    source,
                    command.body.as_mut(),
                    comments,
                );
            }
            CompoundCommand::Arithmetic(_) | CompoundCommand::Conditional(_) => {}
        }
    }
}

fn collect_stmt_substitution_spans(stmt: &Stmt, spans: &mut Vec<Span>) {
    for redirect in stmt.redirects.iter() {
        if let Some(word) = redirect.word_target() {
            collect_word_substitution_spans(&word.parts, spans);
        }
    }
    let assignments = |assignments: &[Assignment], spans: &mut Vec<Span>| {
        for assignment in assignments {
            match &assignment.value {
                AssignmentValue::Scalar(word) => {
                    collect_word_substitution_spans(&word.parts, spans)
                }
                AssignmentValue::Compound(array) => {
                    for element in &array.elements {
                        collect_word_substitution_spans(&element.value().parts, spans);
                    }
                }
            }
        }
    };
    match &stmt.command {
        AstCommand::Simple(command) => {
            assignments(&command.assignments, spans);
            for word in std::iter::once(&command.name).chain(&command.args) {
                collect_word_substitution_spans(&word.parts, spans);
            }
        }
        AstCommand::Decl(command) => {
            assignments(&command.assignments, spans);
            for operand in &command.operands {
                match operand {
                    DeclOperand::Flag(word) | DeclOperand::Dynamic(word) => {
                        collect_word_substitution_spans(&word.parts, spans);
                    }
                    DeclOperand::Assignment(assignment) => {
                        assignments(std::slice::from_ref(assignment), spans);
                    }
                    DeclOperand::Name(_) => {}
                }
            }
        }
        AstCommand::Builtin(_)
        | AstCommand::Binary(_)
        | AstCommand::Compound(_)
        | AstCommand::Function(_)
        | AstCommand::AnonymousFunction(_) => {}
    }
}

fn collect_word_substitution_spans(parts: &[WordPartNode], spans: &mut Vec<Span>) {
    for part in parts {
        match &part.kind {
            WordPart::CommandSubstitution { .. } | WordPart::ProcessSubstitution { .. } => {
                spans.push(part.span);
            }
            WordPart::DoubleQuoted { parts, .. } => collect_word_substitution_spans(parts, spans),
            _ => {}
        }
    }
}
