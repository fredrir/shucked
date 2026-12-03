//! Replayed alias tokens keep their relative offsets but take lines from a reserved range, so the
//! finished tree can move every alias text position onto the invocation word it stands for.

use super::*;

/// Lines at and above this value belong to replayed alias text, never to the input.
pub(super) const ALIAS_LINE_BASE: usize = 1 << 31;

pub(super) fn is_alias_position(position: Position) -> bool {
    position.line() >= ALIAS_LINE_BASE
}

/// One alias expansion and the reserved lines its replayed text uses.
#[derive(Debug, Clone, Copy)]
pub(super) struct AliasSite {
    /// The invocation word in the input; nested expansions share the outermost one.
    pub(super) use_site: Span,
    pub(super) first_line: usize,
    pub(super) last_line: usize,
}

/// Moves every position of a parsed subtree.
pub(super) trait SpanMap: Copy {
    fn span(self, span: Span) -> Span;
    fn comments(self, comments: &mut Vec<Comment>);
    fn inline_comment(self, comment: &mut Option<Comment>);
    fn source_text(self, text: &mut SourceText);
    /// `span` is the unmoved span of the node that owns `text`.
    fn literal(self, text: &mut LiteralText, span: Span);
}

/// Rebases a nested parse onto the position where its source starts.
impl SpanMap for Position {
    fn span(self, span: Span) -> Span {
        span.rebased(self)
    }

    fn comments(self, comments: &mut Vec<Comment>) {
        let base = TextSize::new(self.offset() as u32);
        for comment in comments {
            comment.range = comment.range.offset_by(base);
        }
    }

    fn inline_comment(self, comment: &mut Option<Comment>) {
        if let Some(comment) = comment {
            comment.range = comment.range.offset_by(TextSize::new(self.offset() as u32));
        }
    }

    fn source_text(self, text: &mut SourceText) {
        text.rebased(self);
    }

    fn literal(self, _text: &mut LiteralText, _span: Span) {}
}

/// Rebases a nested parse of text that is not in the input, keeping its text and dropping its comments.
#[derive(Clone, Copy)]
pub(super) struct SourceOwningRebase<'s> {
    pub(super) base: Position,
    pub(super) source: &'s str,
}

impl SpanMap for SourceOwningRebase<'_> {
    fn span(self, span: Span) -> Span {
        span.rebased(self.base)
    }

    fn comments(self, comments: &mut Vec<Comment>) {
        comments.clear();
    }

    fn inline_comment(self, comment: &mut Option<Comment>) {
        *comment = None;
    }

    fn source_text(self, text: &mut SourceText) {
        let span = text.span();
        if text.is_source_backed() {
            *text = SourceText::cooked(span.rebased(self.base), span.slice(self.source));
        } else {
            text.rebased(self.base);
        }
    }

    fn literal(self, text: &mut LiteralText, span: Span) {
        if text.is_source_backed() {
            *text = LiteralText::owned(text.as_str(self.source, span));
        }
    }
}

/// Anchors alias text positions at their invocation word.
#[derive(Clone, Copy)]
pub(super) struct AliasAnchors<'s> {
    sites: &'s [AliasSite],
    input: &'s str,
}

impl<'s> AliasAnchors<'s> {
    fn site(self, position: Position) -> Option<&'s AliasSite> {
        if !is_alias_position(position) {
            return None;
        }
        let line = position.line();
        let index = self.sites.partition_point(|site| site.first_line <= line);
        self.sites.get(index.checked_sub(1)?)
    }

    fn touches_alias_text(self, span: Span) -> bool {
        is_alias_position(span.start) || is_alias_position(span.end)
    }
}

impl SpanMap for AliasAnchors<'_> {
    fn span(self, span: Span) -> Span {
        let start = self
            .site(span.start)
            .map_or(span.start, |site| site.use_site.start);
        let end = self
            .site(span.end)
            .map_or(span.end, |site| site.use_site.end);
        Span::from_positions(start, end)
    }

    fn comments(self, _comments: &mut Vec<Comment>) {}

    fn inline_comment(self, _comment: &mut Option<Comment>) {}

    fn source_text(self, text: &mut SourceText) {
        let span = text.span();
        if !self.touches_alias_text(span) {
            return;
        }
        if text.is_source_backed() {
            *text = SourceText::cooked(self.span(span), span.slice(self.input));
        } else {
            text.map_span(|span| self.span(span));
        }
    }

    fn literal(self, text: &mut LiteralText, span: Span) {
        if text.is_source_backed() && self.touches_alias_text(span) {
            *text = LiteralText::owned(text.as_str(self.input, span));
        }
    }
}

