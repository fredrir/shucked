use super::*;

#[derive(Debug, Clone, Copy)]
struct TopLevelParenGroup {
    start: usize,
    end: usize,
    has_top_level_pipe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QualQuoteMode {
    None,
    Single,
    AnsiCSingle,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QualToken {
    Char(char),
    Expansion,
}

#[derive(Debug, Clone, Copy)]
struct ZshQualCursor<'a> {
    src: &'a str,
    index: usize,
    quote: QualQuoteMode,
    invalid: bool,
}

impl<'a> ZshQualCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            index: 0,
            quote: QualQuoteMode::None,
            invalid: false,
        }
    }

    fn peek_token(&self) -> Option<QualToken> {
        let mut copy = *self;
        copy.next_token()
    }

    fn next_token(&mut self) -> Option<QualToken> {
        while self.index < self.src.len() {
            let ch = self.src[self.index..].chars().next()?;
            let next_index = self.index + ch.len_utf8();

            match self.quote {
                QualQuoteMode::Single => {
                    if ch == '\'' {
                        self.quote = QualQuoteMode::None;
                        self.index = next_index;
                        continue;
                    }
                    self.index = next_index;
                    return Some(QualToken::Char(ch));
                }
                QualQuoteMode::AnsiCSingle => {
                    if ch == '\'' {
                        self.quote = QualQuoteMode::None;
                        self.index = next_index;
                        continue;
                    }
                    if ch == '\\' {
                        self.index = next_index;
                        if let Some(escaped) = self.src[self.index..].chars().next() {
                            self.index += escaped.len_utf8();
                            return Some(QualToken::Char(escaped));
                        }
                        self.invalid = true;
                        return None;
                    }
                    self.index = next_index;
                    return Some(QualToken::Char(ch));
                }
                QualQuoteMode::Double => {
                    if ch == '"' {
                        self.quote = QualQuoteMode::None;
                        self.index = next_index;
                        continue;
                    }
                    if ch == '\\' {
                        if self.src[next_index..].starts_with('\n') {
                            self.index = next_index + '\n'.len_utf8();
                            continue;
                        }
                        if let Some(escaped @ ('$' | '`' | '"' | '\\')) =
                            self.src[next_index..].chars().next()
                        {
                            self.index = next_index + escaped.len_utf8();
                            return Some(QualToken::Char(escaped));
                        }
                        self.index = next_index;
                        return Some(QualToken::Char('\\'));
                    }
                    if ch == '$' {
                        if let Some(token) = self.try_consume_dollar_expansion() {
                            return Some(token);
                        }
                        if self.invalid {
                            return None;
                        }
                    }
                    if ch == '`' {
                        return self.consume_backtick_expansion(true);
                    }
                    self.index = next_index;
                    return Some(QualToken::Char(ch));
                }
                QualQuoteMode::None => {
                    if ch == '\\' {
                        if self.src[next_index..].starts_with('\n') {
                            self.index = next_index + '\n'.len_utf8();
                            continue;
                        }
                        self.index = next_index;
                        if let Some(escaped) = self.src[self.index..].chars().next() {
                            self.index += escaped.len_utf8();
                            return Some(QualToken::Char(escaped));
                        }
                        self.invalid = true;
                        return None;
                    }
                    if ch == '\'' {
                        self.quote = QualQuoteMode::Single;
                        self.index = next_index;
                        continue;
                    }
                    if ch == '"' {
                        self.quote = QualQuoteMode::Double;
                        self.index = next_index;
                        continue;
                    }
                    if ch == '$' {
                        if self.src[next_index..].starts_with('\'') {
                            self.quote = QualQuoteMode::AnsiCSingle;
                            self.index = next_index + '\''.len_utf8();
                            continue;
                        }
                        if self.src[next_index..].starts_with('"') {
                            self.quote = QualQuoteMode::Double;
                            self.index = next_index + '"'.len_utf8();
                            continue;
                        }
                        if let Some(token) = self.try_consume_dollar_expansion() {
                            return Some(token);
                        }
                        if self.invalid {
                            return None;
                        }
                    }
                    if ch == '`' {
                        return self.consume_backtick_expansion(false);
                    }
                    self.index = next_index;
                    return Some(QualToken::Char(ch));
                }
            }
        }

        None
    }

    fn try_consume_dollar_expansion(&mut self) -> Option<QualToken> {
        let tail = &self.src[self.index + '$'.len_utf8()..];
        if let Some(rest) = tail.strip_prefix("((") {
            if let Some(consumed) = Parser::scan_array_arithmetic_expansion_len(rest) {
                self.index += '$'.len_utf8() + 2 + consumed;
                return Some(QualToken::Expansion);
            }
            self.invalid = true;
            return None;
        }
        if let Some(rest) = tail.strip_prefix('(') {
            if let Some(consumed) = lexer::scan_command_substitution_body_len(rest) {
                self.index += '$'.len_utf8() + 1 + consumed;
                return Some(QualToken::Expansion);
            }
            self.invalid = true;
            return None;
        }
        if let Some(rest) = tail.strip_prefix('{') {
            if let Some(consumed) = Parser::scan_array_parameter_expansion_len(rest) {
                self.index += '$'.len_utf8() + 1 + consumed;
                return Some(QualToken::Expansion);
            }
            self.invalid = true;
            return None;
        }
        let first = tail.chars().next()?;
        if first.is_ascii_alphabetic() || first == '_' {
            let mut len = first.len_utf8();
            for ch in tail[len..].chars() {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    len += ch.len_utf8();
                } else {
                    break;
                }
            }
            self.index += '$'.len_utf8() + len;
            return Some(QualToken::Expansion);
        }
        if first.is_ascii_digit() || matches!(first, '?' | '$' | '!' | '#' | '*' | '@' | '-') {
            self.index += '$'.len_utf8() + first.len_utf8();
            return Some(QualToken::Expansion);
        }
        None
    }

    fn consume_backtick_expansion(&mut self, in_double: bool) -> Option<QualToken> {
        let mut index = self.index + '`'.len_utf8();
        while index < self.src.len() {
            let ch = self.src[index..].chars().next()?;
            let next_index = index + ch.len_utf8();
            if ch == '\\'
                && let Some(escaped) = self.src[next_index..].chars().next()
                && (!in_double || matches!(escaped, '$' | '`' | '\\' | '"'))
            {
                index = next_index + escaped.len_utf8();
                continue;
            }
            if ch == '`' {
                self.index = next_index;
                return Some(QualToken::Expansion);
            }
            index = next_index;
        }
        self.invalid = true;
        None
    }
}

