use super::*;

fn parse_bash(input: &str) -> File {
    Parser::with_dialect(input, ShellDialect::Bash)
        .parse()
        .unwrap()
        .file
}

fn parse_zsh(input: &str) -> File {
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file
}

fn stmt_slices<'a>(sequence: &StmtSeq, input: &'a str) -> Vec<&'a str> {
    sequence.iter().map(|stmt| stmt.span.slice(input)).collect()
}

fn expect_brace_group(stmt: &Stmt) -> &BraceGroupCommand {
    let AstCommand::Compound(AstCompoundCommand::BraceGroup(group)) = &stmt.command else {
        panic!("expected brace group");
    };
    group
}

fn expect_subshell(stmt: &Stmt) -> &SubshellCommand {
    let AstCommand::Compound(AstCompoundCommand::Subshell(subshell)) = &stmt.command else {
        panic!("expected subshell");
    };
    subshell
}

#[test]
fn test_brace_group_and_subshell_spans_cover_their_delimiters() {
    let input = "{ a; b; }\n( c; d )\n";
    let script = parse_bash(input);

    let group = expect_brace_group(&script.body[0]);
    assert_eq!(group.span.slice(input), "{ a; b; }");
    assert_eq!(group.left_brace_span().slice(input), "{");
    assert_eq!(group.right_brace_span().slice(input), "}");
    assert_eq!(group.body.span.slice(input), "a; b");

    let subshell = expect_subshell(&script.body[1]);
    assert_eq!(subshell.span.slice(input), "( c; d )");
    assert_eq!(subshell.left_paren_span().slice(input), "(");
    assert_eq!(subshell.right_paren_span().slice(input), ")");
    assert_eq!(subshell.body.span.slice(input), "c; d");
}

#[test]
fn test_nested_subshell_closed_by_double_paren_token_keeps_each_paren() {
    let input = "( (a))\n";
    let script = parse_bash(input);

    let outer = expect_subshell(&script.body[0]);
    assert_eq!(outer.span.slice(input), "( (a))");
    let inner = expect_subshell(&outer.body[0]);
    assert_eq!(inner.span.slice(input), "(a)");
    assert_eq!(outer.body.span.slice(input), "(a)");
}

#[test]
fn test_compound_statement_span_includes_prefix_and_trailing_redirects() {
    let input = "{ a; } >log\n>f ( b ) 2>&1\n";
    let script = parse_bash(input);

    assert_eq!(
        stmt_slices(&script.body, input),
        vec!["{ a; } >log", ">f ( b ) 2>&1"]
    );
    assert_eq!(
        expect_brace_group(&script.body[0]).span.slice(input),
        "{ a; }"
    );
    assert_eq!(expect_subshell(&script.body[1]).span.slice(input), "( b )");
}

#[test]
fn test_statement_spans_exclude_terminators_newlines_and_inline_comments() {
    let input = "echo x >f\necho y; # note\nsleep 1 & # bg\n! a | b\nx=1\n";
    let script = parse_bash(input);

    assert_eq!(
        stmt_slices(&script.body, input),
        vec!["echo x >f", "echo y", "sleep 1", "! a | b", "x=1"]
    );
    assert_eq!(script.body[1].terminator_span.unwrap().slice(input), ";");
    assert_eq!(script.body[2].terminator_span.unwrap().slice(input), "&");
    let inline = script.body[1].inline_comment.unwrap();
    assert_eq!(inline.range.slice(input), "# note");
    assert_eq!(
        expect_simple(&script.body[0]).span.slice(input),
        "echo x >f"
    );
}

#[test]
fn test_newline_terminated_statement_takes_same_line_comment_as_inline_comment() {
    let input = "echo x # note\n";
    let script = parse_bash(input);

    assert_eq!(script.body[0].span.slice(input), "echo x");
    assert!(script.body[0].leading_comments.is_empty());
    assert_eq!(
        script.body[0].inline_comment.unwrap().range.slice(input),
        "# note"
    );
}

