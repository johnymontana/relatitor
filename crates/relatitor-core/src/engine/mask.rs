//! Remove literal data from a failed statement before local review (#723).
use relate_parser::{TokenType, lexer};

/// Use the engine's token boundaries, including interpolated strings and
/// non-decimal numbers. Gaps can contain comments. Never copy them verbatim.
pub(crate) fn masked_statement(statement: &str) -> Option<String> {
    use TokenType as T;
    let mut output = String::new();
    let mut end = 0;
    let mut previous_literal = false;
    let mut previous_name = false;
    for token in lexer::tokenize(statement) {
        let start = token.offset as usize;
        let next = token.end as usize;
        if token.ty == T::EOF {
            break;
        }
        let literal = matches!(
            token.ty,
            T::String
                | T::InterpString
                | T::Integer
                | T::Float
                | T::TRUE
                | T::FALSE
                | T::NULL
                | T::INFINITY
                | T::NAN
                | T::ObfuscatedLiteral
        );
        // A broken quote can turn a value into several tokens, e.g.
        // 'Ticket '123-private' closed'. Stop at adjacent operands before
        // punctuation makes the rest look like ordinary query text.
        let name = matches!(token.ty, T::Identifier | T::Parameter);
        if token.ty == T::Error
            || (previous_literal && (literal || name))
            || (previous_name && literal)
        {
            return None;
        }
        previous_literal = literal;
        previous_name = name;
        let gap = statement.get(end..start)?;
        if !gap.is_empty() {
            output.push(if gap.contains('\n') { '\n' } else { ' ' });
        }
        let text = statement.get(start..next)?;
        if literal || text.contains('`') {
            output.push_str("[masked]");
        } else {
            output.push_str(text);
        }
        end = next;
    }
    Some(output)
}
