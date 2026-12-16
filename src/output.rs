use clap::ValueEnum;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Json,
    Text,
    Table,
}

pub fn render(value: &Value, format: OutputFormat) -> String {
    match format {
        OutputFormat::Json => json(value),
        OutputFormat::Text => {
            let mut lines = Vec::new();
            text(value, &mut lines);
            lines.join("\n")
        }
        OutputFormat::Table => {
            let mut lines = Vec::new();
            table(value, None, &mut lines);
            lines.join("\n")
        }
    }
}

pub fn json(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("a JSON value serializes")
}

fn is_scalar(value: &Value) -> bool {
    !matches!(value, Value::Array(_) | Value::Object(_))
}

fn scalar(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(string) => string.clone(),
        other => other.to_string(),
    }
}

/// Scalars of an object or a list go on one tab-separated line; nested lists
/// and objects follow on their own lines.
fn text(value: &Value, lines: &mut Vec<String>) {
    let children: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => map.values().collect(),
        other => {
            lines.push(scalar(other));
            return;
        }
    };
    let scalars: Vec<String> = children
        .iter()
        .filter(|child| is_scalar(child))
        .map(|child| scalar(child))
        .collect();
    if !scalars.is_empty() {
        lines.push(scalars.join("\t"));
    }
    for child in children.into_iter().filter(|child| !is_scalar(child)) {
        text(child, lines);
    }
}

fn width(cell: &str) -> usize {
    UnicodeWidthStr::width(cell)
}

fn cell_lines(cell: &str) -> Vec<String> {
    cell.replace("\r\n", "\n")
        .split(['\n', '\r'])
        // Raw tabs and control bytes make terminal column widths unstable.
        .map(|line| {
            let mut escaped = String::with_capacity(line.len());
            for ch in line.chars() {
                if ch.is_control() {
                    escaped.extend(ch.escape_default());
                } else {
                    escaped.push(ch);
                }
            }
            escaped
        })
        .collect()
}

fn grid(title: Option<&str>, header: Option<Vec<String>>, rows: Vec<Vec<String>>) -> Vec<String> {
    let columns = header
        .as_ref()
        .map(Vec::len)
        .into_iter()
        .chain(rows.iter().map(Vec::len))
        .max()
        .unwrap_or(0)
        .max(usize::from(title.is_some()));
    let split_row =
        |row: &[String]| -> Vec<Vec<String>> { row.iter().map(|cell| cell_lines(cell)).collect() };
    let header_lines = header.as_deref().map(split_row);
    let row_lines: Vec<Vec<Vec<String>>> = rows.iter().map(|row| split_row(row)).collect();
    let mut widths = vec![0; columns];
    for row in header_lines.iter().chain(row_lines.iter()) {
        for (index, cell) in row.iter().enumerate() {
            for part in cell {
                widths[index] = widths[index].max(width(part));
            }
        }
    }
    let title_parts = title.map(cell_lines);
    if let (Some(parts), Some(last)) = (&title_parts, widths.last().copied()) {
        let title_width = parts.iter().map(|part| width(part)).max().unwrap_or(0);
        let row_width = widths.iter().sum::<usize>() + 3 * columns - 1;
        widths[columns - 1] = last + title_width.saturating_sub(row_width);
    }
    let border = format!(
        "+{}+",
        widths
            .iter()
            .map(|width| "-".repeat(width + 2))
            .collect::<Vec<_>>()
            .join("+")
    );
    let push_row = |row: &[Vec<String>], out: &mut Vec<String>| {
        let height = row.iter().map(Vec::len).max().unwrap_or(1).max(1);
        for line_index in 0..height {
            let cells: Vec<String> = widths
                .iter()
                .enumerate()
                .map(|(index, width)| {
                    let cell = row
                        .get(index)
                        .and_then(|parts| parts.get(line_index))
                        .map(String::as_str)
                        .unwrap_or("");
                    format!(" {cell}{} ", " ".repeat(width - self::width(cell)))
                })
                .collect();
            out.push(format!("|{}|", cells.join("|")));
        }
    };
    let mut lines = Vec::new();
    if let Some(title_parts) = title_parts {
        let box_inner = width(&border) - 2;
        lines.push(format!("+{}+", "-".repeat(box_inner)));
        for part in title_parts {
            let pad = box_inner.saturating_sub(width(&part));
            lines.push(format!(
                "|{}{part}{}|",
                " ".repeat(pad / 2),
                " ".repeat(pad - pad / 2)
            ));
        }
    }
    lines.push(border.clone());
    if let Some(header) = &header_lines {
        push_row(header, &mut lines);
        lines.push(border.clone());
    }
    for row in &row_lines {
        push_row(row, &mut lines);
    }
    lines.push(border);
    lines
}

