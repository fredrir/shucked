use super::*;

#[test]
fn test_parse_simple_command() {
    let input = "echo hello";
    let parser = Parser::new(input);
    let parsed = parser.parse().unwrap();
    assert_eq!(parsed.status, ParseStatus::Clean);
    assert!(parsed.diagnostics.is_empty());
    assert!(parsed.terminal_error.is_none());
    let script = parsed.file;

    assert_eq!(script.body.len(), 1);

    if let AstCommand::Simple(cmd) = &script.body[0].command {
        assert_eq!(cmd.name.render(input), "echo");
        assert_eq!(cmd.args.len(), 1);
        assert_eq!(cmd.args[0].render(input), "hello");
    } else {
        panic!("expected simple command");
    }
}

#[test]
fn test_parse_break_as_typed_builtin() {
    let input = "break 2";
    let parser = Parser::new(input);
    let script = parser.parse().unwrap().file;

    let AstCommand::Builtin(AstBuiltinCommand::Break(command)) = &script.body[0].command else {
        panic!("expected break builtin");
    };

    assert_eq!(command.depth.as_ref().unwrap().render(input), "2");
    assert!(command.extra_args.is_empty());
}

#[test]
fn test_parse_continue_preserves_extra_args() {
    let input = "continue 1 extra";
    let parser = Parser::new(input);
    let script = parser.parse().unwrap().file;

    let AstCommand::Builtin(AstBuiltinCommand::Continue(command)) = &script.body[0].command else {
        panic!("expected continue builtin");
    };

    assert_eq!(command.depth.as_ref().unwrap().render(input), "1");
    assert_eq!(command.extra_args.len(), 1);
    assert_eq!(command.extra_args[0].render(input), "extra");
}

#[test]
fn test_parse_exit_as_typed_builtin() {
    let input = "exit 1";
    let parser = Parser::new(input);
    let script = parser.parse().unwrap().file;

    let AstCommand::Builtin(AstBuiltinCommand::Exit(command)) = &script.body[0].command else {
        panic!("expected exit builtin");
    };

    assert_eq!(command.code.as_ref().unwrap().render(input), "1");
    assert!(command.extra_args.is_empty());
}

#[test]
fn test_parse_multiple_args() {
    let input = "echo hello world";
    let parser = Parser::new(input);
    let script = parser.parse().unwrap().file;

    if let AstCommand::Simple(cmd) = &script.body[0].command {
        assert_eq!(cmd.name.render(input), "echo");
        assert_eq!(cmd.args.len(), 2);
        assert_eq!(cmd.args[0].render(input), "hello");
        assert_eq!(cmd.args[1].render(input), "world");
    } else {
        panic!("expected simple command");
    }
}

#[test]
fn test_simple_command_treats_conditional_brackets_as_arguments_after_name() {
    let cases = [
        (
            "eval ! [[ \"$env_var\" =~ ^[[:digit:]]+$ ]]",
            vec!["eval", "!", "[[", "$env_var", "=~", "^[[:digit:]]+$", "]]"],
        ),
        ("\"eval\" [[ 1 ]]", vec!["eval", "[[", "1", "]]"]),
        ("${cmd} [[ 1 ]]", vec!["${cmd}", "[[", "1", "]]"]),
        (
            "$dbracket foo == foo ]]",
            vec!["$dbracket", "foo", "==", "foo", "]]"],
        ),
    ];

    for (input, expected_words) in cases {
        let parsed = Parser::new(input).parse().unwrap();

        assert_eq!(parsed.status, ParseStatus::Clean, "{input}");
        assert_eq!(parsed.file.body.len(), 1, "{input}");
        let AstCommand::Simple(command) = &parsed.file.body[0].command else {
            panic!("expected simple command for {input}");
        };

        let words = std::iter::once(&command.name)
            .chain(command.args.iter())
            .map(|arg| arg.render(input))
            .collect::<Vec<_>>();

        assert_eq!(words, expected_words, "{input}");
    }
}

#[test]
fn test_runtime_constructed_conditional_open_keeps_close_as_argument() {
    let input = "dbracket=[[\n$dbracket foo == foo ]]";
    let parsed = Parser::new(input).parse().unwrap();

    assert_eq!(parsed.status, ParseStatus::Clean);
    assert_eq!(parsed.file.body.len(), 2);
    let AstCommand::Simple(command) = &parsed.file.body[1].command else {
        panic!("expected simple command");
    };

    assert_eq!(command.name.render(input), "$dbracket");
    assert_eq!(
        command
            .args
            .iter()
            .map(|arg| arg.render(input))
            .collect::<Vec<_>>(),
        vec!["foo", "==", "foo", "]]"]
    );
}