pub(super) fn comma_is_in_zsh_glob_group(
    raw: &str,
    relative_comma: usize,
    features: ZshGlobParseFeatures,
) -> bool {
    if relative_comma >= raw.len() {
        return false;
    }

    let groups = scan_top_level_paren_groups(raw);
    if groups.is_empty() {
        return false;
    }

    // Walk trailing adjacent glob qualifier groups from the end of the word.
    // Any number of `(#q...)` groups may precede an optional final bare `(...)`
    // qualifier group (when `BARE_GLOB_QUAL` is active).
    let mut expected_end = raw.len();
    let mut is_last = true;
    for group in groups.iter().rev() {
        if group.end != expected_end {
            break;
        }

        let group_text = &raw[group.start..group.end];
        let is_valid_qualifier = if let Some(inner) = group_text
            .strip_prefix("(#q")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            is_valid_zsh_glob_qualifier_body(inner, true)
        } else if is_last
            && features.classic_qualifiers
            && let Some(inner) = group_text
                .strip_prefix('(')
                .and_then(|rest| rest.strip_suffix(')'))
        {
            is_valid_zsh_glob_qualifier_body(inner, false)
        } else {
            false
        };

        if !is_valid_qualifier {
            break;
        }

        if group.start < relative_comma && relative_comma < group.end - ')'.len_utf8() {
            return true;
        }

        expected_end = group.start;
        is_last = false;
    }

    features.bare_groups
        && groups.iter().any(|group| {
            group.has_top_level_pipe
                && group.start < relative_comma
                && relative_comma < group.end - ')'.len_utf8()
        })
}

