use crate::annotation::MAX_FIELD_EXPRESSION_DEPTH;

use super::*;
use crate::symbols::{self, SymbolFont};

pub(super) fn unquote_field_text(text: &str) -> String {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'"' && *bytes.last().unwrap_or(&0) == b'"' {
        text[1..text.len() - 1].to_string()
    } else {
        text.to_string()
    }
}

pub(crate) fn computed_display_result(instruction: &str) -> Option<String> {
    computed_advance_result(instruction)
        .or_else(|| computed_eq_result(instruction))
        .or_else(|| computed_symbol_result(instruction))
}

pub(crate) fn supports_display_field_syntax(instruction: &str) -> bool {
    if computed_display_result(instruction).is_some() {
        return true;
    }
    if symbol_field_syntax(instruction).is_some() {
        return true;
    }
    let Some(spec) = eq_instruction(instruction) else {
        return false;
    };
    supports_eq_displace_syntax(&spec.expression, 1)
        || supports_eq_script_syntax(&spec.expression, 1)
}

pub(crate) fn supports_computed_symbol_field_syntax(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Display(ref kind) if kind == "SYMBOL"
    ) && computed_symbol_result(instruction).is_some()
}

pub(crate) fn supports_context_free_display_field_syntax(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Display(ref kind) if kind == "EQ" || kind == "ADVANCE"
    ) && computed_display_result(instruction).is_some()
}

fn computed_advance_result(instruction: &str) -> Option<String> {
    advance_field_syntax(instruction).then_some(())?;
    Some(String::new())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EqInstruction {
    expression: String,
    text_format: Option<FieldTextFormat>,
}

fn computed_eq_result(instruction: &str) -> Option<String> {
    let spec = eq_instruction(instruction)?;
    Some(apply_field_text_format(
        eq_display_text(&spec.expression, 1)?,
        spec.text_format,
    ))
}

fn eq_instruction(instruction: &str) -> Option<EqInstruction> {
    let tokens = instruction_parts(instruction);
    let mut parts = tokens.iter().map(String::as_str);
    let kind = parts.next()?;
    if !kind.eq_ignore_ascii_case("EQ") {
        return None;
    }
    let mut expression_parts = Vec::new();
    let mut text_format = None;
    while let Some(part) = parts.next() {
        if accept_field_format_switch_for_tail(part, &mut parts, &mut text_format)? {
            continue;
        }
        expression_parts.push(part);
    }
    if expression_parts.is_empty() {
        return None;
    }
    Some(EqInstruction {
        expression: expression_parts.join(" "),
        text_format,
    })
}

/// Evaluate one `EQ` layout. `depth` counts the nested layouts being evaluated, starting
/// at 1, so it grows exactly when this function calls itself through an operand.
fn eq_display_text(expression: &str, depth: usize) -> Option<String> {
    eq_displace_text(expression, depth)
        .or_else(|| eq_array_text(expression, depth))
        .or_else(|| eq_fraction_text(expression, depth))
        .or_else(|| eq_radical_text(expression, depth))
        .or_else(|| eq_script_text(expression, depth))
        .or_else(|| eq_integral_text(expression, depth))
        .or_else(|| eq_overstrike_text(expression, depth))
        .or_else(|| eq_bracket_text(expression, depth))
        .or_else(|| eq_box_text(expression, depth))
        .or_else(|| eq_list_text(expression, depth))
}

fn eq_displace_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = strip_ascii_switch_prefix(expression, "\\d")?.trim_start();
    let mut has_option = false;
    loop {
        if let Some((_value, rest)) = consume_eq_numeric_prefix_option(body, "\\fo")
            .or_else(|| consume_eq_numeric_prefix_option(body, "\\ba"))
        {
            has_option = true;
            body = rest.trim_start();
        } else if let Some(rest) = consume_eq_prefix_switch(body, "\\li") {
            has_option = true;
            body = rest.trim_start();
        } else {
            break;
        }
    }
    if !has_option {
        return None;
    }
    let inner = take_eq_enclosed_operand(body)?;
    if inner.trim().is_empty() {
        Some(String::new())
    } else {
        eq_operand_text(inner, depth)
    }
}