#[test]
fn test_simple_command_treats_conditional_open_as_name_after_prefixes() {
    let cases = [
        ("VAR=1 [[ 1 ]]", "[[", vec!["1", "]]"], 1, 0),
        (">out [[ 1 ]]", "[[", vec!["1", "]]"], 0, 1),
        ("VAR=1 ]]", "]]", Vec::new(), 1, 0),
        (">out ]]", "]]", Vec::new(), 0, 1),
    ];

    for (input, expected_name, expected_args, expected_assignments, expected_redirects) in cases {
        let parsed = Parser::new(input).parse().unwrap();

        assert_eq!(parsed.status, ParseStatus::Clean, "{input}");
        assert_eq!(parsed.file.body.len(), 1, "{input}");
        let stmt = &parsed.file.body[0];
        let AstCommand::Simple(command) = &stmt.command else {
            panic!("expected simple command for {input}");
        };

        assert_eq!(command.assignments.len(), expected_assignments, "{input}");
        assert_eq!(stmt.redirects.len(), expected_redirects, "{input}");
        assert_eq!(command.name.render(input), expected_name, "{input}");
        assert_eq!(
            command
                .args
                .iter()
                .map(|arg| arg.render(input))
                .collect::<Vec<_>>(),
            expected_args,
            "{input}"
        );
    }
}

#[test]
fn test_simple_command_allows_nft_brace_literals_inside_and_block() {
    let input = "\
start_nftables() {
    [ \"$tun_statu\" = true ] && {
        nft add chain inet fw4 forward { type filter hook forward priority filter \\; } 2>/dev/null
        nft add chain inet fw4 input { type filter hook input priority filter \\; } 2>/dev/null
    }
}
";
    let parsed = Parser::new(input).parse().unwrap();

    assert_eq!(parsed.file.body.len(), 1);
    let function = expect_function(&parsed.file.body[0]);
    assert!(matches!(function.body.command, AstCommand::Compound(..)));
}

#[test]
fn test_parse_nft_literal_braces_inside_nested_and_groups() {
    let input = r#"
start_nftables() {
    [ "$redir_mod" = "Tproxy" ] && (modprobe nft_tproxy >/dev/null 2>&1 || lsmod 2>/dev/null | grep -q nft_tproxy) && {
        [ "$local_proxy" = true ] && {
            nft add chain inet shellcrash mark_out { type filter hook prerouting priority -100 \; }
        }
    }
    [ "$tun_statu" = true ] && {
        [ "$lan_proxy" = true ] && {
            nft list chain inet fw4 forward >/dev/null 2>&1 || nft add chain inet fw4 forward { type filter hook forward priority filter \; } 2>/dev/null
            nft list chain inet fw4 input >/dev/null 2>&1 || nft add chain inet fw4 input { type filter hook input priority filter \; } 2>/dev/null
        }
        [ "$local_proxy" = true ] && start_nft_route output output route -150
    }
}
"#;
    let parsed = Parser::with_dialect(input, ShellDialect::Bash).parse();
    assert_eq!(
        parsed.status,
        ParseStatus::Clean,
        "{}",
        parsed.strict_error()
    );
}

#[test]
fn test_brace_group_command_can_use_right_brace_as_literal_argument() {
    let source = "rbrace() { echo }; }; rbrace\n";
    let output = Parser::new(source).parse().unwrap();

    let function = expect_function(&output.file.body[0]);
    let (compound, redirects) = expect_compound(function.body.as_ref());
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = compound else {
        panic!("expected brace-group function body");
    };

    assert!(redirects.is_empty());
    assert_eq!(body.len(), 1);
    let command = expect_simple(&body[0]);
    assert_eq!(command.name.render(source), "echo");
    assert_eq!(command.args.len(), 1);
    assert_eq!(command.args[0].render(source), "}");
}

#[test]
fn test_parse_coproc_with_non_plain_name_candidate_defaults_to_coproc_name() {
    let source = "coproc 'roc' cat\n";
    let output = Parser::new(source).parse().unwrap().file;

    let (compound, _) = expect_compound(&output.body[0]);
    let AstCompoundCommand::Coproc(command) = compound else {
        panic!("expected coproc command");
    };

    assert_eq!(command.name.as_str(), "COPROC");
    let simple = expect_simple(command.body.as_ref());
    assert_eq!(simple.name.render_syntax(source), "'roc'");
    assert_eq!(simple.args[0].render(source), "cat");
}