/// A list of objects becomes one table with a column per key; an object
/// becomes a key-value table followed by a table per nested value.
fn table(value: &Value, title: Option<&str>, lines: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let rows: Vec<Vec<String>> = map
                .iter()
                .filter(|(_, value)| is_scalar(value))
                .map(|(key, value)| vec![key.clone(), scalar(value)])
                .collect();
            if !rows.is_empty() {
                lines.extend(grid(title, None, rows));
            }
            for (key, value) in map.iter().filter(|(_, value)| !is_scalar(value)) {
                table(value, Some(key), lines);
            }
        }
        Value::Array(items) if items.iter().all(|item| item.is_object()) => {
            let mut header: Vec<String> = Vec::new();
            for item in items {
                for key in item.as_object().into_iter().flat_map(|map| map.keys()) {
                    if !header.contains(key) {
                        header.push(key.clone());
                    }
                }
            }
            let rows = items
                .iter()
                .map(|item| {
                    header
                        .iter()
                        .map(|key| item.get(key).map(scalar).unwrap_or_default())
                        .collect()
                })
                .collect();
            lines.extend(grid(title, (!header.is_empty()).then_some(header), rows));
        }
        Value::Array(items) => {
            let rows = items.iter().map(|item| vec![scalar(item)]).collect();
            lines.extend(grid(title, None, rows));
        }
        other => lines.extend(grid(title, None, vec![vec![scalar(other)]])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_puts_scalars_on_one_line() {
        let value = json!({"SourceLanguageCode": null, "TargetLanguageCode": "en", "TranslatedText": "Hello"});
        assert_eq!(render(&value, OutputFormat::Text), "None\ten\tHello");
    }

    #[test]
    fn text_puts_each_list_item_on_its_own_line() {
        let value = json!({"Languages": [
            {"LanguageCode": "ja", "LanguageName": "Japanese"},
            {"LanguageCode": "en", "LanguageName": "English"},
        ]});
        assert_eq!(
            render(&value, OutputFormat::Text),
            "ja\tJapanese\nen\tEnglish"
        );
    }

    #[test]
    fn table_has_a_column_per_key() {
        let value = json!({"Languages": [{"LanguageCode": "ja", "LanguageName": "Japanese"}]});
        assert_eq!(
            render(&value, OutputFormat::Table),
            [
                "+-----------------------------+",
                "|          Languages          |",
                "+--------------+--------------+",
                "| LanguageCode | LanguageName |",
                "+--------------+--------------+",
                "| ja           | Japanese     |",
                "+--------------+--------------+",
            ]
            .join("\n")
        );
    }

    #[test]
    fn table_pads_full_width_characters() {
        let value = json!({"TranslatedText": "今日は"});
        let rendered = render(&value, OutputFormat::Table);
        let widths: Vec<usize> = rendered
            .lines()
            .map(unicode_width::UnicodeWidthStr::width)
            .collect();
        assert!(!widths.is_empty());
        assert!(
            widths.iter().all(|&line_width| line_width == widths[0]),
            "lines had uneven display widths {widths:?}:\n{rendered}"
        );
    }

    #[test]
    fn table_splits_multiline_values() {
        let value = json!({"TranslatedText": "Hello\n今日は"});
        let rendered = render(&value, OutputFormat::Table);
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines.len(),
            4,
            "expected top border, 2 content lines, bottom border:\n{rendered}"
        );
        let widths: Vec<usize> = lines
            .iter()
            .map(|line| unicode_width::UnicodeWidthStr::width(*line))
            .collect();
        assert!(
            widths.iter().all(|&line_width| line_width == widths[0]),
            "lines had uneven display widths {widths:?}:\n{rendered}"
        );
    }

    #[test]
    fn table_escapes_control_characters_without_changing_json() {
        let value = json!({"TranslatedText": "次\t行\u{1b}"});
        let rendered = render(&value, OutputFormat::Table);
        assert!(rendered.contains(r"次\t行\u{1b}"));
        assert!(!rendered.contains('\t'));
        assert!(!rendered.contains('\x1b'));
        assert_eq!(
            serde_json::from_str::<Value>(&render(&value, OutputFormat::Json)).unwrap(),
            value
        );
    }

    #[test]
    fn table_width_includes_a_title_longer_than_the_rows() {
        for value in [
            json!({"A much longer title": [{"a": "b"}]}),
            json!({"A much longer title": []}),
        ] {
            let rendered = render(&value, OutputFormat::Table);
            let lines: Vec<_> = rendered.lines().map(width).collect();
            assert!(lines.len() >= 3);
            assert!(lines.iter().all(|line| *line == lines[0]));
        }
    }
}