#[test]
fn test_comments_inside_a_statement_are_interior_and_comments_before_an_operand_lead_it() {
    let input = "arr=(\n  # a\n  x # b\n)\n[[ x &&\n  # c\n  y ]]\nfoo |\n  # d\n  bar\n";
    let script = parse_bash(input);
    let slices = |comments: &[Comment]| {
        comments
            .iter()
            .map(|comment| comment.range.slice(input))
            .collect::<Vec<_>>()
    };

    assert!(script.body[0].leading_comments.is_empty());
    assert_eq!(
        slices(&script.body[0].interior_comments),
        vec!["# a", "# b"]
    );
    assert!(script.body[1].leading_comments.is_empty());
    assert_eq!(slices(&script.body[1].interior_comments), vec!["# c"]);

    let AstCommand::Binary(pipeline) = &script.body[2].command else {
        panic!("expected pipeline");
    };
    assert!(script.body[2].interior_comments.is_empty());
    assert_eq!(slices(&pipeline.right.leading_comments), vec!["# d"]);
    assert!(pipeline.right.interior_comments.is_empty());
}

#[test]
fn test_comments_inside_substitution_bodies_are_not_interior_comments() {
    let input = "cat <( # c5\necho in)\nx=$( # c6\necho in)\n";
    let script = parse_bash(input);

    for (stmt, comment) in script.body.stmts.iter().zip(["# c5", "# c6"]) {
        assert!(stmt.interior_comments.is_empty(), "{comment}");
        let word = match &stmt.command {
            AstCommand::Simple(command) if command.has_name() => &command.args[0],
            AstCommand::Simple(command) => match &command.assignments[0].value {
                AssignmentValue::Scalar(word) => word,
                AssignmentValue::Compound(_) => panic!("expected scalar assignment"),
            },
            _ => panic!("expected simple command"),
        };
        let (WordPart::ProcessSubstitution { body, .. }
        | WordPart::CommandSubstitution { body, .. }) = &word.parts[0].kind
        else {
            panic!("expected substitution");
        };
        assert_eq!(body.leading_comments[0].range.slice(input), comment);
    }
}

#[test]
fn test_zsh_statement_spans_exclude_background_variants_and_newline() {
    let input = "echo x >| f\nsleep 1 &!\nsleep 2 &|\na |& b\n";
    let script = parse_zsh(input);

    assert_eq!(
        stmt_slices(&script.body, input),
        vec!["echo x >| f", "sleep 1", "sleep 2", "a |& b"]
    );
    assert_eq!(script.body[1].terminator_span.unwrap().slice(input), "&!");
    assert_eq!(script.body[2].terminator_span.unwrap().slice(input), "&|");
}

#[test]
fn test_list_and_pipeline_operand_spans_stop_before_operators() {
    let input = "a && b || c | d\n";
    let script = parse_bash(input);

    let or = expect_binary(&script.body[0]);
    assert_eq!(or.left.span.slice(input), "a && b");
    assert_eq!(or.right.span.slice(input), "c | d");
    let and = expect_binary(&or.left);
    assert_eq!(and.left.span.slice(input), "a");
    assert_eq!(expect_simple(&and.left).span.slice(input), "a");
    let pipe = expect_binary(&or.right);
    assert_eq!(pipe.left.span.slice(input), "c");
}

#[test]
fn test_compound_spans_end_at_their_closing_keyword() {
    let input = "\
if a; then b; fi >f
while a; do b; done
until a; do b; done
for i in 1; do b; done
select x in a; do b; done
case $x in a) b;; esac
f() { a; } >log
time a | b
coproc c
";
    let script = parse_bash(input);

    assert_eq!(
        stmt_slices(&script.body, input),
        vec![
            "if a; then b; fi >f",
            "while a; do b; done",
            "until a; do b; done",
            "for i in 1; do b; done",
            "select x in a; do b; done",
            "case $x in a) b;; esac",
            "f() { a; } >log",
            "time a | b",
            "coproc c",
        ]
    );
    let (compound, redirects) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert_eq!(command.span.slice(input), "if a; then b; fi");
    assert_eq!(redirects[0].span.slice(input), ">f");
    let function = expect_function(&script.body[6]);
    assert_eq!(function.span.slice(input), "f() { a; } >log");
    assert_eq!(function.body.span.slice(input), "{ a; } >log");
}

