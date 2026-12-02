use super::*;

#[test]
fn test_parse_collects_zsh_brace_if_fact_in_bash_mode() {
    let input = "if [[ -n $x ]] {\n  :\n}\n";
    let parsed = Parser::new(input).parse();

    assert_eq!(parsed.syntax_facts.zsh_brace_if_spans.len(), 1);
    assert_eq!(parsed.syntax_facts.zsh_brace_if_spans[0].slice(input), "{");
}

#[test]
fn test_parse_collects_zsh_always_fact_in_posix_mode() {
    let input = "{ :; } always { :; }\n";
    let parsed = Parser::with_dialect(input, ShellDialect::Posix).parse();

    assert_eq!(parsed.syntax_facts.zsh_always_spans.len(), 1);
    assert_eq!(
        parsed.syntax_facts.zsh_always_spans[0].slice(input),
        "always"
    );
}

#[test]
fn test_zsh_and_or_brace_groups_allow_same_line_closing_brace() {
    let input = "true && { echo yes } || { echo no }\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let outer = expect_binary(&script.body[0]);
    assert_eq!(outer.op, BinaryOp::Or);
    let inner = expect_binary(&outer.left);
    assert_eq!(inner.op, BinaryOp::And);

    let (yes_group, yes_redirects) = expect_compound(&inner.right);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body: yes_body, .. }) = yes_group else {
        panic!("expected brace group on right side of &&");
    };
    assert!(yes_redirects.is_empty());
    assert_eq!(expect_simple(&yes_body[0]).name.render(input), "echo");

    let (no_group, no_redirects) = expect_compound(&outer.right);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body: no_body, .. }) = no_group else {
        panic!("expected brace group on right side of ||");
    };
    assert!(no_redirects.is_empty());
    assert_eq!(expect_simple(&no_body[0]).name.render(input), "echo");
}

#[test]
fn test_standalone_right_brace_argument_closes_in_zsh_but_is_literal_in_bash() {
    let source = "rbrace() { echo }; }; rbrace\n";
    assert!(
        Parser::with_dialect(source, ShellDialect::Zsh)
            .parse()
            .is_err()
    );

    let source = "rbrace() { echo }; }; rbrace\n";
    let output = Parser::with_dialect(source, ShellDialect::Bash)
        .parse()
        .unwrap();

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
fn test_parse_zsh_if_with_pattern_capture_rhs() {
    let input = "if [[ \"$buf\" == (#b)(*)(${~pat})* ]]; then\n  print ok\nfi\n";
    parse_zsh_with_options(input, |options| {
        options.extended_glob = OptionValue::On;
    });
}

#[test]
fn test_parse_zsh_if_else_with_inline_anchor_pattern_rhs() {
    let input =
        "if [[ $buffer != (#s)[$'\\t -~']#(#e) ]]; then\n  print ok\nelse\n  print alt\nfi\n";
    parse_zsh_with_options(input, |options| {
        options.extended_glob = OptionValue::On;
    });
}

#[test]
fn test_parse_zsh_remaining_upstream_advanced_command_examples() {
    for input in [
        "cat file.txt | grep pattern | sort | uniq\n",
        "sleep 10 &\n",
        "sleep 10 &!\n",
        "sleep 10 &|\n",
    ] {
        Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap();
    }
}

#[test]
fn test_parse_zsh_ansi_c_string_regex_match_expression_from_upstream() {
    let input = "[[ \"$x\" =~ \"^foo\"$'\\t'\"bar\" ]]\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::Conditional(command) = compound else {
        panic!("expected conditional compound command");
    };
    let ConditionalExpr::Binary(binary) = &command.expression else {
        panic!("expected binary conditional");
    };
    assert_eq!(binary.op, ConditionalBinaryOp::RegexMatch);

    let ConditionalExpr::Regex(word) = binary.right.as_ref() else {
        panic!("expected regex rhs");
    };
    assert_eq!(word.span.slice(input), "\"^foo\"$'\\t'\"bar\"");
}

