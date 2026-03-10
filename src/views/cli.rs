//! CLI view for printing estimation results and validation results.

use crate::models::estimation::EstimationOutput;
use crate::services::physical_validator::{ValidationResult, ValidationSummary};
use crate::utils::format::bytes_human;

pub struct CliView;

impl Default for CliView {
    fn default() -> Self {
        Self::new()
    }
}

impl CliView {
    pub fn new() -> Self {
        Self
    }

    pub fn print_estimation(&self, out: &EstimationOutput) {
        println!("Object: {}", out.object);
        println!(
            "Estimated Size: {} ({} bytes)",
            bytes_human(out.estimated_size_bytes),
            out.estimated_size_bytes
        );
        println!("Notes: {}", out.notes);
        if !out.details.is_null() {
            println!("Details:");
            if let Ok(pretty) = serde_json::to_string_pretty(&out.details) {
                println!("{}", pretty);
            } else {
                println!("{}", out.details);
            }
        }
    }

    pub fn print_validation_result(&self, result: &ValidationResult) {
        let status = if result.passed { " PASSED" } else { " FAILED" };
        println!("{} {}", status, result.test_name);
        println!(
            "  Estimated: {} ({} bytes)",
            bytes_human(result.estimated_size),
            result.estimated_size
        );
        println!(
            "  Actual:    {} ({} bytes)",
            bytes_human(result.actual_size),
            result.actual_size
        );
        println!("  Accuracy:  {:.1}%", result.accuracy_percentage);
        println!("  Error:     {:.1}%", result.error_percentage);
        println!("  Notes:     {}", result.notes);
        println!();
    }

    pub fn print_validation_summary(&self, summary: &ValidationSummary) {
        println!(" Validation Summary");
        println!("==================");
        println!("Total Tests: {}", summary.total_tests);
        println!("Passed:      {}", summary.passed_tests);
        println!(
            "Failed:      {}",
            summary.total_tests - summary.passed_tests
        );
        println!(
            "Success Rate: {:.1}%",
            (summary.passed_tests as f64 / summary.total_tests as f64) * 100.0
        );
        println!("Average Accuracy: {:.1}%", summary.average_accuracy);
        println!();

        for result in &summary.results {
            self.print_validation_result(result);
        }
    }
}
