use super::*;

#[test]
fn test_unexpected_top_level_token_errors_in_strict_mode() {
    let parsed = Parser::new("echo ok\n)\necho later\n").parse();
    assert_eq!(parsed.status, ParseStatus::Fatal);
    assert!(parsed.terminal_error.is_some());
    let error = parsed.unwrap_err();

    let Error::Parse {
        message,
        line,
        column,
    } = error;
    assert_eq!(message, "expected command");
    assert_eq!(line, 2);
    assert_eq!(column, 1);
}

#[test]
fn test_parse_recovered_skips_invalid_command_and_continues() {
    let input = "echo one\ncat >\necho two\n";
    let recovered = Parser::new(input).parse();

    assert_eq!(recovered.status, ParseStatus::Fatal);
    assert_eq!(recovered.file.body.len(), 2);
    assert_eq!(recovered.diagnostics.len(), 1);
    assert_eq!(recovered.diagnostics[0].message, "expected word");
    assert_eq!(recovered.diagnostics[0].span.start.line(), 2);

    let first = expect_simple(&recovered.file.body[0]);
    assert_eq!(first.name.render(input), "echo");
    assert_eq!(first.args[0].render(input), "one");

    let second = expect_simple(&recovered.file.body[1]);
    assert_eq!(second.name.render(input), "echo");
    assert_eq!(second.args[0].render(input), "two");
}

#[test]
fn test_parse_reports_eof_only_missing_fi_as_recovered() {
    let input = "if true; then\n  :\n";
    let parsed = Parser::new(input).parse();

    assert_eq!(parsed.status, ParseStatus::Recovered);
    assert!(parsed.terminal_error.is_none());
    assert_eq!(parsed.diagnostics.len(), 1);
    assert_eq!(parsed.diagnostics[0].message, "expected 'fi'");
}

#[test]
fn test_empty_if_then_rejected() {
    let parser = Parser::new("if true; then\nfi");
    assert!(
        parser.parse().is_err(),
        "empty then clause should be rejected"
    );
}

#[test]
fn test_bash_bang_negates_an_empty_pipeline_only_before_a_list_terminator() {
    for input in [
        "!\n",
        "! ;\n",
        "echo a; ! &\n",
        "{ ! ; }\n",
        "if !; then :; fi\n",
        "time !\n",
    ] {
        Parser::new(input).parse().unwrap();
    }
    let script = Parser::new("!\n").parse().unwrap().file;
    assert!(script.body[0].negated);

    for input in [
        "! && echo a\n",
        "( ! )\n",
        "case x in x) ! ;; esac\n",
        "echo a | !\n",
        "echo a | ! cat\n",
    ] {
        assert!(Parser::new(input).parse().is_err(), "{input:?}");
    }
}

#[test]
fn test_bash_word_before_paren_starts_a_function_definition() {
    for input in [
        "f(x) { :; }\n",
        "f (x) { :; }\n",
        "echo (x)\n",
        "my-func(x) { :; }\n",
        "a[1](y)\n",
    ] {
        let output = Parser::new(input).parse();
        assert!(output.is_err(), "{input:?}");
        assert_eq!(
            output.diagnostics[0].message, "expected ')' in function definition",
            "{input:?}"
        );
    }

    for input in [
        "a[1]() { :; }\n",
        "a[(1+2)*3]=9\n",
        "a[()]=1\n",
        "if true; then (echo a); fi\n",
    ] {
        Parser::new(input).parse().unwrap();
    }
}

#[test]
fn test_empty_else_rejected() {
    let parser = Parser::new("if false; then echo yes; else\nfi");
    assert!(
        parser.parse().is_err(),
        "empty else clause should be rejected"
    );
}

#[test]
fn test_parse_zsh_array_slice_assignment_to_empty_array() {
    let input = "if true; then\n  tokens[1,e]=()\nelse\n  tokens[1,e]=()\nfi\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_split_indexed_assignment_to_empty_array() {
    let input = "tokens[1,e]=()\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_parse_zsh_if_with_empty_then_before_elif() {
    let input = "if false; then\nelif [[ $arg = $'\\x7d' ]]; then\n  print ok\nfi\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_errors_inside_command_substitutions_surface_on_the_outer_parse() {
    let input = "echo ok\necho $(if)\necho after\n";
    let output = Parser::new(input).parse();
    assert_eq!(output.status, ParseStatus::Recovered);
    assert_eq!(
        output.file.body.len(),
        3,
        "the rest of the file stays parsed"
    );
    assert_eq!(output.diagnostics[0].span.start.line(), 2);
    assert!(output.diagnostics[0].span.start.column() >= 8);

    for input in [
        "echo ${x:-$(if)}\n",
        "echo $(( $(if) ))\n",
        "x=(\"$(if)\")\n",
        "cat <(if)\n",
    ] {
        for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
            assert!(
                Parser::with_dialect(input, dialect).parse().is_err(),
                "{input:?} {dialect:?}"
            );
        }
    }

    let input = "echo `if`\necho \"`echo }`\"\n";
    Parser::new(input).parse().unwrap();
    assert!(
        Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .is_err()
    );

    for input in [
        "echo $(echo ok)\n",
        "echo ${x/<(echo })/foo}\n",
        "a=($(printf %s `echo ok`; printf %s 1,2))\n",
    ] {
        Parser::new(input).parse().unwrap();
    }
    let input = "files=( ${files:#.<->(.*|)} )\n";
    Parser::with_dialect(input, ShellDialect::Zsh)
        .parse()
        .unwrap();
}

#[test]
fn test_zsh_array_element_cannot_end_in_a_stray_close_brace() {
    for input in ["x=(a} b)\n", "x=(a b})\n"] {
        assert!(
            Parser::with_dialect(input, ShellDialect::Zsh)
                .parse()
                .is_err(),
            "{input:?}"
        );
    }
    for input in [
        "x=(a}b c)\n",
        "x=(${y:- a} $(echo a b) {a,b})\n",
        "x=('a}' b)\n",
        "args=(${args:#*)--*\\[*})\n",
    ] {
        Parser::with_dialect(input, ShellDialect::Zsh)
            .parse()
            .unwrap();
    }
}
