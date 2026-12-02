use laravel::validation::InvalidInput;

const RESERVED: [&str; 70] = [
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "$",
    "$page",
    "$input",
    "$nodes",
    "$run",
    "$runRoot",
    "$output",
    "$context",
    "$json",
    "$loop",
    "$capture",
    "$vars",
    "$totp",
    "$userOutput",
    "$renderExpression",
    "$keyboardSpeed",
    "$now",
    "$today",
    "$if",
    "$ifEmpty",
    "$max",
    "$min",
    "$sortDates",
    "$parseDates",
    "$currentDate",
    "$currentDateMinusOneMonth",
    "$currentDatePlusOneMonth",
    "$matchSequence",
    "$viewportWidth",
    "$viewportHeight",
];

/// The comma-separated argument names of a snippet, which must be distinct JavaScript identifiers.
pub fn validate(args: &str) -> laravel::Result<Vec<String>> {
    if trim(args).is_empty() {
        return Ok(Vec::new());
    }

    let arguments: Vec<String> = args.split(',').map(|argument| trim(argument).to_owned()).collect();
    if arguments.iter().any(String::is_empty) {
        return Err(invalid("Snippet arguments cannot contain empty entries."));
    }
    let has_duplicates = arguments
        .iter()
        .enumerate()
        .any(|(index, argument)| arguments[..index].contains(argument));
    if has_duplicates {
        return Err(invalid("Snippet arguments must be unique."));
    }

    for argument in &arguments {
        if !is_identifier(argument)
            || RESERVED.contains(&argument.as_str())
            || argument.starts_with("__pf")
            || argument.starts_with("nodeResult")
        {
            return Err(invalid(
                "Snippet arguments must be JavaScript identifiers and cannot use reserved runtime names.",
            ));
        }
    }

    Ok(arguments)
}

fn is_identifier(value: &str) -> bool {
    let value = value.strip_suffix('\n').unwrap_or(value);
    let mut bytes = value.bytes();

    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_' || first == b'$')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$')
}

fn trim(value: &str) -> &str {
    crate::support::coerce::trim(value)
}

fn invalid(message: &str) -> laravel::Error {
    InvalidInput::new().with("args", message).into()
}