fn supports_eq_displace_syntax(expression: &str, depth: usize) -> bool {
    let Some(mut body) = strip_ascii_switch_prefix(expression, "\\d") else {
        return false;
    };
    body = body.trim_start();
    let mut has_option = false;
    loop {
        if let Some((_value, rest)) = consume_eq_numeric_prefix_option(body, "\\fo")
            .or_else(|| consume_eq_numeric_prefix_option(body, "\\ba"))
        {
            has_option = true;
            body = rest.trim_start();
        } else if let Some(rest) = consume_eq_prefix_switch(body, "\\li") {
            has_option = true;
            body = rest.trim_start();
        } else {
            break;
        }
    }
    let Some(inner) = take_eq_enclosed_operand(body) else {
        return false;
    };
    has_option && (inner.trim().is_empty() || eq_operand_text(inner, depth).is_some())
}

fn eq_array_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = strip_ascii_switch_prefix(expression, "\\a")?.trim_start();
    let mut columns = 1usize;
    loop {
        if let Some(rest) = consume_eq_prefix_switch(body, "\\al")
            .or_else(|| consume_eq_prefix_switch(body, "\\ac"))
            .or_else(|| consume_eq_prefix_switch(body, "\\ar"))
        {
            body = rest.trim_start();
        } else if let Some((value, rest)) = consume_eq_numeric_prefix_option(body, "\\co") {
            columns = eq_column_count(value)?;
            body = rest.trim_start();
        } else if let Some((_value, rest)) = consume_eq_numeric_prefix_option(body, "\\vs")
            .or_else(|| consume_eq_numeric_prefix_option(body, "\\hs"))
        {
            body = rest.trim_start();
        } else {
            break;
        }
    }
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let operands = split_eq_list_operands(inner)?;
    let mut cells = Vec::with_capacity(operands.len());
    for operand in operands {
        cells.push(eq_operand_text(operand, depth)?);
    }
    Some(
        cells
            .chunks(columns)
            .map(|row| row.join("\t"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn eq_fraction_text(expression: &str, depth: usize) -> Option<String> {
    let body = strip_ascii_switch_prefix(expression, "\\f")?;
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let (numerator, denominator) = split_eq_fraction_operands(inner)?;
    Some(format!(
        "{}/{}",
        eq_operand_text(numerator, depth)?,
        eq_operand_text(denominator, depth)?
    ))
}

fn eq_radical_text(expression: &str, depth: usize) -> Option<String> {
    let body = strip_ascii_switch_prefix(expression, "\\r")?;
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let operands = split_eq_radical_operands(inner)?;
    let text = match operands {
        (radicand, None) => format!("√{}", eq_operand_text(radicand, depth)?),
        (degree, Some(radicand)) => {
            format!(
                "{}√{}",
                eq_operand_text(degree, depth)?,
                eq_operand_text(radicand, depth)?
            )
        }
    };
    Some(text)
}

fn eq_script_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = expression.trim_start();
    let mut text = String::new();
    loop {
        let rest = strip_ascii_switch_prefix(body, "\\s")?;
        let (segment, remaining) = eq_script_segment(rest.trim_start(), depth)?;
        text.push_str(&segment);
        body = remaining.trim_start();
        if body.is_empty() {
            return Some(text);
        }
    }
}

fn supports_eq_script_syntax(expression: &str, depth: usize) -> bool {
    let mut body = expression.trim_start();
    loop {
        let Some(rest) = strip_ascii_switch_prefix(body, "\\s") else {
            return false;
        };
        let Some(remaining) = eq_script_syntax_segment(rest.trim_start(), depth) else {
            return false;
        };
        body = remaining.trim_start();
        if body.is_empty() {
            return true;
        }
    }
}

fn eq_script_syntax_segment(mut body: &str, depth: usize) -> Option<&str> {
    let mut saw_option = false;
    loop {
        if body.is_empty() || consume_eq_prefix_switch(body, "\\s").is_some() {
            return saw_option.then_some(body);
        }
        if let Some(rest) = consume_eq_script_syntax_option(body, "\\up", false, depth)
            .or_else(|| consume_eq_script_syntax_option(body, "\\do", false, depth))
            .or_else(|| consume_eq_script_syntax_option(body, "\\ai", true, depth))
            .or_else(|| consume_eq_script_syntax_option(body, "\\di", true, depth))
        {
            body = rest.trim_start();
            saw_option = true;
            continue;
        }
        return None;
    }
}

fn consume_eq_script_syntax_option<'a>(
    value: &'a str,
    option: &str,
    allow_empty: bool,
    depth: usize,
) -> Option<&'a str> {
    let (_points, rest) = consume_eq_numeric_prefix_option(value, option)?;
    let (operand, rest) = take_eq_parenthesized_operand(rest)?;
    if operand.trim().is_empty() {
        return allow_empty.then_some(rest);
    }
    eq_operand_text(operand, depth)?;
    Some(rest)
}