#[test]
fn test_word_syntax_keeps_blanks_between_word_parts() {
    let source = "echo !($a && $b) !(x || ${y})\n";
    let output = Parser::new(source).parse().unwrap().file;

    let simple = expect_simple(&output.body[0]);
    assert_eq!(simple.args[0].render_syntax(source), "!($a && $b)");
    assert_eq!(simple.args[1].render_syntax(source), "!(x || ${y})");
}

fn arithmetic_arg_slices<'a>(command: &AstSimpleCommand, input: &'a str) -> Vec<(usize, &'a str)> {
    command
        .arithmetic_args
        .iter()
        .map(|argument| (argument.arg_index, argument.expression.span.slice(input)))
        .collect()
}

#[test]
fn test_parse_let_operands_as_arithmetic() {
    let input = r#"let "y = c5 + 1" 'z += y' a=c5 b=a+1"#;
    for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
        let script = Parser::with_dialect(input, dialect).parse().unwrap().file;
        let command = expect_simple(&script.body[0]);

        assert_eq!(command.args.len(), 4);
        assert_eq!(
            arithmetic_arg_slices(command, input),
            vec![(0, "y = c5 + 1"), (1, "z += y"), (2, "a=c5"), (3, "b=a+1")]
        );
        let ArithmeticExpr::Assignment { target, value, .. } =
            &command.arithmetic_args[0].expression.kind
        else {
            panic!("expected arithmetic assignment");
        };
        assert!(matches!(target, ArithmeticLvalue::Variable(name) if name == "y"));
        let ArithmeticExpr::Binary { left, .. } = &value.kind else {
            panic!("expected binary value");
        };
        expect_variable(left, "c5");
    }
}

#[test]
fn test_parse_zsh_let_operand_hash_name() {
    let input = r#"let "y = #c1""#;
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    let command = expect_simple(&script.body[0]);
    let ArithmeticExpr::Assignment { value, .. } = &command.arithmetic_args[0].expression.kind
    else {
        panic!("expected arithmetic assignment");
    };
    expect_zsh_char_code(value, input, "c1");
}

#[test]
fn test_parse_let_skips_operands_that_are_not_arithmetic() {
    let input = "let -- y=1 \"\" y=1+\necho z=1\n";
    let script = Parser::new(input).parse().unwrap().file;

    assert_eq!(
        arithmetic_arg_slices(expect_simple(&script.body[0]), input),
        vec![(1, "y=1")]
    );
    assert!(expect_simple(&script.body[1]).arithmetic_args.is_empty());
}

#[test]
fn test_braces_glued_to_words_are_word_text_in_bash() {
    for (input, args) in [
        ("echo a}\n", vec!["a}"]),
        ("echo a}b }x }}\n", vec!["a}b", "}x", "}}"]),
        ("cut -d} -f1\n", vec!["-d}", "-f1"]),
        ("echo {a,b}} x{ {}\n", vec!["{a,b}}", "x{", "{}"]),
        ("echo {-s,--long}'[help]'\n", vec!["{-s,--long}'[help]'"]),
        ("echo }\n", vec!["}"]),
    ] {
        let script = Parser::new(input).parse().unwrap().file;
        let command = expect_simple(&script.body[0]);
        assert_eq!(
            command
                .args
                .iter()
                .map(|word| word.span.slice(input))
                .collect::<Vec<_>>(),
            args,
            "{input:?}"
        );
    }
}

#[test]
fn test_unmatched_left_brace_ends_at_word_boundaries() {
    for input in [
        "echo {a; echo b\n",
        "echo {{a,b}\necho b\n",
        "echo {a{b,c}\necho b\n",
    ] {
        for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
            let script = Parser::with_dialect(input, dialect).parse().unwrap().file;
            assert_eq!(script.body.len(), 2, "{input:?} {dialect:?}");
            assert_eq!(
                expect_simple(&script.body[1]).name.render(input),
                "echo",
                "{input:?} {dialect:?}"
            );
        }
    }
}

#[test]
fn test_glued_close_brace_does_not_close_bash_groups() {
    let input = "f() { echo a}; }\n";
    let script = Parser::new(input).parse().unwrap().file;
    let function = expect_function(&script.body[0]);
    let (compound, _) = expect_compound(function.body.as_ref());
    let AstCompoundCommand::BraceGroup(body) = compound else {
        panic!("expected brace-group function body");
    };
    assert_eq!(expect_simple(&body.body[0]).args[0].span.slice(input), "a}");

    for input in [
        "{ echo a}\n",
        "{ echo hi; }x\n",
        "{ echo hi; }# note\n",
        "{ { echo in; }}\n",
        "{ x=1 }\n",
        "{ >/dev/null }\n",
    ] {
        assert!(Parser::new(input).parse().is_err(), "{input:?}");
    }
}