#[test]
fn test_statements_before_closing_delimiters_record_terminators() {
    let input = "if a; then b; fi\nwhile c; do d; done\ncase $x in y) e; esac\n{ f; }\n( g; )\n";
    let script = parse_bash(input);

    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert_eq!(command.condition.span.slice(input), "a");
    assert_eq!(
        command.condition[0].terminator,
        Some(StmtTerminator::Semicolon)
    );
    assert_eq!(command.then_branch.span.slice(input), "b");
    assert_eq!(
        command.then_branch[0].terminator_span.unwrap().slice(input),
        ";"
    );

    let (compound, _) = expect_compound(&script.body[1]);
    let AstCompoundCommand::While(command) = compound else {
        panic!("expected while command");
    };
    assert_eq!(command.body.span.slice(input), "d");
    assert_eq!(command.body[0].terminator, Some(StmtTerminator::Semicolon));

    let (compound, _) = expect_compound(&script.body[2]);
    let AstCompoundCommand::Case(command) = compound else {
        panic!("expected case command");
    };
    assert_eq!(command.cases[0].body.span.slice(input), "e");
    assert_eq!(
        command.cases[0].body[0].terminator,
        Some(StmtTerminator::Semicolon)
    );

    let group = expect_brace_group(&script.body[3]);
    assert_eq!(group.body[0].span.slice(input), "f");
    let subshell = expect_subshell(&script.body[4]);
    assert_eq!(subshell.body[0].span.slice(input), "g");
}

#[test]
fn test_case_item_bodies_stop_before_case_terminators() {
    let input = "case $x in\n  a) echo a ;;\n  b) ;;\n  c) echo c\n    ;;\nesac\n";
    let script = parse_bash(input);

    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::Case(command) = compound else {
        panic!("expected case command");
    };
    assert_eq!(command.cases[0].body.span.slice(input), "echo a");
    let empty = command.cases[1].body.span;
    assert_eq!(empty.start, empty.end);
    assert_eq!(empty.start, command.cases[1].terminator_span.unwrap().start);
    assert_eq!(command.cases[2].body.span.slice(input), "echo c");
}

#[test]
fn test_empty_sequence_has_zero_length_span_at_closing_delimiter() {
    let input = "f() { }\n";
    let script = parse_zsh(input);

    let function = expect_function(&script.body[0]);
    let group = expect_brace_group(&function.body);
    assert_eq!(group.span.slice(input), "{ }");
    assert!(group.body.is_empty());
    assert_eq!(group.body.span.start, group.body.span.end);
    assert_eq!(group.body.span.start, group.right_brace_span().start);
}

#[test]
fn test_file_body_span_covers_statements_only() {
    let input = "# header\n\necho a\necho b # tail\n# trailing\n";
    let script = parse_bash(input);

    assert_eq!(script.body.span.slice(input), "echo a\necho b");
    assert_eq!(script.span.slice(input), input);

    let empty = parse_bash("# only a comment\n");
    assert_eq!(empty.body.span.start, empty.body.span.end);
}

#[test]
fn test_heredoc_bodies_stay_outside_statement_spans() {
    let input = "a <<A; b <<B\nbodyA\nA\nbodyB\nB\n";
    let script = parse_bash(input);

    assert_eq!(stmt_slices(&script.body, input), vec!["a <<A", "b <<B"]);
    let first = redirect_heredoc(&script.body[0].redirects[0]);
    let second = redirect_heredoc(&script.body[1].redirects[0]);
    assert_eq!(first.body.span.slice(input), "bodyA\n");
    assert_eq!(second.body.span.slice(input), "bodyB\n");
    assert!(script.body[1].span.end.offset() <= first.body.span.start.offset());
}

#[test]
fn test_heredoc_inside_brace_group_is_inside_the_group_span() {
    let input = "{ cat <<EOF\nbody\nEOF\n} >log\n";
    let script = parse_bash(input);

    assert_eq!(
        script.body[0].span.slice(input),
        "{ cat <<EOF\nbody\nEOF\n} >log"
    );
    let group = expect_brace_group(&script.body[0]);
    assert_eq!(group.body[0].span.slice(input), "cat <<EOF");
}

