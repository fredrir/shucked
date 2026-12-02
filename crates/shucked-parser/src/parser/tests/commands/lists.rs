use super::*;

#[test]
fn test_parse_pipeline() {
    let parser = Parser::new("echo hello | cat");
    let script = parser.parse().unwrap().file;

    assert_eq!(script.body.len(), 1);
    let pipeline = expect_binary(&script.body[0]);
    assert_eq!(pipeline.op, BinaryOp::Pipe);
    assert_eq!(
        expect_simple(&pipeline.left)
            .name
            .render("echo hello | cat"),
        "echo"
    );
    assert_eq!(
        expect_simple(&pipeline.right)
            .name
            .render("echo hello | cat"),
        "cat"
    );
}

#[test]
fn test_parse_pipe_both_pipeline() {
    let input = "echo hello |& cat";
    let script = Parser::new(input).parse().unwrap().file;

    let pipeline = expect_binary(&script.body[0]);
    assert_eq!(pipeline.op, BinaryOp::PipeAll);
    assert_eq!(expect_simple(&pipeline.left).name.render(input), "echo");
    assert_eq!(expect_simple(&pipeline.right).name.render(input), "cat");
}

#[test]
fn test_parse_command_list_and() {
    let parser = Parser::new("true && echo success");
    let script = parser.parse().unwrap().file;

    assert_eq!(expect_binary(&script.body[0]).op, BinaryOp::And);
}

#[test]
fn test_parse_command_list_or() {
    let parser = Parser::new("false || echo fallback");
    let script = parser.parse().unwrap().file;

    assert_eq!(expect_binary(&script.body[0]).op, BinaryOp::Or);
}

#[test]
fn test_parse_command_list_preserves_operator_spans() {
    let input = "true && false || echo fallback";
    let script = Parser::new(input).parse().unwrap().file;

    let outer = expect_binary(&script.body[0]);
    assert_eq!(outer.op, BinaryOp::Or);
    assert_eq!(outer.op_span.slice(input), "||");
    let inner = expect_binary(&outer.left);
    assert_eq!(inner.op, BinaryOp::And);
    assert_eq!(inner.op_span.slice(input), "&&");
}

#[test]
fn test_command_after_complete_command_needs_a_separator() {
    for input in [
        "(echo a) echo b\n",
        "{ echo a; } echo b\n",
        "[[ -n x ]] echo b\n",
        "(( 1 )) echo b\n",
        "if true; then echo a; fi echo b\n",
        "f() { echo a; } echo b\n",
        "case x in x) echo a;; esac echo b\n",
        "{ (echo a) echo b; }\n",
    ] {
        for dialect in [ShellDialect::Bash, ShellDialect::Zsh] {
            assert!(
                Parser::with_dialect(input, dialect).parse().is_err(),
                "{input:?} {dialect:?}"
            );
        }
    }

    for input in [
        "(echo a); echo b\n",
        "{ echo a; } & echo b\n",
        "(echo a)\necho b\n",
        "func-name=ext ( ) { echo ok; }\n",
    ] {
        Parser::new(input).parse().unwrap();
    }
}