fn eq_script_segment(mut body: &str, depth: usize) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut saw_option = false;
    loop {
        if body.is_empty() || consume_eq_prefix_switch(body, "\\s").is_some() {
            return saw_option.then_some((text, body));
        }
        if let Some((marker, segment, rest)) = consume_eq_script_visible_option(body, "\\up", '^')
            .or_else(|| consume_eq_script_visible_option(body, "\\do", '_'))
        {
            text.push_str(&eq_script_marker(marker, eq_operand_text(segment, depth)?));
            body = rest.trim_start();
            saw_option = true;
            continue;
        }
        if let Some((segment, rest)) = consume_eq_script_layout_option(body, "\\ai")
            .or_else(|| consume_eq_script_layout_option(body, "\\di"))
        {
            if !segment.trim().is_empty() {
                text.push_str(&eq_operand_text(segment, depth)?);
            }
            saw_option = true;
            body = rest.trim_start();
            continue;
        }
        return None;
    }
}

fn consume_eq_script_visible_option<'a>(
    value: &'a str,
    option: &str,
    marker: char,
) -> Option<(char, &'a str, &'a str)> {
    let (_points, rest) = consume_eq_numeric_prefix_option(value, option)?;
    let (operand, rest) = take_eq_parenthesized_operand(rest)?;
    Some((marker, operand, rest))
}

fn consume_eq_script_layout_option<'a>(value: &'a str, option: &str) -> Option<(&'a str, &'a str)> {
    let (_points, rest) = consume_eq_numeric_prefix_option(value, option)?;
    let (operand, rest) = take_eq_parenthesized_operand(rest)?;
    Some((operand, rest))
}

fn eq_script_marker(marker: char, text: String) -> String {
    if text.chars().count() == 1 {
        format!("{marker}{text}")
    } else {
        format!("{marker}{{{text}}}")
    }
}

fn eq_integral_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = strip_ascii_switch_prefix(expression, "\\i")?.trim_start();
    let mut symbol = '∫';
    loop {
        if let Some(rest) = consume_eq_prefix_switch(body, "\\su") {
            symbol = 'Σ';
            body = rest.trim_start();
        } else if let Some(rest) = consume_eq_prefix_switch(body, "\\pr") {
            symbol = 'Π';
            body = rest.trim_start();
        } else if let Some(rest) = consume_eq_prefix_switch(body, "\\in") {
            body = rest.trim_start();
        } else if let Some((ch, rest)) = consume_eq_bracket_option(body, "\\fc")
            .or_else(|| consume_eq_bracket_option(body, "\\vc"))
        {
            symbol = ch;
            body = rest.trim_start();
        } else {
            break;
        }
    }
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let operands = split_eq_list_operands(inner)?;
    if operands.len() != 3 {
        return None;
    }
    let lower = eq_operand_text(operands[0], depth)?;
    let upper = eq_operand_text(operands[1], depth)?;
    let integrand = eq_operand_text(operands[2], depth)?;
    Some(format!(
        "{}_{}^{} {}",
        symbol,
        eq_limit_text(lower),
        eq_limit_text(upper),
        integrand
    ))
}