#[test]
fn test_assignment_only_command_name_is_zero_length_at_command_end() {
    let input = "x=1 y=2\n>out\necho z\n";
    let script = parse_bash(input);

    let assignments = expect_simple(&script.body[0]);
    assert!(!assignments.has_name());
    assert_eq!(assignments.span.slice(input), "x=1 y=2");
    assert_eq!(assignments.name.span.start, assignments.span.end);
    assert_eq!(assignments.name.span.end, assignments.span.end);

    let redirect_only = expect_simple(&script.body[1]);
    assert!(!redirect_only.has_name());
    assert_eq!(redirect_only.name.span.start.line(), 2);
    assert_eq!(redirect_only.name.span.start, redirect_only.span.end);

    assert!(expect_simple(&script.body[2]).has_name());
}

fn word_slices<'a>(words: &[Word], input: &'a str) -> Vec<&'a str> {
    words.iter().map(|word| word.span.slice(input)).collect()
}

fn alias_slices<'a>(file: &File, input: &'a str) -> Vec<&'a str> {
    file.alias_expansions
        .iter()
        .map(|span| span.slice(input))
        .collect()
}

fn command_substitution_body(stmt: &Stmt) -> &StmtSeq {
    let command = expect_simple(stmt);
    let AssignmentValue::Scalar(value) = &command.assignments[0].value else {
        panic!("expected scalar assignment");
    };
    let WordPart::CommandSubstitution { body, .. } = &value.parts[0].kind else {
        panic!("expected command substitution");
    };
    body
}

#[test]
fn test_alias_text_nodes_anchor_at_the_invocation_word() {
    let input =
        "shopt -s expand_aliases\nalias ll='ls -l $unset_thing \"a b\"'\nll /tmp\necho next\n";
    let script = parse_bash(input);

    assert_eq!(alias_slices(&script, input), vec!["ll"]);
    let stmt = &script.body[2];
    assert_eq!(stmt.span.slice(input), "ll /tmp");
    let command = expect_simple(stmt);
    assert_eq!(command.name.render(input), "ls");
    assert_eq!(command.name.span.slice(input), "ll");
    assert_eq!(
        word_slices(&command.args, input),
        vec!["ll", "ll", "ll", "/tmp"]
    );
    for word in &command.args[..3] {
        assert_eq!(word.span.start.line(), 3);
        assert!(word.parts.iter().all(|part| part.span == command.name.span));
    }
    assert_eq!(command.args[1].render(input), "$unset_thing");
    assert_eq!(command.args[2].render(input), "a b");
    assert_eq!(
        script.alias_expansion_containing(command.args[1].span),
        Some(command.name.span)
    );
    assert_eq!(
        script.alias_expansion_containing(command.args[3].span),
        None
    );
}

#[test]
fn test_trailing_space_and_nested_aliases_keep_every_word() {
    let input = "shopt -s expand_aliases\nalias s='sudo '\nalias ll='ls -l $x'\nalias b='echo inner $y'\nalias a='b outer $x'\ns ll /tmp\na z\n";
    let script = parse_bash(input);

    assert_eq!(alias_slices(&script, input), vec!["s", "ll", "a"]);
    let chained = expect_simple(&script.body[5]);
    assert_eq!(chained.name.span.slice(input), "s");
    assert_eq!(
        word_slices(&chained.args, input),
        vec!["ll", "ll", "ll", "/tmp"]
    );
    assert_eq!(chained.args[0].render(input), "ls");

    let nested = expect_simple(&script.body[6]);
    assert_eq!(nested.name.render(input), "echo");
    assert_eq!(
        nested
            .args
            .iter()
            .map(|word| word.render(input))
            .collect::<Vec<_>>(),
        vec!["inner", "$y", "outer", "$x", "z"]
    );
    assert_eq!(
        word_slices(&nested.args, input),
        vec!["a", "a", "a", "a", "z"]
    );
}

