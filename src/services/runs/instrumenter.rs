use std::sync::LazyLock;

use regex::bytes::Regex;

const TRIMMED: &[u8] = b" \t\n\r\0\x0B";

static FLOW_FUNCTION: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:async\s+)?function\s+(?:run|terminate)\s*\("));
static EXISTING_MARKER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*__nopRunLine\(\d+\);\s*$"));
static CONTROL_OPEN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:if|for|while)\s*\("));
static ENDS_WITH_OPERATOR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:&&|\|\||\?\?|[+\-*/%^&|]|={1,3}|!==?|<=?|>=?|=>|\?|:|\.|,|\bin\b|\bof\b|\binstanceof\b|\btypeof\b|\bnew\b|\breturn\b|\bawait\b)$",
    )
});
static CONTINUATION: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:\.|\?|:|&&|\|\||[+\-*/%]=?\s|=>|,|\)|\])"));
static BRACELESS_CONTROL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:if|for|while)\s*\([^()]*(?:\([^()]*\)[^()]*)*\)\s*$"));
static ELSE_OR_DO: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:^|\W)(?:else|do)\s*$"));
static NOT_A_STATEMENT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(?:\}|\{|\)|\]|else\b|catch\b|finally\b|case\b|default\b)"));
static KEYWORD_STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^(await|return|const|let|var|if|for|while|throw|try|switch|break|continue|delete|void)\b")
});
static ASSIGNMENT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[\w$.\[\]]+\s*(?:=(?:[^=]|$)|\+=|-=|\*=|/=|\?\?=|\|\|=|&&=|\+\+|--)"));
static CALL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:await\s+)?[\w$.\[\]]+\s*\("));
static FUNCTION_KEYWORD: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:async\s+)?function\b"));
static ARROW_BLOCK: LazyLock<Regex> = LazyLock::new(|| pattern(r"=>\s*\{"));
static INDENT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*"));