fn eq_limit_text(text: String) -> String {
    if text.chars().count() == 1 {
        text
    } else {
        format!("{{{text}}}")
    }
}

fn eq_overstrike_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = strip_ascii_switch_prefix(expression, "\\o")?.trim_start();
    while let Some(rest) = consume_eq_prefix_switch(body, "\\al")
        .or_else(|| consume_eq_prefix_switch(body, "\\ac"))
        .or_else(|| consume_eq_prefix_switch(body, "\\ar"))
    {
        body = rest.trim_start();
    }
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let operands = split_eq_list_operands(inner)?;
    let mut text = String::new();
    for operand in operands {
        text.push_str(&eq_operand_text(operand, depth)?);
    }
    (!text.is_empty()).then_some(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EqBracketPair {
    left: char,
    right: char,
}

fn eq_bracket_text(expression: &str, depth: usize) -> Option<String> {
    let mut body = strip_ascii_switch_prefix(expression, "\\b")?.trim_start();
    let mut brackets = EqBracketPair {
        left: '(',
        right: ')',
    };
    loop {
        if let Some((ch, rest)) = consume_eq_bracket_option(body, "\\bc") {
            brackets = eq_matching_brackets(ch);
            body = rest.trim_start();
        } else if let Some((ch, rest)) = consume_eq_bracket_option(body, "\\lc") {
            brackets.left = ch;
            body = rest.trim_start();
        } else if let Some((ch, rest)) = consume_eq_bracket_option(body, "\\rc") {
            brackets.right = ch;
            body = rest.trim_start();
        } else {
            break;
        }
    }
    let inner = take_eq_enclosed_operand(body)?;
    Some(format!(
        "{}{}{}",
        brackets.left,
        eq_operand_text(inner, depth)?,
        brackets.right
    ))
}

fn eq_box_text(expression: &str, depth: usize) -> Option<String> {
    let inner = eq_enclosed_operand_with_prefix_switches(
        expression,
        "\\x",
        &["\\to", "\\bo", "\\le", "\\ri"],
    )?;
    eq_operand_text(inner, depth)
}

fn eq_list_text(expression: &str, depth: usize) -> Option<String> {
    let body = strip_ascii_switch_prefix(expression, "\\l")?.trim_start();
    let inner = body.strip_prefix('(')?.strip_suffix(')')?;
    let operands = split_eq_list_operands(inner)?;
    let mut parts = Vec::with_capacity(operands.len());
    for operand in operands {
        parts.push(eq_operand_text(operand, depth)?);
    }
    (!parts.is_empty()).then_some(parts.join(","))
}

fn consume_eq_bracket_option<'a>(value: &'a str, option: &str) -> Option<(char, &'a str)> {
    let rest = strip_ascii_switch_prefix(value, option)?;
    consume_eq_bracket_char(rest)
}

fn consume_eq_bracket_char(value: &str) -> Option<(char, &str)> {
    let rest = value.trim_start();
    let rest = rest.strip_prefix('\\').unwrap_or(rest);
    let ch = rest.chars().next()?;
    if ch.is_whitespace() {
        return None;
    }
    Some((ch, &rest[ch.len_utf8()..]))
}

fn eq_matching_brackets(ch: char) -> EqBracketPair {
    match ch {
        '{' => EqBracketPair {
            left: '{',
            right: '}',
        },
        '[' => EqBracketPair {
            left: '[',
            right: ']',
        },
        '(' => EqBracketPair {
            left: '(',
            right: ')',
        },
        '<' => EqBracketPair {
            left: '<',
            right: '>',
        },
        _ => EqBracketPair {
            left: ch,
            right: ch,
        },
    }
}

fn eq_enclosed_operand_with_prefix_switches<'a>(
    expression: &'a str,
    switch: &str,
    options: &[&str],
) -> Option<&'a str> {
    let mut body = strip_ascii_switch_prefix(expression, switch)?.trim_start();
    loop {
        let mut consumed = false;
        for option in options {
            if let Some(rest) = consume_eq_prefix_switch(body, option) {
                body = rest.trim_start();
                consumed = true;
                break;
            }
        }
        if !consumed {
            break;
        }
    }
    take_eq_enclosed_operand(body)
}

