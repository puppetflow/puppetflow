use laravel::stream::{BoxStream, StreamExt, try_stream};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::models::DataTableColumn;

pub const FORMATS: [&str; 3] = ["csv", "json", "xml"];

pub fn content_type(format: &str) -> &'static str {
    match format {
        "csv" => "text/csv; charset=UTF-8",
        "json" => "application/json; charset=UTF-8",
        _ => "application/xml; charset=UTF-8",
    }
}

/// The download name: the table name as an ASCII slug, or `data-table-{id}` when nothing remains.
pub fn filename(table_name: &str, table_id: &str, format: &str) -> String {
    let slug = slug(table_name);
    let base = if slug.is_empty() {
        format!("data-table-{table_id}")
    } else {
        slug
    };

    format!("{base}.{format}")
}

fn slug(value: &str) -> String {
    let ascii: String = value
        .replace('_', "-")
        .replace('@', "-at-")
        .nfkd()
        .filter(char::is_ascii)
        .collect::<String>()
        .to_lowercase();

    let mut slug = String::with_capacity(ascii.len());
    let mut separates = false;
    for char in ascii.chars() {
        if char.is_ascii_alphanumeric() {
            if separates && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(char);
            separates = false;
        } else if char == '-' || char.is_ascii_whitespace() {
            separates = true;
        }
    }

    slug
}

/// The export file, written as the rows (keyed by column ID) are read.
pub fn write(
    format: &str,
    rows: BoxStream<'static, laravel::Result<Value>>,
    columns: Vec<DataTableColumn>,
    table_name: String,
) -> BoxStream<'static, laravel::Result<String>> {
    let format = format.to_owned();

    try_stream! {
        let mut rows = rows;
        match format.as_str() {
            "csv" => {
                let mut headers = vec!["id".to_owned()];
                headers.extend(columns.iter().map(|column| column.name.clone()));
                headers.extend(["created_at".to_owned(), "updated_at".to_owned()]);
                yield csv_line(headers.iter().map(String::as_str));

                while let Some(row) = rows.next().await {
                    let record = export_record(&row?, &columns);
                    let fields: Vec<String> = record.values().map(scalar).collect();
                    yield csv_line(fields.iter().map(String::as_str));
                }
            }
            "json" => {
                yield "[".to_owned();
                let mut first = true;
                while let Some(row) = rows.next().await {
                    let record = export_record(&row?, &columns);
                    let mut chunk = if first { String::new() } else { ",".to_owned() };
                    chunk.push_str(&serde_json::to_string(&record)?);
                    first = false;
                    yield chunk;
                }
                yield "]".to_owned();
            }
            _ => {
                yield format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><table name=\"{}\"><rows>",
                    xml(&table_name)
                );
                while let Some(row) = rows.next().await {
                    let mut chunk = "<row>".to_owned();
                    for (name, value) in export_record(&row?, &columns) {
                        chunk.push_str(&format!("<field name=\"{}\"", xml(&name)));
                        if value.is_null() {
                            chunk.push_str(" null=\"true\"/>");
                        } else {
                            chunk.push_str(&format!(">{}</field>", xml(&scalar(&value))));
                        }
                    }
                    chunk.push_str("</row>");
                    yield chunk;
                }
                yield "</rows></table>".to_owned();
            }
        }
    }
    .boxed()
}

fn export_record(row: &Value, columns: &[DataTableColumn]) -> Map<String, Value> {
    let mut record = Map::new();
    record.insert("id".to_owned(), row.get("id").cloned().unwrap_or(Value::Null));
    for column in columns {
        let value = row
            .get("values")
            .and_then(|values| values.get(&column.id))
            .cloned()
            .unwrap_or(Value::Null);
        record.insert(column.name.clone(), value);
    }
    record.insert(
        "created_at".to_owned(),
        row.get("created_at").cloned().unwrap_or(Value::Null),
    );
    record.insert(
        "updated_at".to_owned(),
        row.get("updated_at").cloned().unwrap_or(Value::Null),
    );

    record
}

/// A value as text: booleans as `true`/`false`, `null` as empty, numbers as PHP prints them.
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(value), _, _) => value.to_string(),
            (_, Some(value), _) => value.to_string(),
            (_, _, Some(value)) => php_float(value),
            _ => number.to_string(),
        },
        Value::String(value) => value.clone(),
        other => other.to_string(),
    }
}

fn php_float(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "INF" } else { "-INF" }.to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    let text = value.to_string();
    if value.abs() >= 1e15 || (value != 0.0 && value.abs() < 1e-4) {
        let exponent = format!("{value:E}");
        if let Some((mantissa, power)) = exponent.split_once('E') {
            let mantissa = if mantissa.contains('.') {
                mantissa.to_owned()
            } else {
                format!("{mantissa}.0")
            };
            let sign = if power.starts_with('-') { "-" } else { "+" };
            return format!("{mantissa}E{sign}{}", power.trim_start_matches('-'));
        }
    }

    text
}

/// One CSV line as PHP's `fputcsv` writes it: `,` separated, `"` enclosed, `\` escape.
fn csv_line<'a>(fields: impl Iterator<Item = &'a str>) -> String {
    let mut line = String::new();
    for (index, field) in fields.enumerate() {
        if index > 0 {
            line.push(',');
        }
        let quoted = field
            .chars()
            .any(|char| matches!(char, ',' | '"' | '\\' | '\n' | '\r' | '\t' | ' '));
        if !quoted {
            line.push_str(field);
            continue;
        }

        line.push('"');
        let mut escaped = false;
        for char in field.chars() {
            if escaped {
                escaped = false;
            } else if char == '\\' {
                escaped = true;
            } else if char == '"' {
                line.push('"');
            }
            line.push(char);
        }
        line.push('"');
    }
    line.push('\n');

    line
}

fn xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for char in value.chars() {
        match char {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(char),
        }
    }

    escaped
}
