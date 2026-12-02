use super::*;

#[test]
fn test_unterminated_single_quote_rejected() {
    let parser = Parser::new("echo 'unterminated");
    assert!(
        parser.parse().is_err(),
        "unterminated single quote should be rejected"
    );
}

#[test]
fn test_unterminated_double_quote_rejected() {
    let parser = Parser::new("echo \"unterminated");
    assert!(
        parser.parse().is_err(),
        "unterminated double quote should be rejected"
    );
}

#[test]
fn test_unterminated_double_quote_reports_segment_start() {
    let source = r#"_FFS_TX="${_FFS_TX:-$(cat "${_donation_tx_file"} || { echo BAD; exit 1;}"#;
    let input = format!("{}{source}", "\n".repeat(26));
    let parsed = Parser::new(&input).parse();
    let diagnostic = parsed.diagnostics.first().unwrap();

    assert_eq!(diagnostic.span.start.line(), 27);
    assert_eq!(diagnostic.span.start.column(), 9);
    assert_eq!(diagnostic.span.start.offset(), input.find('"').unwrap());

    let Error::Parse { line, column, .. } = parsed.strict_error();
    assert_eq!((line, column), (27, 9));
}

#[test]
fn test_unterminated_multiline_quotes_report_their_opening_tokens() {
    let cases = [
        ("prefix=ok\"first line\nsecond line", 10),
        ("prefix=ok'first line\nsecond line", 10),
    ];

    for (input, expected_column) in cases {
        let parsed = Parser::new(input).parse();
        let diagnostic = parsed.diagnostics.first().unwrap();

        assert_eq!(diagnostic.span.start.line(), 1, "{input:?}");
        assert_eq!(diagnostic.span.start.column(), expected_column, "{input:?}");
    }
}

#[test]
fn test_parse_long_suffix_trim_operator_inside_double_quotes() {
    let input = "echo \"${1%%.*}\" \"${package_url%%#*}\"\n";
    let script = Parser::new(input).parse().unwrap().file;

    let AstCommand::Simple(command) = &script.body[0].command else {
        panic!("expected simple command");
    };

    for word in &command.args {
        let WordPart::DoubleQuoted { parts, .. } = &word.parts[0].kind else {
            panic!("expected double-quoted word");
        };
        let parameter = match &parts[0].kind {
            WordPart::Parameter(parameter) => parameter,
            _ => panic!("expected parameter expansion"),
        };
        let BourneParameterExpansion::Operation { operator, .. } =
            parameter.bourne().expect("expected Bourne syntax")
        else {
            panic!("expected parameter operation");
        };
        assert!(matches!(
            operator.as_ref(),
            ParameterOp::RemoveSuffixLong { .. }
        ));
    }
}

#[test]
fn test_process_substitution_spans_are_absolute() {
    let script = Parser::new("cat <(\n  printf '%s\\n' $x\n)\n")
        .parse()
        .unwrap()
        .file;

    let AstCommand::Simple(command) = &script.body[0].command else {
        panic!("expected simple command");
    };
    let WordPart::ProcessSubstitution {
        body: commands,
        is_input,
    } = &command.args[0].parts[0].kind
    else {
        panic!("expected process substitution");
    };
    assert!(*is_input);

    let inner = expect_simple(&commands[0]);
    assert_eq!(inner.name.span.start.line(), 2);
    assert_eq!(inner.name.span.start.column(), 3);
    assert_eq!(inner.args[1].span.start.column(), 17);
}

#[test]
fn test_comment_ranges_simple() {
    let source = "# head\necho hi # inline\n# tail\n";
    let output = Parser::new(source).parse().unwrap();
    assert_eq!(collect_file_comments(&output.file).len(), 3);
    assert_comment_ranges_valid(source, &output);
}

#[test]
fn test_comment_ranges_with_unicode() {
    let source = "# café résumé\necho ok\n# 你好世界\n";
    let output = Parser::new(source).parse().unwrap();
    assert_eq!(collect_file_comments(&output.file).len(), 2);
    assert_comment_ranges_valid(source, &output);
}

