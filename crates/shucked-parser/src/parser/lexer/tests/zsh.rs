use super::*;

#[test]
fn test_zsh_inline_glob_control_after_left_paren_is_not_comment() {
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile("if [[ \"$buf\" == (#b)(*)(${~pat})* ]]; then\n", &profile);

    let mut saw_comment = false;
    while let Some(token) = lexer.next_lexed_token_with_comments() {
        if token.kind == TokenKind::Comment {
            saw_comment = true;
            break;
        }
    }

    assert!(
        !saw_comment,
        "zsh inline glob controls inside [[ ]] should not lex as comments"
    );
}

#[test]
fn test_zsh_clobber_redirect_operators_lex_as_single_tokens() {
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    for (source, kind, fd) in [
        (">! f", TokenKind::Clobber, None),
        (">>! f", TokenKind::RedirectAppend, None),
        (">>| f", TokenKind::RedirectAppend, None),
        ("2>>| f", TokenKind::RedirectFdAppend, Some(2)),
        ("&>! f", TokenKind::RedirectBoth, None),
        (">&| f", TokenKind::RedirectBoth, None),
        ("&>>! f", TokenKind::RedirectBothAppend, None),
        (">>& f", TokenKind::RedirectBothAppend, None),
        (">>&| f", TokenKind::RedirectBothAppend, None),
        ("2>! f", TokenKind::Clobber, Some(2)),
        ("2>&! f", TokenKind::RedirectBoth, Some(2)),
        ("2&>>| f", TokenKind::RedirectBothAppend, Some(2)),
        ("3>>&! f", TokenKind::RedirectBothAppend, Some(3)),
    ] {
        let mut lexer = Lexer::with_profile(source, &profile);
        let token = lexer.next_lexed_token().unwrap();
        assert_eq!(token.kind, kind, "{source}");
        assert_eq!(token.fd_value(), fd, "{source}");
        assert_next_token(&mut lexer, TokenKind::Word, Some("f"));
        assert!(lexer.next_lexed_token().is_none(), "{source}");
    }

    let mut bash_lexer = Lexer::new(">! f");
    assert_next_token(&mut bash_lexer, TokenKind::RedirectOut, None);
    assert_next_token(&mut bash_lexer, TokenKind::Word, Some("!"));
}

#[test]
fn test_zsh_numeric_range_lexes_inside_words() {
    let source = "<-># a<1-2>b 2<3-> <1>\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    assert_next_token_with_comments(&mut lexer, TokenKind::Word, Some("<->#"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("a<1-2>b"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("2<3->"));
    assert_next_token(&mut lexer, TokenKind::RedirectIn, None);
    assert_next_token(&mut lexer, TokenKind::RedirectFd, None);

    let mut bash_lexer = Lexer::new("a<1-2>b");
    assert_next_token(&mut bash_lexer, TokenKind::Word, Some("a"));
    assert_next_token(&mut bash_lexer, TokenKind::RedirectIn, None);
}

#[test]
fn test_zsh_numeric_range_keeps_following_glob_group_in_word() {
    let source = "<->('%'|) <->(a|b) <1-5>(#c2) x<->(N) <-> >(cat)\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    for word in ["<->('%'|)", "<->(a|b)", "<1-5>(#c2)", "x<->(N)", "<->"] {
        let token = lexer.next_lexed_token().unwrap();
        assert_eq!(token.kind, TokenKind::Word, "{word}");
        assert_eq!(token.span.slice(source), word);
    }
    assert_next_token(&mut lexer, TokenKind::ProcessSubOut, None);

    let mut bash_lexer = Lexer::new("cat <file >(cat)\n");
    assert_next_token(&mut bash_lexer, TokenKind::Word, Some("cat"));
    assert_next_token(&mut bash_lexer, TokenKind::RedirectIn, None);
    assert_next_token(&mut bash_lexer, TokenKind::Word, Some("file"));
    assert_next_token(&mut bash_lexer, TokenKind::ProcessSubOut, None);
}