#[test]
fn test_alias_redirects_do_not_stretch_the_statement_past_its_last_word() {
    let input =
        "shopt -s expand_aliases\nalias quiet='>/dev/null 2>&1 echo'\nquiet hi\necho next\n";
    let script = parse_bash(input);

    let stmt = &script.body[2];
    assert_eq!(stmt.span.slice(input), "quiet hi");
    assert_eq!(stmt.redirects.len(), 2);
    for redirect in &stmt.redirects {
        assert_eq!(redirect.span.slice(input), "quiet");
        assert_eq!(redirect.operator_span.slice(input), "quiet");
    }
}

#[test]
fn test_alias_that_opens_or_closes_a_compound_spans_its_invocation() {
    let input = "shopt -s expand_aliases\nalias begin='{ echo a;'\nalias fin='echo end; fi'\nbegin echo b; }\nif true; then fin\necho next\n";
    let script = parse_bash(input);

    assert_eq!(alias_slices(&script, input), vec!["begin", "fin"]);
    let group = expect_brace_group(&script.body[3]);
    assert_eq!(group.span.slice(input), "begin echo b; }");
    assert_eq!(
        script.alias_expansion_containing(group.left_brace_span()),
        Some(script.alias_expansions[0])
    );
    assert_eq!(stmt_slices(&group.body, input), vec!["begin", "echo b"]);

    let (compound, _) = expect_compound(&script.body[4]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert_eq!(command.span.slice(input), "if true; then fin");
    let IfSyntax::ThenFi { fi_span, .. } = command.syntax else {
        panic!("expected then/fi syntax");
    };
    assert_eq!(fi_span.slice(input), "fin");
    assert_eq!(script.body[5].span.slice(input), "echo next");
}

#[test]
fn test_alias_in_command_substitution_anchors_inside_the_substitution() {
    let input = "shopt -s expand_aliases\nalias ll='ls -l $x'\nv=$(ll /tmp)\nw=`ll /var`\n";
    let script = parse_bash(input);

    assert_eq!(alias_slices(&script, input), vec!["ll", "ll"]);
    assert_eq!(script.alias_expansions[0].start.line(), 3);
    assert_eq!(script.alias_expansions[1].start.line(), 4);
    for (stmt, input_word) in script.body.stmts[2..].iter().zip(["/tmp", "/var"]) {
        let inner = expect_simple(&command_substitution_body(stmt)[0]);
        assert_eq!(inner.name.span.slice(input), "ll");
        assert_eq!(
            word_slices(&inner.args, input),
            vec!["ll", "ll", input_word]
        );
    }
}

#[test]
fn test_alias_heredocs_anchor_alias_text_and_keep_input_text_exact() {
    let input = "shopt -s expand_aliases\nalias hd2='cat <<EOF\ninside $y\nEOF\n'\nalias hd='cat <<EOF\nline $x\nmore'\nhd2\nhd rest\nEOF\necho after\n";
    let script = parse_bash(input);

    let closed = redirect_heredoc(&script.body[3].redirects[0]);
    assert_eq!(closed.body.span.slice(input), "hd2");
    assert!(
        closed
            .body
            .parts
            .iter()
            .all(|part| part.span.slice(input) == "hd2")
    );
    assert_eq!(closed.body.render(input), "inside $y\n");

    let open = redirect_heredoc(&script.body[4].redirects[0]);
    assert_eq!(open.body.span.slice(input), "hd rest\n");
    assert_eq!(open.body.render(input), "line $x\nmore rest\n");
    assert_eq!(
        heredoc_top_level_part_slices(&open.body, input).last(),
        Some(&" rest\n")
    );
    assert_eq!(script.body[5].span.slice(input), "echo after");
}

#[test]
fn test_nested_parse_rebases_redirect_operators_and_case_terminators() {
    let input = "x=$(echo hi >out)\ny=$(case $x in a) echo;; esac)\n";
    let script = parse_bash(input);

    let echo = command_substitution_body(&script.body[0]);
    assert_eq!(echo[0].redirects[0].operator_span.slice(input), ">");

    let case = command_substitution_body(&script.body[1]);
    let (compound, _) = expect_compound(&case[0]);
    let AstCompoundCommand::Case(command) = compound else {
        panic!("expected case command");
    };
    assert_eq!(
        command.cases[0]
            .terminator_span
            .map(|span| span.slice(input)),
        Some(";;")
    );
}