#[test]
fn test_hash_after_closing_command_paren_starts_comment() {
    let source = "\
( echo hi )# c1
x=1; (( x ))# c2
f()# c3
{ echo fn; }
true && ( echo and )# c4
for ((i = 0; i < 1; i++))# c5
do echo for; done
cat <<E; ( echo tail )# c6
body
E
case a in a)# c7
echo arm;; esac
echo $(echo a)#w1 \"q\"#w2 <(true)#w3
";
    for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
        let output = Parser::with_dialect(source, dialect).parse().unwrap();
        let mut comments = collect_file_comments(&output.file)
            .iter()
            .map(|comment| {
                &source[usize::from(comment.range.start())..usize::from(comment.range.end())]
            })
            .collect::<Vec<_>>();
        comments.sort_unstable();

        assert_eq!(
            comments,
            ["# c1", "# c2", "# c3", "# c4", "# c5", "# c6", "# c7"],
            "dialect: {dialect:?}"
        );
        assert_eq!(output.file.body.len(), 10, "dialect: {dialect:?}");
        assert_comment_ranges_valid(source, &output);
    }
}

#[test]
fn test_zsh_hash_after_glob_group_stays_pattern_text() {
    let source = "\
[[ ab = (a|b)# ]] && print c1
case ab in
  (a|b)#) print c2;;
  x) ;; (y|z)##) print c3;;
esac
recipe=( (../)#main.aap(N[-1]) )# real
";
    let output = Parser::with_dialect(source, ShellDialect::Zsh)
        .parse()
        .unwrap();
    let comments = collect_file_comments(&output.file)
        .iter()
        .map(|comment| {
            &source[usize::from(comment.range.start())..usize::from(comment.range.end())]
        })
        .collect::<Vec<_>>();

    assert_eq!(comments, ["# real"]);
    assert_eq!(output.file.body.len(), 3);
    assert_eq!(
        expect_simple(&expect_binary(&output.file.body[0]).right).args[0].render(source),
        "c1"
    );
}

#[test]
fn test_hash_after_opening_command_paren_starts_comment() {
    let source = "\
(# c1
echo sub)
a=(# c2
1 2)
cat <(# c3
echo in)
";
    for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
        let output = Parser::with_dialect(source, dialect).parse().unwrap();
        assert_eq!(output.file.body.len(), 3, "dialect: {dialect:?}");

        let (compound, _) = expect_compound(&output.file.body[0]);
        let AstCompoundCommand::Subshell(subshell) = compound else {
            panic!("expected subshell, dialect: {dialect:?}");
        };
        assert_eq!(subshell.body.len(), 1, "dialect: {dialect:?}");
        let comment = subshell.body.leading_comments[0].range;
        assert_eq!(
            &source[usize::from(comment.start())..usize::from(comment.end())],
            "# c1",
            "dialect: {dialect:?}"
        );

        let assignment = &expect_simple(&output.file.body[1]).assignments[0];
        let AssignmentValue::Compound(array) = &assignment.value else {
            panic!("expected array assignment, dialect: {dialect:?}");
        };
        assert_eq!(array.elements.len(), 2, "dialect: {dialect:?}");

        let cat = expect_simple(&output.file.body[2]);
        let WordPart::ProcessSubstitution { body, .. } = &cat.args[0].parts[0].kind else {
            panic!("expected process substitution, dialect: {dialect:?}");
        };
        assert_eq!(body.len(), 1, "dialect: {dialect:?}");
        assert_eq!(
            expect_simple(&body[0]).name.render(source),
            "echo",
            "dialect: {dialect:?}"
        );
    }
}