fn scan_top_level_paren_groups(raw: &str) -> SmallVec<[TopLevelParenGroup; 4]> {
    let mut groups = SmallVec::new();
    let mut index = 0usize;
    let mut in_single = false;
    let mut in_ansi_c_single = false;
    let mut in_double = false;
    let mut in_backtick = false;
    let mut escaped = false;
    let mut ansi_c_quote_pending = false;
    let mut paren_depth = 0usize;
    let mut current_group_start: Option<usize> = None;
    let mut current_group_has_pipe = false;

    while index < raw.len() {
        let Some(ch) = raw[index..].chars().next() else {
            break;
        };
        let next_index = index + ch.len_utf8();
        let was_escaped = escaped;
        if ch == '\\' && !in_single {
            escaped = !escaped;
            ansi_c_quote_pending = false;
            index = next_index;
            continue;
        }
        escaped = false;

        if !in_single && !in_ansi_c_single && !in_backtick && !was_escaped && ch == '$' {
            if raw[next_index..].starts_with("((")
                && let Some(consumed) =
                    Parser::scan_array_arithmetic_expansion_len(&raw[next_index + 2..])
            {
                ansi_c_quote_pending = false;
                index = next_index + 2 + consumed;
                continue;
            }

            if raw[next_index..].starts_with('(')
                && !raw[next_index + '('.len_utf8()..].starts_with('(')
                && let Some(consumed) =
                    lexer::scan_command_substitution_body_len(&raw[next_index + '('.len_utf8()..])
            {
                ansi_c_quote_pending = false;
                index = next_index + '('.len_utf8() + consumed;
                continue;
            }

            if raw[next_index..].starts_with('{')
                && let Some(consumed) =
                    Parser::scan_array_parameter_expansion_len(&raw[next_index + '{'.len_utf8()..])
            {
                ansi_c_quote_pending = false;
                index = next_index + '{'.len_utf8() + consumed;
                continue;
            }
        }

        if !in_single
            && !in_ansi_c_single
            && !in_double
            && !in_backtick
            && !was_escaped
            && matches!(ch, '<' | '>')
            && raw[next_index..].starts_with('(')
            && let Some(consumed) =
                lexer::scan_command_substitution_body_len(&raw[next_index + '('.len_utf8()..])
        {
            ansi_c_quote_pending = false;
            index = next_index + '('.len_utf8() + consumed;
            continue;
        }

        match ch {
            '\'' if !in_double && !in_backtick && !was_escaped => {
                if in_ansi_c_single {
                    in_ansi_c_single = false;
                } else if !in_single && ansi_c_quote_pending {
                    in_ansi_c_single = true;
                } else {
                    in_single = !in_single;
                }
            }
            '"' if !in_single && !in_ansi_c_single && !was_escaped => in_double = !in_double,
            '`' if !in_single && !in_ansi_c_single && !in_double && !was_escaped => {
                in_backtick = !in_backtick;
            }
            '(' if !in_single
                && !in_ansi_c_single
                && !in_double
                && !in_backtick
                && !was_escaped =>
            {
                if paren_depth == 0 {
                    current_group_start = Some(index);
                    current_group_has_pipe = false;
                }
                paren_depth += 1;
            }
            ')' if !in_single
                && !in_ansi_c_single
                && !in_double
                && !in_backtick
                && !was_escaped
                && paren_depth > 0 =>
            {
                paren_depth -= 1;
                if paren_depth == 0
                    && let Some(start) = current_group_start.take()
                {
                    groups.push(TopLevelParenGroup {
                        start,
                        end: next_index,
                        has_top_level_pipe: current_group_has_pipe,
                    });
                }
            }
            '|' if !in_single
                && !in_ansi_c_single
                && !in_double
                && !in_backtick
                && !was_escaped
                && paren_depth == 1 =>
            {
                current_group_has_pipe = true;
            }
            _ => {}
        }

        ansi_c_quote_pending = ch == '$'
            && !in_single
            && !in_ansi_c_single
            && !in_double
            && !in_backtick
            && !was_escaped;
        index = next_index;
    }

    groups
}

