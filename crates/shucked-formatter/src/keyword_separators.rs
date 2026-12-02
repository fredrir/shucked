use shucked_ast::{
    CompoundCommand, File, ForSyntax, ForeachSyntax, IfSyntax, RepeatSyntax, StmtSeq,
    StmtTerminator,
};

use crate::visit::{self, AstVisitorMut};

/// Drops `;` before closing reserved words; compound renderers emit those separators themselves.
pub(crate) fn drop_keyword_closed_separators(file: &mut File) {
    KeywordClosedSeparators.visit_file(file);
}

struct KeywordClosedSeparators;

impl AstVisitorMut for KeywordClosedSeparators {
    fn visit_compound_command(&mut self, command: &mut CompoundCommand) -> usize {
        match command {
            CompoundCommand::If(command) if matches!(command.syntax, IfSyntax::ThenFi { .. }) => {
                drop_last_separator(&mut command.condition);
                drop_last_separator(&mut command.then_branch);
                for (condition, body) in &mut command.elif_branches {
                    drop_last_separator(condition);
                    drop_last_separator(body);
                }
                if let Some(body) = &mut command.else_branch {
                    drop_last_separator(body);
                }
            }
            CompoundCommand::For(command)
                if matches!(
                    command.syntax,
                    ForSyntax::InDoDone { .. } | ForSyntax::ParenDoDone { .. }
                ) =>
            {
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::Repeat(command)
                if matches!(command.syntax, RepeatSyntax::DoDone { .. }) =>
            {
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::Foreach(command)
                if matches!(command.syntax, ForeachSyntax::InDoDone { .. }) =>
            {
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::ArithmeticFor(command) if command.done_span.is_some() => {
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::Select(command) => drop_last_separator(&mut command.body),
            CompoundCommand::While(command) if command.done_span.is_some() => {
                drop_last_separator(&mut command.condition);
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::Until(command) if command.done_span.is_some() => {
                drop_last_separator(&mut command.condition);
                drop_last_separator(&mut command.body);
            }
            CompoundCommand::Case(command) => {
                for item in &mut command.cases {
                    if item.terminator_span.is_none() {
                        drop_last_separator(&mut item.body);
                    }
                }
            }
            _ => {}
        }
        visit::walk_compound_command_mut(self, command)
    }
}

fn drop_last_separator(sequence: &mut StmtSeq) {
    if let Some(last) = sequence.stmts.last_mut()
        && last.terminator == Some(StmtTerminator::Semicolon)
    {
        last.terminator = None;
        last.terminator_span = None;
    }
}
