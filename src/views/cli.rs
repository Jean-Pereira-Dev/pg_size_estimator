//! Text output for the terminal.

use crate::models::estimation::EstimationOutput;
use crate::services::physical_validator::ValidationSummary;
use crate::utils::format::bytes_human;
use serde_json::Value;

/// Render an estimate. Details ending in `_bytes` are shown in readable units.
pub fn estimation(out: &EstimationOutput) -> String {
    let mut text = format!("Object:      {}\n", out.object);
    if !out.object.starts_with("environment") {
        text += &format!(
            "Size:        {} ({} bytes)\nConfidence:  {}\n",
            bytes_human(out.estimated_size_bytes),
            out.estimated_size_bytes,
            out.confidence
        );
    }
    text += &format!("Notes:       {}\n", out.notes);
    if !out.assumptions.is_empty() {
        text += "Assumptions:\n";
        for a in &out.assumptions {
            text += &format!("  - {a}\n");
        }
    }
    if let Value::Object(details) = &out.details {
        if !details.is_empty() {
            text += "Details:\n";
            push_details(&mut text, details, 2);
        }
    }
    text
}

fn push_details(text: &mut String, details: &serde_json::Map<String, Value>, indent: usize) {
    let width = details.keys().map(String::len).max().unwrap_or(0);
    for (key, value) in details {
        let shown = match value {
            Value::Object(inner) => {
                *text += &format!("{:indent$}{key}:\n", "");
                push_details(text, inner, indent + 2);
                continue;
            }
            Value::Null => "-".to_string(),
            Value::String(s) => s.clone(),
            Value::Number(n) if key.ends_with("_bytes") && n.as_u64().is_some() => {
                bytes_human(n.as_u64().unwrap_or(0))
            }
            Value::Number(n) if n.is_f64() => format!("{:.1}", n.as_f64().unwrap_or(0.0)),
            other => other.to_string(),
        };
        *text += &format!("{:indent$}{key:width$}  {shown}\n", "");
    }
}

pub fn validation(summary: &ValidationSummary) -> String {
    let mut text = format!(
        "{:<30} {:>12} {:>12} {:>9}\n",
        "Case", "Estimated", "Actual", "Accuracy"
    );
    for r in &summary.results {
        text += &format!(
            "{:<30} {:>12} {:>12} {:>8.1}%{}\n",
            r.test_name,
            bytes_human(r.estimated_size),
            bytes_human(r.actual_size),
            r.accuracy_percentage,
            if r.passed { "" } else { "  FAILED" }
        );
    }
    text += &format!(
        "\n{} of {} cases passed, average accuracy {:.1}%\n",
        summary.passed_tests, summary.total_tests, summary.average_accuracy
    );
    text
}