#[test]
fn test_parse_zsh_if_with_defaulting_subscript_and_or_condition() {
    let input = "if [[ $zsyh_user_options[ignorebraces] == on || ${zsyh_user_options[ignoreclosebraces]:-off} == on ]]; then\n  print ok\nfi\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_job_spec_commands_preserve_percent_arguments() {
    for input in ["fg %1\n", "bg %2\n"] {
        let script = Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap()
            .file;
        let command = expect_simple(&script.body[0]);

        assert_eq!(command.args.len(), 1);
        assert!(command.args[0].span.slice(input).starts_with('%'));
    }
}

#[test]
fn test_parse_zsh_command_substitution_with_comments_containing_apostrophes() {
    let input = "eval $(\n  exec 3>&1 >/dev/null\n  {\n    # won't break the command substitution scanner\n    print ok\n  } always {\n    :\n  }\n)\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_if_with_comment_only_else_clause() {
    let input = "if [[ $this_word != *':start_of_pipeline:'* ]]; then\n  style=unknown-token\nelse\n  # '!' reserved word at start of pipeline; style already set above\nfi\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_if_with_or_brace_condition_then_compact_prompt_helpers() {
    let input = concat!(
        "if zstyle -t ':omz:alpha:lib:git' async-prompt \\\n",
        "  || { is-at-least 5.0.6 && zstyle -T ':omz:alpha:lib:git' async-prompt }; then\n",
        "  function git_prompt_info() {\n",
        "    print -- info\n",
        "  }\n",
        "  function git_prompt_status() {\n",
        "    print -- status\n",
        "  }\n",
        "fi\n",
    );
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let (compound, redirects) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };

    assert!(redirects.is_empty());
    assert_eq!(command.condition.len(), 1);
    let condition = expect_binary(&command.condition[0]);
    assert_eq!(condition.op, BinaryOp::Or);

    let (group, group_redirects) = expect_compound(&condition.right);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = group else {
        panic!("expected brace-group right-hand side");
    };
    assert!(group_redirects.is_empty());
    assert_eq!(body.len(), 1);
    assert_eq!(expect_binary(&body[0]).op, BinaryOp::And);

    assert_eq!(command.then_branch.len(), 2);
    assert!(matches!(
        command.then_branch[0].command,
        AstCommand::Function(_)
    ));
    assert!(matches!(
        command.then_branch[1].command,
        AstCommand::Function(_)
    ));
}

#[test]
fn test_parse_zsh_helper_predicate_with_trailing_or_brace_group() {
    let input = concat!(
        "_rake_does_task_list_need_generating() {\n",
        "  _rake_tasks_missing || _rake_tasks_version_changed || _rakefile_has_changes || { _is_rails_app && _tasks_changed }\n",
        "}\n",
    );
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let function = expect_function(&script.body[0]);
    let (compound, redirects) = expect_compound(function.body.as_ref());
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = compound else {
        panic!("expected brace-group function body");
    };

    assert!(redirects.is_empty());
    assert_eq!(body.len(), 1);

    let outer = expect_binary(&body[0]);
    assert_eq!(outer.op, BinaryOp::Or);
    let (group, group_redirects) = expect_compound(&outer.right);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand {
        body: fallback_body,
        ..
    }) = group
    else {
        panic!("expected trailing brace-group fallback");
    };
    assert!(group_redirects.is_empty());
    assert_eq!(fallback_body.len(), 1);
    assert_eq!(expect_binary(&fallback_body[0]).op, BinaryOp::And);
}