fn pattern(source: &str) -> Regex {
    Regex::new(&format!("(?-u){source}")).expect("valid instrumenter pattern")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Template {
    Literal,
    Interpolation,
}

/// Inserts a `__nopRunLine(n);` marker before each statement of the flow's `run`/`terminate`
/// functions, so the runtime can report the line being executed.
pub fn instrument(code: Option<String>) -> Option<String> {
    let code = code?;
    if code.is_empty() {
        return Some(code);
    }

    // Visual flow snapshots are already instrumented by the nodal compiler.
    if code.contains("// Nodal graph snapshot:") && code.contains("__nopRunLine(") {
        return Some(code);
    }

    Some(Instrumenter::default().run(&code))
}

#[derive(Default)]
struct Instrumenter {
    in_block_comment: bool,
    template_stack: Vec<Template>,
}

impl Instrumenter {
    fn run(&mut self, code: &str) -> String {
        let mut output: Vec<String> = Vec::new();
        let mut in_flow_function = false;
        let mut brace_depth: i64 = 0;
        let mut expr_depth: i64 = 0;
        let mut nested_function_depth: Option<i64> = None;
        let mut pending_control_header = false;
        let mut open_expr_is_control_header = false;
        let mut prev_ends_with_operator = false;
        let mut pending_existing_marker = false;

        for (index, line) in split_lines(code).into_iter().enumerate() {
            let started_inside_non_code = self.is_inside_non_code();
            let stripped = self.strip_non_code(line.as_bytes());

            let opens = count(&stripped, b'{');
            let closes = count(&stripped, b'}');
            let paren_delta =
                count(&stripped, b'(') - count(&stripped, b')') + count(&stripped, b'[') - count(&stripped, b']');
            let expr_depth_after = (expr_depth + paren_delta).max(0);

            let starts_flow_function = !in_flow_function && FLOW_FUNCTION.is_match(&stripped);
            let starts_nested_function =
                !starts_flow_function && starts_nested_function_block(&stripped, in_flow_function, brace_depth);
            let inside_nested_function = nested_function_depth.is_some_and(|depth| brace_depth >= depth);
            let is_existing_marker = in_flow_function && EXISTING_MARKER.is_match(&stripped);

            let mark_line = in_flow_function
                && brace_depth > 0
                && expr_depth == 0
                && !started_inside_non_code
                && !inside_nested_function
                && !pending_control_header
                && !prev_ends_with_operator
                && !is_existing_marker
                && !pending_existing_marker
                && !is_continuation_line(&stripped)
                && should_mark_code_line(&stripped);

            if mark_line {
                output.push(format!("{}__nopRunLine({});", indent(line), index + 1));
            }

            output.push(line.to_owned());

            if starts_flow_function {
                in_flow_function = true;
            }

            let blank = trim(&stripped).is_empty();
            if is_existing_marker {
                pending_existing_marker = true;
            } else if pending_existing_marker && !blank {
                pending_existing_marker = false;
            }

            if in_flow_function && !blank {
                prev_ends_with_operator = ends_with_operator(&stripped);
            }

            if in_flow_function && !started_inside_non_code && !blank {
                if expr_depth == 0 && expr_depth_after > 0 {
                    open_expr_is_control_header = !starts_flow_function && CONTROL_OPEN.is_match(&stripped);
                } else if expr_depth > 0 && expr_depth_after == 0 {
                    // A multi-line control header without an opening brace makes the next
                    // statement its body.
                    pending_control_header = open_expr_is_control_header && !rtrim(&stripped).ends_with(b"{");
                    open_expr_is_control_header = false;
                } else if expr_depth_after == 0 {
                    pending_control_header = ends_with_braceless_control_header(&stripped);
                }
            }

            if starts_nested_function {
                let function_depth = brace_depth + opens - closes;
                if function_depth > brace_depth {
                    nested_function_depth = Some(function_depth);
                }
            }

            if in_flow_function {
                expr_depth = expr_depth_after;
                brace_depth += opens - closes;

                if nested_function_depth.is_some_and(|depth| brace_depth < depth) {
                    nested_function_depth = None;
                }

                if brace_depth <= 0 {
                    if starts_flow_function && opens == 0 {
                        // The function's `{` is on a later line.
                        brace_depth = 0;
                    } else {
                        in_flow_function = false;
                        brace_depth = 0;
                        expr_depth = 0;
                        nested_function_depth = None;
                        pending_control_header = false;
                        open_expr_is_control_header = false;
                        prev_ends_with_operator = false;
                        pending_existing_marker = false;
                    }
                }
            }
        }

        output.join("\n")
    }

    fn is_inside_non_code(&self) -> bool {
        self.in_block_comment || !self.template_stack.is_empty()
    }

    /// Blanks out strings, template literals and comments (delimiters included), carrying the
    /// multi-line state across lines.
    fn strip_non_code(&mut self, line: &[u8]) -> Vec<u8> {
        let mut result = Vec::with_capacity(line.len());
        let length = line.len();
        let mut i = 0;
        let mut in_line_comment = false;
        let mut string_delimiter: Option<u8> = None;

        while i < length {
            let char = line[i];
            let next = line.get(i + 1).copied();

            if in_line_comment {
                result.push(b' ');
                i += 1;
                continue;
            }

            if self.in_block_comment {
                if char == b'*' && next == Some(b'/') {
                    self.in_block_comment = false;
                    result.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                result.push(b' ');
                i += 1;
                continue;
            }

            if let Some(delimiter) = string_delimiter {
                if char == b'\\' {
                    result.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if char == delimiter {
                    string_delimiter = None;
                }
                result.push(b' ');
                i += 1;
                continue;
            }

            if self.template_stack.last() == Some(&Template::Literal) {
                if char == b'\\' {
                    result.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if char == b'`' {
                    self.template_stack.pop();
                    result.push(b' ');
                    i += 1;
                    continue;
                }
                if char == b'$' && next == Some(b'{') {
                    self.template_stack.push(Template::Interpolation);
                    result.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                result.push(b' ');
                i += 1;
                continue;
            }

            if char == b'/' && next == Some(b'/') {
                in_line_comment = true;
                result.extend_from_slice(b"  ");
                i += 2;
                continue;
            }
            if char == b'/' && next == Some(b'*') {
                self.in_block_comment = true;
                result.extend_from_slice(b"  ");
                i += 2;
                continue;
            }
            if char == b'\'' || char == b'"' {
                string_delimiter = Some(char);
                result.push(b' ');
                i += 1;
                continue;
            }
            if char == b'`' {
                self.template_stack.push(Template::Literal);
                result.push(b' ');
                i += 1;
                continue;
            }
            if char == b'}' && self.template_stack.last() == Some(&Template::Interpolation) {
                self.template_stack.pop();
                result.push(b' ');
                i += 1;
                continue;
            }

            result.push(char);
            i += 1;
        }

        result
    }
}

fn split_lines(code: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = code.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                lines.push(&code[start..i]);
                i += 2;
                start = i;
            }
            b'\n' | b'\r' | b'\x0B' | b'\x0C' => {
                lines.push(&code[start..i]);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    lines.push(&code[start..]);

    lines
}

fn count(haystack: &[u8], needle: u8) -> i64 {
    haystack.iter().filter(|byte| **byte == needle).count() as i64
}

fn trim(value: &[u8]) -> &[u8] {
    rtrim(ltrim(value))
}

fn ltrim(value: &[u8]) -> &[u8] {
    let start = value
        .iter()
        .position(|byte| !TRIMMED.contains(byte))
        .unwrap_or(value.len());
    &value[start..]
}

fn rtrim(value: &[u8]) -> &[u8] {
    let end = value
        .iter()
        .rposition(|byte| !TRIMMED.contains(byte))
        .map_or(0, |position| position + 1);
    &value[..end]
}

/// A trailing operator means the next line continues the same expression.
fn ends_with_operator(stripped: &[u8]) -> bool {
    let trimmed = rtrim(stripped);

    !trimmed.is_empty() && ENDS_WITH_OPERATOR.is_match(trimmed)
}

fn is_continuation_line(stripped: &[u8]) -> bool {
    let trimmed = trim(stripped);

    !trimmed.is_empty() && CONTINUATION.is_match(trimmed)
}

/// An `if (...)`, `else`, `for (...)`, `while (...)` or `do` header without `{`, whose body is
/// the next statement.
fn ends_with_braceless_control_header(stripped: &[u8]) -> bool {
    let trimmed = rtrim(stripped);
    if trimmed.is_empty() || trimmed.ends_with(b"{") || trimmed.ends_with(b";") || trimmed.ends_with(b"}") {
        return false;
    }

    BRACELESS_CONTROL.is_match(trimmed) || ELSE_OR_DO.is_match(trimmed)
}

fn should_mark_code_line(stripped: &[u8]) -> bool {
    let trimmed = trim(stripped);
    if trimmed.is_empty() || trimmed.starts_with(b"*") {
        return false;
    }
    if NOT_A_STATEMENT.is_match(trimmed) {
        return false;
    }

    KEYWORD_STATEMENT.is_match(trimmed) || ASSIGNMENT.is_match(trimmed) || CALL.is_match(trimmed)
}

fn starts_nested_function_block(stripped: &[u8], in_flow_function: bool, brace_depth: i64) -> bool {
    if !in_flow_function || brace_depth <= 0 || !stripped.contains(&b'{') {
        return false;
    }

    FUNCTION_KEYWORD.is_match(stripped) || ARROW_BLOCK.is_match(stripped)
}

fn indent(line: &str) -> &str {
    INDENT.find(line.as_bytes()).map_or("", |found| &line[..found.end()])
}
