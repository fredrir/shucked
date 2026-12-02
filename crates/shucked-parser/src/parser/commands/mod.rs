use super::*;
use smallvec::SmallVec;

mod case;
mod compound;
mod conditionals;
mod functions;
mod if_clause;
mod lists;
mod loops;
mod simple;

#[derive(Debug, Clone, Copy)]
enum ForHeaderSurface {
    In {
        in_span: Option<Span>,
    },
    Paren {
        left_paren_span: Span,
        right_paren_span: Span,
    },
}

#[derive(Debug, Clone, Copy)]
enum ForeachBodySurface {
    DoDone {
        do_span: Span,
        done_span: Span,
    },
    Brace {
        left_brace_span: Span,
        right_brace_span: Span,
    },
    End {
        end_span: Span,
    },
}

#[derive(Debug, Clone, Copy)]
struct ZshCaseScanState {
    position: Position,
    paren_depth: usize,
    bracket_depth: usize,
    brace_depth: usize,
    in_single: bool,
    in_double: bool,
    in_backtick: bool,
    escaped: bool,
    prev_char: Option<char>,
}

impl ZshCaseScanState {
    fn new(position: Position) -> Self {
        Self {
            position,
            paren_depth: 0,
            bracket_depth: 0,
            brace_depth: 0,
            in_single: false,
            in_double: false,
            in_backtick: false,
            escaped: false,
            prev_char: None,
        }
    }

    const fn unquoted(&self) -> bool {
        !self.in_single && !self.in_double && !self.in_backtick
    }

    /// Only `${` nests braces; a lone `{` is a literal pattern character in zsh.
    fn opens_brace(&self) -> bool {
        self.unquoted() && (self.brace_depth > 0 || self.prev_char == Some('$'))
    }

    /// An outer `[` needs a `]` in the same word; inside one only `[:`, `[.` and `[=` nest.
    fn opens_bracket(&self, input: &str) -> bool {
        if !self.unquoted() {
            return false;
        }
        let rest = &input[self.position.offset() + 1..];
        if self.bracket_depth > 0 {
            return rest.starts_with([':', '.', '=']);
        }
        rest.chars()
            .take_while(|ch| !matches!(ch, ' ' | '\t' | '\n' | ';' | '&'))
            .any(|ch| ch == ']')
    }
}