#[test]
fn test_parse_zsh_compact_bind_widgets_helper_before_hook_registration() {
    let input = concat!(
        "if is-at-least 5.9 && _zsh_highlight__function_callable_p add-zle-hook-widget\n",
        "then\n",
        "  _zsh_highlight__zle-line-pre-redraw() {\n",
        "    true && _zsh_highlight \"$@\"\n",
        "  }\n",
        "  _zsh_highlight_bind_widgets(){}\n",
        "  if [[ -o zle ]]; then\n",
        "    add-zle-hook-widget zle-line-pre-redraw _zsh_highlight__zle-line-pre-redraw\n",
        "    add-zle-hook-widget zle-line-finish _zsh_highlight__zle-line-finish\n",
        "  fi\n",
        "else\n",
        "  _zsh_highlight_bind_widgets() {\n",
        "    zmodload zsh/zleparameter 2>/dev/null || {\n",
        "      print -r -- >&2 failed\n",
        "      return 1\n",
        "    }\n",
        "  }\n",
        "fi\n",
    );
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let (compound, redirects) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };

    assert!(redirects.is_empty());
    assert_eq!(command.then_branch.len(), 3);

    let helper = expect_function(&command.then_branch[1]);
    let (helper_compound, helper_redirects) = expect_compound(helper.body.as_ref());
    let AstCompoundCommand::BraceGroup(BraceGroupCommand {
        body: helper_body, ..
    }) = helper_compound
    else {
        panic!("expected compact helper body");
    };
    assert!(helper_redirects.is_empty());
    assert!(helper_body.is_empty());
    assert!(matches!(
        command.then_branch[2].command,
        AstCommand::Compound(AstCompoundCommand::If(_))
    ));
    assert!(command.else_branch.is_some());
}

#[test]
fn test_parse_zsh_top_level_failure_blocks_after_or_lists() {
    let input = concat!(
        "_zsh_highlight_bind_widgets || {\n",
        "  print -r -- >&2 failed-binding\n",
        "  return 1\n",
        "}\n",
        "_zsh_highlight_load_highlighters \"$dir\" || {\n",
        "  print -r -- >&2 failed-loading\n",
        "  return 1\n",
        "}\n",
    );
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    assert_eq!(script.body.len(), 2);
    for stmt in script.body.iter() {
        let command = expect_binary(stmt);
        assert_eq!(command.op, BinaryOp::Or);

        let (group, redirects) = expect_compound(&command.right);
        let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = group else {
            panic!("expected top-level failure brace group");
        };
        assert!(redirects.is_empty());
        assert_eq!(body.len(), 2);
        assert!(matches!(
            body[1].command,
            AstCommand::Builtin(AstBuiltinCommand::Return(_))
        ));
    }
}

#[test]
fn test_parse_zsh_if_compact_brace_bodies_without_space_after_left_brace() {
    let input = "f() { if (($4==0)){c=1;} elif (($4==1)){c=2;} else {c=3;}; echo ok; }\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_if_with_last_argument_slice_and_opt_subscripts() {
    let input = "f() {\n  local -A opts\n  if [[ ${@: -1} == /* ]] && (( ! $+opts[-e] && ! $+opts[-l] )); then\n    [[ -d ${@: -1} ]] && print ${@: -1} && return\n  fi\n}\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_parameter_replacements_with_quoted_backslashes() {
    let input = "f() {\n  local path_field escaped_path_field\n  escaped_path_field=${path_field//'\\'/'\\\\'}\n  escaped_path_field=${escaped_path_field//'`'/'\\`'}\n  escaped_path_field=${escaped_path_field//'('/'\\('}\n  escaped_path_field=${escaped_path_field//')'/'\\)'}\n  escaped_path_field=${escaped_path_field//'['/'\\['}\n  escaped_path_field=${escaped_path_field//']'/'\\]'}\n}\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_zsh_array_assignment_may_open_with_a_glued_double_paren() {
    let input = "trylist=((#a1)\"$file\"(N))\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    let command = expect_simple(&script.body[0]);
    let AssignmentValue::Compound(array) = &command.assignments[0].value else {
        panic!("expected array assignment");
    };
    assert_eq!(array.elements.len(), 1);

    assert!(Parser::new("a=((1))\n").parse().is_err());
}