impl<'a> Parser<'a> {
    /// Reserve lines for one alias replay and return the position its tokens are rebased onto.
    pub(super) fn record_alias_site(&mut self, alias_newlines: usize) -> Position {
        let use_site = self
            .alias_site(self.current_span.start)
            .map_or(self.current_span, |site| site.use_site);
        let first_line = self
            .alias_sites
            .last()
            .map_or(ALIAS_LINE_BASE, |site| site.last_line + 1);
        self.alias_sites.push(AliasSite {
            use_site,
            first_line,
            last_line: first_line + alias_newlines,
        });
        Position::at(
            first_line,
            self.current_span.start.column(),
            self.current_span.start.offset(),
        )
    }

    fn alias_site(&self, position: Position) -> Option<&AliasSite> {
        self.anchors().site(position)
    }

    /// `a.merge(b)`, with alias text ordered by where its invocation word is in the input.
    pub(super) fn hull(&self, a: Span, b: Span) -> Span {
        if self.alias_sites.is_empty() {
            return a.merge(b);
        }
        let start = if self.source_order(a.start, false) <= self.source_order(b.start, false) {
            a.start
        } else {
            b.start
        };
        let end = if self.source_order(a.end, true) >= self.source_order(b.end, true) {
            a.end
        } else {
            b.end
        };
        Span::from_positions(start, end)
    }

    pub(super) fn optional_hull(&self, primary: Span, other: Span) -> Span {
        if other == Span::new() {
            primary
        } else {
            self.hull(primary, other)
        }
    }

    /// Sort key that places alias text where its invocation word is in the input.
    pub(super) fn source_order(&self, position: Position, end: bool) -> (usize, usize) {
        match self.alias_site(position) {
            Some(site) if end => (site.use_site.end.offset(), position.offset()),
            Some(site) => (site.use_site.start.offset(), position.offset()),
            None => (position.offset(), 0),
        }
    }

    /// Alias invocation words expanded so far, including those in nested parses.
    fn alias_expansion_spans(&self) -> Vec<Span> {
        let mut spans = self
            .alias_sites
            .iter()
            .map(|site| site.use_site)
            .chain(self.nested_alias_expansions.iter().copied())
            .collect::<Vec<_>>();
        spans.sort_by_key(|span| (span.start.offset(), span.end.offset()));
        spans.dedup();
        spans
    }

    fn anchors(&self) -> AliasAnchors<'_> {
        AliasAnchors {
            sites: &self.alias_sites,
            input: self.input,
        }
    }

    /// Move every alias text position in the tree onto its invocation word.
    pub(super) fn anchor_alias_positions(
        &self,
        file: &mut File,
        terminal_error: &mut Option<Error>,
    ) {
        file.alias_expansions = self.alias_expansion_spans();
        if self.alias_sites.is_empty() {
            return;
        }

        let anchors = self.anchors();
        Self::rebase_file(file, anchors);
        if let Some(Error::Parse { line, column, .. }) = terminal_error
            && let Some(site) = anchors.site(Position::at(*line, *column, 0))
        {
            *line = site.use_site.start.line();
            *column = site.use_site.start.column();
        }
    }

    pub(super) fn anchor_alias_diagnostics(&self, diagnostics: &mut [ParseDiagnostic]) {
        if self.alias_sites.is_empty() {
            return;
        }
        let anchors = self.anchors();
        for diagnostic in diagnostics {
            diagnostic.span = anchors.span(diagnostic.span);
        }
    }

    pub(super) fn anchor_alias_syntax_facts(&self, facts: &mut SyntaxFacts) {
        if self.alias_sites.is_empty() {
            return;
        }
        let anchors = self.anchors();
        for span in facts
            .zsh_brace_if_spans
            .iter_mut()
            .chain(facts.zsh_always_spans.iter_mut())
        {
            *span = anchors.span(*span);
        }
        for part in &mut facts.zsh_case_group_parts {
            part.span = anchors.span(part.span);
        }
    }
}