#[test]
fn test_hash_after_opening_paren_is_glob_flag_only_in_zsh_patterns() {
    let source = "case abc in (#i)ABC) print ci;; esac\nprint (#i)x y\n";
    let output = parse_zsh_with_options(source, |options| {
        options.extended_glob = OptionValue::On;
    });
    assert!(collect_file_comments(&output.file).is_empty());
    assert_eq!(output.file.body.len(), 2);

    let bash = Parser::with_dialect("(#i)x\necho after\n", ShellDialect::Bash).parse();
    assert!(
        bash.is_err(),
        "bash reads `#i)x` as a comment inside an open subshell"
    );
}

#[test]
fn test_zsh_comment_after_closed_double_paren_case_pattern() {
    let source = "\
case $x in
  ((:|)norm) # restore
    y ;;
esac
x=1; (( y = #x )) # real
";
    let output = Parser::with_dialect(source, ShellDialect::Zsh)
        .parse()
        .unwrap();
    let mut comments = collect_file_comments(&output.file)
        .iter()
        .map(|comment| {
            &source[usize::from(comment.range.start())..usize::from(comment.range.end())]
        })
        .collect::<Vec<_>>();
    comments.sort_unstable();

    assert_eq!(comments, ["# real", "# restore"]);
}

#[test]
fn test_if_condition_semicolon_probe_does_not_duplicate_comments() {
    let source = "\
if foo; # keep this once
bar; then
  baz
fi
";
    let output = Parser::new(source).parse().unwrap();
    let comments = collect_file_comments(&output.file);
    let texts: Vec<&str> = comments
        .iter()
        .map(|comment| {
            let start = usize::from(comment.range.start());
            let end = usize::from(comment.range.end());
            &source[start..end]
        })
        .collect();

    assert_eq!(texts, vec!["# keep this once"]);

    let (compound, _) = expect_compound(&output.file.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert_eq!(command.condition.len(), 2);
}

#[test]
fn test_for_loop_preserves_single_target_and_in_do_done_syntax() {
    let source = "for item in a b; do echo \"$item\"; done\n";
    let output = Parser::new(source).parse().unwrap();
    let (compound, redirects) = expect_compound(&output.file.body[0]);
    let AstCompoundCommand::For(command) = compound else {
        panic!("expected for loop");
    };

    assert!(redirects.is_empty());
    assert_eq!(
        command
            .targets
            .iter()
            .map(|target| target.name.as_deref().expect("expected normalized target"))
            .collect::<Vec<_>>(),
        vec!["item"]
    );
    assert_eq!(command.targets[0].word.render(source), "item");
    assert_eq!(command.targets[0].span.slice(source), "item");
    assert_eq!(
        command
            .words
            .as_ref()
            .expect("expected explicit word list")
            .iter()
            .map(|word| word.span.slice(source))
            .collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    match command.syntax {
        ForSyntax::InDoDone {
            in_span: Some(in_span),
            do_span,
            done_span,
        } => {
            assert_eq!(in_span.slice(source), "in");
            assert_eq!(do_span.slice(source), "do");
            assert_eq!(done_span.slice(source), "done");
        }
        other => panic!("expected in/do/done syntax, got {other:?}"),
    }
}

#[test]
fn test_for_loop_preserves_non_identifier_target_surface() {
    for source in [
        "for - in a b c; do echo hi; done\n",
        "for i.j in a b c; do echo hi; done\n",
    ] {
        let output = Parser::new(source).parse().unwrap();
        let (compound, redirects) = expect_compound(&output.file.body[0]);
        let AstCompoundCommand::For(command) = compound else {
            panic!("expected for loop");
        };

        assert!(redirects.is_empty());
        assert_eq!(command.targets.len(), 1);
        assert_eq!(
            command.targets[0].span.slice(source),
            command.targets[0].word.render(source)
        );
        assert!(command.targets[0].name.is_none());
    }
}

#[test]
fn test_parse_case_arm_with_fd_clobber_redirect() {
    let source = "case $# in\n  0) shellspec_yield 2>|\"$SHELLSPEC_LEAK_FILE\" ;;\n  *) shellspec_yield \"$@\" 2>|\"$SHELLSPEC_LEAK_FILE\" ;;\nesac\n";
    Parser::new(source).parse().unwrap();
}