fn eq_column_count(value: f32) -> Option<usize> {
    (value.fract() == 0.0 && value >= 1.0 && value <= usize::MAX as f32).then_some(value as usize)
}

fn eq_operand_text(operand: &str, depth: usize) -> Option<String> {
    let operand = operand.trim();
    if operand.is_empty() {
        return None;
    }
    let text = unquote_field_text(operand);
    if depth < MAX_FIELD_EXPRESSION_DEPTH {
        if let Some(nested) = eq_display_text(&text, depth + 1) {
            return Some(format!("({nested})"));
        }
    }
    // A nested layout starts with an unescaped switch, which is not a literal. One past
    // the limit therefore fails here and makes the whole field unsupported.
    let text = unescape_eq_literal_operand(&text)?;
    (!text.is_empty()).then_some(text)
}

fn unescape_eq_literal_operand(operand: &str) -> Option<String> {
    let mut out = String::with_capacity(operand.len());
    let mut chars = operand.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next()? {
            ',' => out.push(','),
            ';' => out.push(';'),
            '(' => out.push('('),
            ')' => out.push(')'),
            '\\' => out.push('\\'),
            _ => return None,
        }
    }
    Some(out)
}

fn computed_symbol_result(instruction: &str) -> Option<String> {
    let spec = symbol_field_syntax(instruction)?;
    let font = spec.font.as_deref();
    let text = if spec.unicode {
        char::from_u32(spec.code)?.to_string()
    } else if let Some(font) = font
        .and_then(SymbolFont::named)
        .filter(|font| font.has_table())
    {
        font.to_unicode(symbols::private_use(spec.code)?)?
            .to_string()
    } else {
        ansi_char(spec.code)?.to_string()
    };
    Some(apply_field_text_format(text, spec.text_format))
}

/// The character shown by `w:sym`. A symbol-font code without a known Unicode
/// equivalent stays in the private-use range, where it is reported as unmapped,
/// instead of vanishing or turning into an unrelated letter.
pub(crate) fn computed_run_symbol_char(font: Option<&str>, value: &str) -> Option<char> {
    let code = run_symbol_code(value)?;
    let Some(font) = font.and_then(SymbolFont::named) else {
        return char::from_u32(code);
    };
    let ch = symbols::private_use(code)?;
    Some(font.to_unicode(ch).unwrap_or(ch))
}

fn run_symbol_code(value: &str) -> Option<u32> {
    let value = value.trim();
    let hex = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    (!hex.is_empty() && hex.chars().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

fn ansi_char(code: u32) -> Option<char> {
    match code {
        0x80 => Some('\u{20AC}'),
        0x82 => Some('\u{201A}'),
        0x83 => Some('\u{0192}'),
        0x84 => Some('\u{201E}'),
        0x85 => Some('\u{2026}'),
        0x86 => Some('\u{2020}'),
        0x87 => Some('\u{2021}'),
        0x88 => Some('\u{02C6}'),
        0x89 => Some('\u{2030}'),
        0x8A => Some('\u{0160}'),
        0x8B => Some('\u{2039}'),
        0x8C => Some('\u{0152}'),
        0x8E => Some('\u{017D}'),
        0x91 => Some('\u{2018}'),
        0x92 => Some('\u{2019}'),
        0x93 => Some('\u{201C}'),
        0x94 => Some('\u{201D}'),
        0x95 => Some('\u{2022}'),
        0x96 => Some('\u{2013}'),
        0x97 => Some('\u{2014}'),
        0x98 => Some('\u{02DC}'),
        0x99 => Some('\u{2122}'),
        0x9A => Some('\u{0161}'),
        0x9B => Some('\u{203A}'),
        0x9C => Some('\u{0153}'),
        0x9E => Some('\u{017E}'),
        0x9F => Some('\u{0178}'),
        _ => char::from_u32(code),
    }
}