#[test]
fn test_assoc_compound_assignment() {
    // declare -A m=([foo]="bar" [baz]="qux") should keep the compound
    // assignment as a single Word token
    let mut lexer = Lexer::new(r#"m=([foo]="bar" [baz]="qux")"#);
    assert_next_token(
        &mut lexer,
        TokenKind::Word,
        Some(r#"m=([foo]="bar" [baz]="qux")"#),
    );
    assert!(lexer.next_lexed_token().is_none());
}

#[test]
fn test_assoc_compound_assignment_after_escaped_literal_keeps_compound_word() {
    let source = r#"foo\_bar=([foo]="bar" [baz]="qux")"#;
    let mut lexer = Lexer::new(source);

    let token = lexer.next_lexed_token().unwrap();
    assert_eq!(token.kind, TokenKind::Word);
    assert_eq!(token.span.slice(source), source);
    assert!(lexer.next_lexed_token().is_none());
}

#[test]
fn test_extglob_after_escaped_literal_keeps_suffix_group() {
    let source = r#"foo\_bar@(baz|qux)"#;
    let mut lexer = Lexer::new(source);

    let token = lexer.next_lexed_token().unwrap();
    assert_eq!(token.kind, TokenKind::Word);
    assert_eq!(token.span.slice(source), source);
    assert!(lexer.next_lexed_token().is_none());
}

#[test]
fn test_zsh_alternative_glob_after_dot_keeps_suffix_group() {
    let source = "file.(txt|doc|pdf)";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    let token = lexer.next_lexed_token().unwrap();
    assert_eq!(token.kind, TokenKind::Word);
    assert_eq!(token.span.slice(source), source);
    assert!(lexer.next_lexed_token().is_none());
}

#[test]
fn test_zsh_path_glob_modifier_keeps_suffix_group() {
    let source = "/path/file(:h)";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    let token = lexer.next_lexed_token().unwrap();
    assert_eq!(token.kind, TokenKind::Word);
    assert_eq!(token.span.slice(source), source);
    assert!(lexer.next_lexed_token().is_none());

    let mut default_lexer = Lexer::new(source);
    let token = default_lexer.next_lexed_token().unwrap();
    assert_eq!(token.kind, TokenKind::Word);
    assert_eq!(token.span.slice(source), "/path/file");
}

#[test]
fn test_case_arm_with_zsh_semipipe_terminator_lexes_as_single_token() {
    let input = concat!(
        "case $2 in\n",
        "  cygwin*) bin='cygwin32/bin' ;|\n",
        "esac\n",
    );

    let mut lexer = Lexer::new(input);
    let tokens = std::iter::from_fn(|| lexer.next_lexed_token())
        .map(|token| (token.kind, token_text(&token, input)))
        .collect::<Vec<_>>();

    assert!(tokens.contains(&(TokenKind::SemiPipe, None)));
    assert!(!tokens.contains(&(TokenKind::Semicolon, None)));
    assert!(!tokens.contains(&(TokenKind::Pipe, None)));
}

#[test]
fn test_zsh_midfile_unsetopt_interactive_comments_keeps_hash_as_word() {
    let source = "unsetopt interactive_comments\n#literal\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    assert_next_token(&mut lexer, TokenKind::Word, Some("unsetopt"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("interactive_comments"));
    assert_next_token(&mut lexer, TokenKind::Newline, None);
    assert_next_token_with_comments(&mut lexer, TokenKind::Word, Some("#literal"));
}

#[test]
fn test_zsh_midfile_setopt_ignore_braces_keeps_trailing_close_brace_in_word() {
    let source = "setopt ignore_braces\n{ echo a} }\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    assert_next_token(&mut lexer, TokenKind::Word, Some("setopt"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("ignore_braces"));
    assert_next_token(&mut lexer, TokenKind::Newline, None);
    assert_next_token(&mut lexer, TokenKind::LeftBrace, None);
    assert_next_token(&mut lexer, TokenKind::Word, Some("echo"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("a}"));
    assert_next_token(&mut lexer, TokenKind::RightBrace, None);
}

#[test]
fn test_close_brace_ending_a_word_splits_off_only_in_zsh() {
    let source = "echo a} {a,b}} a}b }x }} x=1}\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    assert_next_token(&mut lexer, TokenKind::Word, Some("echo"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("a"));
    assert_next_token(&mut lexer, TokenKind::RightBrace, None);
    assert_next_token(&mut lexer, TokenKind::Word, Some("{a,b}"));
    assert_next_token(&mut lexer, TokenKind::RightBrace, None);
    assert_next_token(&mut lexer, TokenKind::Word, Some("a}b"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("}x"));
    assert_next_token(&mut lexer, TokenKind::RightBrace, None);
    assert_next_token(&mut lexer, TokenKind::RightBrace, None);
    assert_next_token(&mut lexer, TokenKind::Word, Some("x=1}"));

    let mut lexer = Lexer::new(source);
    for expected in ["echo", "a}", "{a,b}}", "a}b", "}x", "}}", "x=1}"] {
        assert_next_token(&mut lexer, TokenKind::Word, Some(expected));
    }
}

#[test]
fn test_zsh_mid_word_glob_group_stays_in_word() {
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    for source in [
        "$argv[(I)--]",
        "$fpath[(r)*zsh*]",
        "$#argv[(r)x]",
        "$a[(I)x][(i)y]",
        "$a[$b[(i)x]]",
        "a[$k[(i)x]]=1",
        "$a[(s: :)1]",
        "$words[(r)(-h|--help)]",
        "$words[(r)(${(j:|:)ops})]",
        "x(a|b)y",
        "x(a| b)",
        "\"a\"(b|c)",
        "${x}(b|c)",
        "x(a'|)'b)",
        "x(<1-2>|a)",
        "foo/bar(N)",
    ] {
        let mut lexer = Lexer::with_profile(source, &profile);
        let token = lexer.next_lexed_token().unwrap();
        assert_eq!(token.kind, TokenKind::Word, "{source}");
        assert_eq!(token.span.slice(source), source);
        assert!(lexer.next_lexed_token().is_none(), "{source}");
    }
}

#[test]
fn test_zsh_mid_word_paren_without_closed_group_still_splits() {
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    for (source, first_word) in [
        ("foo() { :; }", "foo"),
        ("foo( ) { :; }", "foo"),
        ("x=(a b)", "x="),
        ("x(a;b)", "x"),
        ("x(a>b)", "x"),
        ("x(a", "x"),
    ] {
        let mut lexer = Lexer::with_profile(source, &profile);
        assert_next_token(&mut lexer, TokenKind::Word, Some(first_word));
        assert_next_token(&mut lexer, TokenKind::LeftParen, None);
    }
}

#[test]
fn test_mid_word_glob_group_needs_zsh_without_sh_glob() {
    let source = "x(a|b)";
    let mut lexer = Lexer::new(source);
    assert_next_token(&mut lexer, TokenKind::Word, Some("x"));
    assert_next_token(&mut lexer, TokenKind::LeftParen, None);

    let mut options = crate::parser::ZshOptionState::zsh_default();
    options.sh_glob = crate::parser::OptionValue::On;
    let profile = ShellProfile::with_zsh_options(crate::parser::ShellDialect::Zsh, options);
    let mut lexer = Lexer::with_profile(source, &profile);
    assert_next_token(&mut lexer, TokenKind::Word, Some("x"));
    assert_next_token(&mut lexer, TokenKind::LeftParen, None);
}

#[test]
fn test_zsh_midfile_setopt_brace_ccl_keeps_adjacent_brace_expansions_in_one_word() {
    let source = "setopt brace_ccl\n{ab}{0-2}\n";
    let profile = ShellProfile::native(crate::parser::ShellDialect::Zsh);
    let mut lexer = Lexer::with_profile(source, &profile);

    assert_next_token(&mut lexer, TokenKind::Word, Some("setopt"));
    assert_next_token(&mut lexer, TokenKind::Word, Some("brace_ccl"));
    assert_next_token(&mut lexer, TokenKind::Newline, None);
    assert_next_token(&mut lexer, TokenKind::Word, Some("{ab}{0-2}"));
}