#[test]
fn test_zsh_close_brace_ending_a_word_closes_the_group() {
    for input in [
        "{ echo a}\n",
        "f() { echo a}\n",
        "{ { echo in; }}\n",
        "{ echo {a,b}}\n",
    ] {
        Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap();
    }

    for input in [
        "f() { echo a}; }\n",
        "echo a}\n",
        "cut -d} -f1\n",
        "echo {a,b}}\n",
        "echo ${x:-a}}\n",
        "echo \"a\"}\n",
        "{ echo hi; }# note\n",
        "{ echo a; }}\n",
        "echo a=b}\n",
        "echo a[1]=b}\n",
        "[[ x == a} ]]\n",
        "[[ -n a} ]]\n",
        "[[ x == ${y}} ]]\n",
    ] {
        assert!(
            Parser::with_dialect(input, ShellDialect::Zsh)
                .parse()
                .is_err(),
            "{input:?}"
        );
    }

    let input = "echo a}b }x a}(N)\nx=1}\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    let command = expect_simple(&script.body[0]);
    assert_eq!(
        command
            .args
            .iter()
            .map(|word| word.span.slice(input))
            .collect::<Vec<_>>(),
        vec!["a}b", "}x", "a}(N)"]
    );
    assert_eq!(
        expect_simple(&script.body[1]).assignments[0]
            .span
            .slice(input),
        "x=1}"
    );
}

#[test]
fn test_zsh_attached_left_brace_in_command_position_opens_brace_group() {
    let input = "false || {echo no; return 1}\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let command = expect_binary(&script.body[0]);
    assert_eq!(command.op, BinaryOp::Or);
    let (group, _) = expect_compound(&command.right);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = group else {
        panic!("expected brace group on right side of ||");
    };
    assert_eq!(body.len(), 2);
    let echo = expect_simple(&body[0]);
    assert_eq!(echo.name.render(input), "echo");
    assert_eq!(echo.args[0].render(input), "no");
    assert!(matches!(
        body[1].command,
        AstCommand::Builtin(AstBuiltinCommand::Return(_))
    ));
}

#[test]
fn test_zsh_attached_left_brace_variants_follow_command_position_rules() {
    for (input, first_command) in [
        ("{echo a}\n", Some("echo")),
        ("{a,b}\n", Some("a,b")),
        ("{echo a};{echo b}\n", Some("echo")),
        ("{}\n", None),
        ("{{echo a} }\n", None),
    ] {
        let script = Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap()
            .file;
        let (group, _) = expect_compound(&script.body[0]);
        let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = group else {
            panic!("expected brace group for {input:?}");
        };
        match first_command {
            Some(name) => assert_eq!(expect_simple(&body[0]).name.render(input), name),
            None => assert!(
                body.is_empty() || matches!(body[0].command, AstCommand::Compound(..)),
                "{input:?}"
            ),
        }
    }

    let input = "echo {a,b}\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    assert_eq!(
        expect_simple(&script.body[0]).args[0].render(input),
        "{a,b}"
    );
}

#[test]
fn test_attached_left_brace_stays_a_word_with_ignore_braces_and_in_bash() {
    let input = "{echo a}\n";
    let output = parse_zsh_with_options(input, |options| {
        options.ignore_braces = OptionValue::On;
    });
    assert!(matches!(output.file.body[0].command, AstCommand::Simple(_)));

    let script = Parser::new(input).parse().unwrap().file;
    assert!(matches!(script.body[0].command, AstCommand::Simple(_)));
}

#[test]
fn test_zsh_nocorrect_stays_a_simple_command_head_like_noglob() {
    let input = "nocorrect noglob ls *\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let command = expect_simple(&script.body[0]);
    assert_eq!(command.name.render(input), "nocorrect");
    assert_eq!(
        command
            .args
            .iter()
            .map(|word| word.render(input))
            .collect::<Vec<_>>(),
        vec!["noglob", "ls", "*"]
    );
}