fn is_valid_zsh_glob_qualifier_body(inner: &str, is_hash_q: bool) -> bool {
    if inner.is_empty() {
        return is_hash_q;
    }

    let mut cursor = ZshQualCursor::new(inner);
    let mut saw_concrete = false;

    while let Some(token) = cursor.next_token() {
        match token {
            QualToken::Expansion | QualToken::Char(',' | '^' | '-') => {}
            QualToken::Char(
                '/' | 'F' | '.' | '@' | '=' | 'p' | '*' | 'r' | 'w' | 'x' | 'A' | 'I' | 'E' | 'R'
                | 'W' | 'X' | 's' | 'S' | 't' | 'U' | 'G' | 'M' | 'T' | 'N' | 'D' | 'n',
            ) => {
                saw_concrete = true;
            }
            QualToken::Char('%') => {
                if matches!(cursor.peek_token(), Some(QualToken::Char('b' | 'c'))) {
                    cursor.next_token();
                }
                saw_concrete = true;
            }
            QualToken::Char('f') => {
                if !consume_mode_arg(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('u' | 'g') => {
                if !consume_user_or_group_arg(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('d' | 'Y') => {
                if !consume_digits_or_expansion(&mut cursor, false) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('l') => {
                if !consume_signed_digits_or_expansion(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('a' | 'm' | 'c') => {
                if matches!(
                    cursor.peek_token(),
                    Some(QualToken::Char('M' | 'w' | 'd' | 'h' | 'm' | 's'))
                ) {
                    cursor.next_token();
                }
                if !consume_signed_digits_or_expansion(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('L') => {
                if matches!(
                    cursor.peek_token(),
                    Some(QualToken::Char(
                        'k' | 'K' | 'm' | 'M' | 'g' | 'G' | 't' | 'T' | 'p' | 'P'
                    ))
                ) {
                    cursor.next_token();
                }
                if !consume_signed_digits_or_expansion(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('e' | 'P') => {
                if !consume_delimited_arg(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('+') => {
                if !consume_function_name(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char('o' | 'O') => {
                match cursor.next_token() {
                    Some(QualToken::Char('n' | 'L' | 'l' | 'a' | 'm' | 'c' | 'd' | 'N')) => {}
                    Some(QualToken::Char('e')) => {
                        if !consume_delimited_arg(&mut cursor) {
                            return false;
                        }
                    }
                    Some(QualToken::Char('+')) => {
                        if !consume_function_name(&mut cursor) {
                            return false;
                        }
                    }
                    _ => return false,
                }
                saw_concrete = true;
            }
            QualToken::Char('[') => {
                if !consume_subscript_arg(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
            }
            QualToken::Char(':') => {
                if !consume_modifier_chain(&mut cursor) {
                    return false;
                }
                saw_concrete = true;
                break;
            }
            QualToken::Char(_) => return false,
        }
    }

    !cursor.invalid && cursor.quote == QualQuoteMode::None && (saw_concrete || is_hash_q)
}

fn consume_delimited_arg(cursor: &mut ZshQualCursor<'_>) -> bool {
    let Some(first) = cursor.next_token() else {
        return false;
    };
    let open = match first {
        QualToken::Expansion => return true,
        QualToken::Char(ch) if !ch.is_ascii_alphanumeric() => ch,
        QualToken::Char(_) => return false,
    };
    let close = match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        other => other,
    };

    while let Some(token) = cursor.next_token() {
        if token == QualToken::Char(close) {
            return true;
        }
    }

    false
}

fn consume_digits_or_expansion(cursor: &mut ZshQualCursor<'_>, octal_only: bool) -> bool {
    let mut consumed = false;
    loop {
        match cursor.peek_token() {
            Some(QualToken::Char(ch))
                if (octal_only && matches!(ch, '0'..='7'))
                    || (!octal_only && ch.is_ascii_digit()) =>
            {
                cursor.next_token();
                consumed = true;
            }
            Some(QualToken::Expansion) => {
                cursor.next_token();
                consumed = true;
            }
            _ => break,
        }
    }
    consumed
}

fn consume_signed_digits_or_expansion(cursor: &mut ZshQualCursor<'_>) -> bool {
    if matches!(cursor.peek_token(), Some(QualToken::Char('+' | '-'))) {
        cursor.next_token();
    }
    consume_digits_or_expansion(cursor, false)
}

fn consume_mode_arg(cursor: &mut ZshQualCursor<'_>) -> bool {
    match cursor.peek_token() {
        Some(QualToken::Expansion) => {
            cursor.next_token();
            true
        }
        Some(QualToken::Char('+' | '-' | '=')) => {
            cursor.next_token();
            consume_digits_or_expansion(cursor, true)
        }
        Some(QualToken::Char('0'..='7')) => consume_digits_or_expansion(cursor, true),
        Some(QualToken::Char(_)) => consume_delimited_arg(cursor),
        None => false,
    }
}

fn consume_user_or_group_arg(cursor: &mut ZshQualCursor<'_>) -> bool {
    match cursor.peek_token() {
        Some(QualToken::Expansion) => {
            cursor.next_token();
            true
        }
        Some(QualToken::Char('0'..='9')) => consume_digits_or_expansion(cursor, false),
        Some(QualToken::Char(_)) => consume_delimited_arg(cursor),
        None => false,
    }
}

fn consume_function_name(cursor: &mut ZshQualCursor<'_>) -> bool {
    let mut consumed = false;
    loop {
        match cursor.peek_token() {
            Some(QualToken::Char(ch)) if ch.is_ascii_alphanumeric() || ch == '_' => {
                cursor.next_token();
                consumed = true;
            }
            Some(QualToken::Expansion) => {
                cursor.next_token();
                consumed = true;
            }
            _ => break,
        }
    }
    consumed
}

fn consume_subscript_arg(cursor: &mut ZshQualCursor<'_>) -> bool {
    let mut depth = 1usize;
    let mut comma_count = 0usize;
    let mut saw_part_token = false;

    while let Some(token) = cursor.next_token() {
        match token {
            QualToken::Char('[') => {
                depth += 1;
                saw_part_token = true;
            }
            QualToken::Char(']') => {
                depth -= 1;
                if depth == 0 {
                    return saw_part_token;
                }
                saw_part_token = true;
            }
            QualToken::Char(',') if depth == 1 => {
                if !saw_part_token || comma_count >= 1 {
                    return false;
                }
                comma_count += 1;
                saw_part_token = false;
            }
            QualToken::Char(ch) if ch.is_whitespace() => {}
            _ => {
                saw_part_token = true;
            }
        }
    }

    false
}

fn consume_modifier_chain(cursor: &mut ZshQualCursor<'_>) -> bool {
    loop {
        loop {
            match cursor.peek_token() {
                Some(QualToken::Char('g' | 'f' | 'w')) => {
                    cursor.next_token();
                }
                Some(QualToken::Char('F' | 'W')) => {
                    cursor.next_token();
                    if !consume_delimited_arg(cursor) {
                        return false;
                    }
                }
                _ => break,
            }
        }

        match cursor.next_token() {
            Some(QualToken::Char('s')) => {
                if !consume_substitution_modifier_arg(cursor) {
                    return false;
                }
            }
            Some(QualToken::Char('h' | 't')) => {
                consume_digits_or_expansion(cursor, false);
            }
            Some(QualToken::Char(
                '&' | 'a' | 'A' | 'c' | 'e' | 'l' | 'p' | 'P' | 'q' | 'Q' | 'r' | 'u' | 'x',
            ))
            | Some(QualToken::Expansion) => {}
            _ => return false,
        }

        match cursor.next_token() {
            None => return true,
            Some(QualToken::Char(':')) => {}
            _ => return false,
        }
    }
}

fn consume_substitution_modifier_arg(cursor: &mut ZshQualCursor<'_>) -> bool {
    let delim = match cursor.next_token() {
        Some(QualToken::Char(ch)) if !ch.is_ascii_alphanumeric() => ch,
        _ => return false,
    };

    let mut found_middle = false;
    while let Some(token) = cursor.next_token() {
        if token == QualToken::Char(delim) {
            found_middle = true;
            break;
        }
    }
    if !found_middle {
        return false;
    }

    while let Some(token) = cursor.next_token() {
        if token == QualToken::Char(delim) {
            break;
        }
    }

    true
}