#[test]
fn test_zsh_alternate_forms_follow_the_manual() {
    for input in [
        "if [[ x ]] echo b; echo after\n",
        "if (( 1 )) echo b\n",
        "if { true } echo b\n",
        "if [[ x ]] { echo b } elif [[ y ]] echo c\n",
        "if [[ x ]] { echo b } elif [[ y ]]; then echo c; fi\n",
        "if true; then echo a; elif [[ y ]] { echo c }\n",
        "for ((i=0;i<2;i++)) echo $i\n",
        "for ((i=0;i<2;i++)); echo $i\n",
        "select x in a b; echo $x\n",
        "select x in a b; { echo $x }\n",
        "select x (a b) echo $x\n",
        "select x; echo $x\n",
        "function f; echo f\n",
        "function f g echo fg; f\n",
        "function f(); echo f\n",
        "while false; { echo b }\n",
    ] {
        Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap();
    }

    for input in [
        "if [[ x ]] echo b; else echo c\n",
        "if [[ x ]] { echo b } else echo c\n",
        "if true echo b\n",
        "if [[ x ]]\n{ echo b }\n",
        "if [[ x ]] { echo b } always { echo c }\n",
        "while [[ -z x ]] { echo b } always { echo c }\n",
        "setopt noshortloops\nif [[ x ]] echo b\n",
        "setopt noshortloops\nif [[ x ]] { echo b }\n",
        "setopt noshortloops\nfor ((i=0;i<1;i++)) echo f\n",
        "setopt noshortloops\nselect x in a; echo s\n",
        "setopt noshortloops\nfunction g echo g\n",
    ] {
        assert!(
            Parser::with_dialect(input, ShellDialect::Zsh)
                .parse()
                .is_err(),
            "{input:?}"
        );
    }

    let input = "if true; then echo a; elif [[ y ]] echo c\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert!(matches!(command.syntax, IfSyntax::Mixed { fi_span: None }));
    assert!(matches!(
        command.branch_syntax.as_slice(),
        [IfBranchSyntax::Then { .. }, IfBranchSyntax::Short]
    ));
    assert_eq!(command.span.slice(input), input.trim_end());
}

#[test]
fn test_zsh_accepts_empty_compound_bodies_that_bash_rejects() {
    for input in [
        "{ }\n",
        "{\n  # only a comment\n}\n",
        "{ ; }\n",
        "if a; then fi\n",
        "if a; then\n  # c\nfi\n",
        "if a; then b; elif c; then fi\n",
        "if a; then b; elif c; then else fi\n",
        "if a; then b; else fi\n",
        "while a; do done\n",
        "until a; do done\n",
        "for x in a b; do done\n",
        "for ((;;)) do done\n",
        "select x in a b; do done\n",
        "f() { }\n",
        "( )\n",
        "( ; )\n",
        "f() ( )\n",
        "if ; then :; fi\n",
        "if then :; fi\n",
        "while do :; done\n",
        "while ; do :; done\n",
        ";\n",
        "; echo a\n",
        "echo a; ; echo b\n",
        "{ ; echo a; }\n",
        "if true; then ; echo a; fi\n",
        "case x in x) ; echo a;; esac\n",
        "( ! )\n",
        "! && echo a\n",
        "if ! then :; fi\n",
    ] {
        let output = Parser::with_dialect(input, ShellDialect::Zsh).parse();
        assert!(
            output.is_ok(),
            "zsh should accept {input:?}: {:?}",
            output.diagnostics
        );
        assert!(
            Parser::with_dialect(input, ShellDialect::Bash)
                .parse()
                .is_err(),
            "bash should reject {input:?}"
        );
    }

    for input in ["! !\n", "echo a | ! cat\n", "( ! & )\n"] {
        assert!(
            Parser::with_dialect(input, ShellDialect::Zsh)
                .parse()
                .is_err(),
            "zsh should reject {input:?}"
        );
    }

    for input in [
        "{ } always { }\n",
        "for x (a b) { }\n",
        "for x (a b) do done\n",
        "repeat 3 do done\n",
        "repeat 3 { }\n",
        "repeat 3; do done\n",
        "if (a) { } elif (b) { } else { }\n",
        "while (a) { }\n",
        "foreach x (a) { }\n",
        "f() ( )\n",
    ] {
        let output = Parser::with_dialect(input, ShellDialect::Zsh).parse();
        assert!(
            output.is_ok(),
            "zsh should accept {input:?}: {:?}",
            output.diagnostics
        );
    }
}

#[test]
fn test_zsh_empty_bodies_produce_empty_sequences() {
    let input = "if a; then fi\n{ }\n( )\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    assert!(command.then_branch.is_empty());

    let (compound, _) = expect_compound(&script.body[1]);
    let AstCompoundCommand::BraceGroup(BraceGroupCommand { body, .. }) = compound else {
        panic!("expected brace group");
    };
    assert!(body.is_empty());

    let (compound, _) = expect_compound(&script.body[2]);
    let AstCompoundCommand::Subshell(SubshellCommand { body, .. }) = compound else {
        panic!("expected empty subshell, not an anonymous function");
    };
    assert!(body.is_empty());
}

#[test]
fn test_zsh_attached_parens_still_start_anonymous_function() {
    let input = "() echo hi\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;
    expect_anonymous_function(&script.body[0]);
}

#[test]
fn test_zsh_triple_paren_opens_subshell_around_arithmetic_command() {
    let input = "if ((( a )) && [[ -n x ]]); then :; fi\n";
    let script = Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap()
        .file;

    let (compound, _) = expect_compound(&script.body[0]);
    let AstCompoundCommand::If(command) = compound else {
        panic!("expected if command");
    };
    let (subshell, _) = expect_compound(&command.condition[0]);
    let AstCompoundCommand::Subshell(SubshellCommand { body, .. }) = subshell else {
        panic!("expected subshell condition");
    };
    let list = expect_binary(&body[0]);
    assert_eq!(list.op, BinaryOp::And);
    let (left, _) = expect_compound(&list.left);
    let AstCompoundCommand::Arithmetic(arithmetic) = left else {
        panic!("expected arithmetic command inside subshell");
    };
    assert_eq!(arithmetic.span.slice(input), "(( a ))");
    let (right, _) = expect_compound(&list.right);
    assert!(matches!(right, AstCompoundCommand::Conditional(_)));
}

#[test]
fn test_zsh_double_paren_is_arithmetic_only_when_first_unbalanced_close_is_doubled() {
    for (input, arithmetic_text) in [
        ("((( a )))\n", "((( a )))"),
        ("((((1))))\n", "((((1))))"),
        ("((( a ) + 1 ))\n", "((( a ) + 1 ))"),
        ("((echo a))\n", "((echo a))"),
    ] {
        let script = Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap()
            .file;
        let (compound, _) = expect_compound(&script.body[0]);
        let AstCompoundCommand::Arithmetic(command) = compound else {
            panic!("expected arithmetic command for {input:?}");
        };
        assert_eq!(command.span.slice(input), arithmetic_text);
    }

    for input in [
        "( ((a)) )\n",
        "(((a)) )\n",
        "((echo hi) )\n",
        "((echo a); (echo b))\n",
        "((1);(2))\n",
    ] {
        let script = Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap()
            .file;
        let (compound, _) = expect_compound(&script.body[0]);
        assert!(
            matches!(compound, AstCompoundCommand::Subshell(_)),
            "expected subshell for {input:?}"
        );
    }
}
