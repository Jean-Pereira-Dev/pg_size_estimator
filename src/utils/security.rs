//! Security validation utilities for input sanitization and bounds checking.
//!
//! This module provides comprehensive security measures including:
//! - Input validation and sanitization
//! - Memory bounds checking
//! - SQL injection prevention
//! - Resource limit enforcement

use regex::Regex;
use std::collections::HashSet;

/// Maximum allowed length for various input types to prevent memory exhaustion
pub const MAX_IDENTIFIER_LEN: usize = 63; // PostgreSQL identifier limit
pub const MAX_SCHEMA_LEN: usize = 63;
pub const MAX_TABLE_LEN: usize = 63;
pub const MAX_COLUMN_LEN: usize = 63;
pub const MAX_TYPE_LEN: usize = 100;
pub const MAX_DSN_LEN: usize = 2048;
pub const MAX_HOST_LEN: usize = 253; // DNS hostname limit
pub const MAX_PASSWORD_LEN: usize = 1024;
pub const MAX_SOCKET_PATH_LEN: usize = 108; // Unix socket path limit

/// Errors related to security validation
#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    #[error("Invalid identifier '{0}': {1}")]
    InvalidIdentifier(String, String),

    #[error("Input too long: {0} characters (max: {1})")]
    InputTooLong(usize, usize),

    #[error("Invalid character in identifier: '{0}'")]
    InvalidCharacter(char),

    #[error("Empty identifier not allowed")]
    EmptyIdentifier,

    #[error("Reserved word not allowed as identifier: '{0}'")]
    ReservedWord(String),

    #[error("Path traversal attempt detected: '{0}'")]
    PathTraversal(String),

    #[error("Suspicious pattern detected: '{0}'")]
    SuspiciousPattern(String),
}

/// PostgreSQL reserved words that should not be used as unquoted identifiers
static RESERVED_WORDS: &[&str] = &[
    "select",
    "from",
    "where",
    "and",
    "or",
    "not",
    "null",
    "true",
    "false",
    "insert",
    "update",
    "delete",
    "drop",
    "create",
    "alter",
    "table",
    "index",
    "primary",
    "foreign",
    "key",
    "references",
    "constraint",
    "check",
    "unique",
    "union",
    "join",
    "inner",
    "outer",
    "left",
    "right",
    "full",
    "cross",
    "group",
    "order",
    "by",
    "having",
    "limit",
    "offset",
    "distinct",
    "all",
    "case",
    "when",
    "then",
    "else",
    "end",
    "as",
    "in",
    "exists",
    "between",
    "like",
    "ilike",
    "similar",
    "regexp",
    "is",
    "any",
    "some",
    "all",
];

/// Security validator for input sanitization and validation
pub struct SecurityValidator {
    reserved_words: HashSet<String>,
    identifier_regex: Regex,
    path_traversal_regex: Regex,
    suspicious_patterns: Vec<Regex>,
}

impl SecurityValidator {
    /// Create a new security validator with default rules
    pub fn new() -> Self {
        let reserved_words = RESERVED_WORDS
            .iter()
            .map(|word| word.to_lowercase())
            .collect();

        let identifier_regex =
            Regex::new(r"^[a-zA-Z_][a-zA-Z0-9_]*$").expect("Valid regex pattern");

        let path_traversal_regex =
            Regex::new(r"\.\.|[<>|&;`$(){}\[\]\\]").expect("Valid regex pattern");

        let suspicious_patterns = vec![
            Regex::new(r"(?i)(union|select|insert|update|delete|drop|create|alter)").unwrap(),
            Regex::new(r#"['"`;]"#).unwrap(),
            Regex::new(r"--").unwrap(),
            Regex::new(r"/\*|\*/").unwrap(),
            Regex::new(r"\\x[0-9a-f]+").unwrap(), // Hex encoding
        ];

        Self {
            reserved_words,
            identifier_regex,
            path_traversal_regex,
            suspicious_patterns,
        }
    }

    /// Validate and sanitize a PostgreSQL identifier (table, column, schema name)
    pub fn validate_identifier(&self, input: &str) -> Result<String, SecurityError> {
        // Check for empty input
        if input.is_empty() {
            return Err(SecurityError::EmptyIdentifier);
        }

        // Check length bounds
        if input.len() > MAX_IDENTIFIER_LEN {
            return Err(SecurityError::InputTooLong(input.len(), MAX_IDENTIFIER_LEN));
        }

        // Check for path traversal attempts
        if self.path_traversal_regex.is_match(input) {
            return Err(SecurityError::PathTraversal(input.to_string()));
        }

        // Check for suspicious patterns
        for pattern in &self.suspicious_patterns {
            if pattern.is_match(input) {
                return Err(SecurityError::SuspiciousPattern(input.to_string()));
            }
        }

        // Split on dot for schema.table format
        let parts: Vec<&str> = input.split('.').collect();
        if parts.len() > 2 {
            return Err(SecurityError::InvalidIdentifier(
                input.to_string(),
                "Too many dots in identifier".to_string(),
            ));
        }

        // Validate each part
        for part in &parts {
            self.validate_identifier_part(part)?;
        }

        // Return sanitized version (lowercase for case-insensitive comparison)
        Ok(input.to_lowercase())
    }

    /// Validate a single identifier part (no dots)
    fn validate_identifier_part(&self, part: &str) -> Result<(), SecurityError> {
        if part.is_empty() {
            return Err(SecurityError::EmptyIdentifier);
        }

        // Check if it's a reserved word
        if self.reserved_words.contains(&part.to_lowercase()) {
            return Err(SecurityError::ReservedWord(part.to_string()));
        }

        // Check format (letters, digits, underscores; must start with letter or underscore)
        if !self.identifier_regex.is_match(part) {
            return Err(SecurityError::InvalidIdentifier(
                part.to_string(),
                "Must start with letter/underscore and contain only letters, digits, underscores"
                    .to_string(),
            ));
        }

        Ok(())
    }

    /// Validate and sanitize hostname
    pub fn validate_hostname(&self, host: &str) -> Result<String, SecurityError> {
        if host.is_empty() {
            return Err(SecurityError::EmptyIdentifier);
        }

        if host.len() > MAX_HOST_LEN {
            return Err(SecurityError::InputTooLong(host.len(), MAX_HOST_LEN));
        }

        // Check for path traversal
        if self.path_traversal_regex.is_match(host) {
            return Err(SecurityError::PathTraversal(host.to_string()));
        }

        // Simple hostname validation (allows localhost, IPs, and domain names)
        let hostname_regex = Regex::new(r"^[a-zA-Z0-9.-]+$").unwrap();
        if !hostname_regex.is_match(host) {
            return Err(SecurityError::InvalidIdentifier(
                host.to_string(),
                "Invalid hostname format".to_string(),
            ));
        }

        Ok(host.to_lowercase())
    }

    /// Validate port number
    pub fn validate_port(&self, port: u16) -> Result<u16, SecurityError> {
        // PostgreSQL typically uses ports 1024-65535, with 5432 as default
        if port < 1024 {
            return Err(SecurityError::InvalidIdentifier(
                port.to_string(),
                "Port must be 1024 or higher".to_string(),
            ));
        }
        Ok(port)
    }

    /// Validate and sanitize socket path
    pub fn validate_socket_path(&self, path: &str) -> Result<String, SecurityError> {
        if path.is_empty() {
            return Err(SecurityError::EmptyIdentifier);
        }

        if path.len() > MAX_SOCKET_PATH_LEN {
            return Err(SecurityError::InputTooLong(path.len(), MAX_SOCKET_PATH_LEN));
        }

        // Check for obvious path traversal attempts
        if path.contains("..") {
            return Err(SecurityError::PathTraversal(path.to_string()));
        }

        // Must be absolute path starting with /
        if !path.starts_with('/') {
            return Err(SecurityError::InvalidIdentifier(
                path.to_string(),
                "Socket path must be absolute (start with /)".to_string(),
            ));
        }

        Ok(path.to_string())
    }

    /// Validate DSN (Data Source Name) for basic safety
    pub fn validate_dsn(&self, dsn: &str) -> Result<String, SecurityError> {
        if dsn.is_empty() {
            return Err(SecurityError::EmptyIdentifier);
        }

        if dsn.len() > MAX_DSN_LEN {
            return Err(SecurityError::InputTooLong(dsn.len(), MAX_DSN_LEN));
        }

        // Basic DSN format check
        if !dsn.starts_with("postgresql://") && !dsn.starts_with("postgres://") {
            return Err(SecurityError::InvalidIdentifier(
                dsn.to_string(),
                "DSN must start with postgresql:// or postgres://".to_string(),
            ));
        }

        Ok(dsn.to_string())
    }

    /// Memory-safe string truncation to prevent memory exhaustion
    pub fn truncate_string(&self, input: &str, max_len: usize) -> String {
        if input.len() <= max_len {
            input.to_string()
        } else {
            format!("{}...", &input[..max_len.saturating_sub(3)])
        }
    }
}

impl Default for SecurityValidator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_identifiers() {
        let validator = SecurityValidator::new();

        assert!(validator.validate_identifier("users").is_ok());
        assert!(validator.validate_identifier("user_table").is_ok());
        assert!(validator.validate_identifier("public.users").is_ok());
        assert!(validator
            .validate_identifier("my_schema.user_table")
            .is_ok());
    }

    #[test]
    fn test_invalid_identifiers() {
        let validator = SecurityValidator::new();

        assert!(validator.validate_identifier("").is_err());
        assert!(validator.validate_identifier("select").is_err()); // Reserved word
        assert!(validator
            .validate_identifier("users'; DROP TABLE users; --")
            .is_err());
        assert!(validator.validate_identifier("../etc/passwd").is_err());
        assert!(validator.validate_identifier("user-table").is_err()); // Invalid character
    }

    #[test]
    fn test_hostname_validation() {
        let validator = SecurityValidator::new();

        assert!(validator.validate_hostname("localhost").is_ok());
        assert!(validator.validate_hostname("192.168.1.1").is_ok());
        assert!(validator.validate_hostname("db.example.com").is_ok());

        assert!(validator.validate_hostname("").is_err());
        assert!(validator.validate_hostname("host; rm -rf /").is_err());
    }

    #[test]
    fn test_port_validation() {
        let validator = SecurityValidator::new();

        assert!(validator.validate_port(5432).is_ok());
        assert!(validator.validate_port(1024).is_ok());
        assert!(validator.validate_port(65535).is_ok());

        assert!(validator.validate_port(22).is_err()); // Too low
                                                       // Note: 65536 would overflow u16, so we test max valid port instead
        assert!(validator.validate_port(65535).is_ok()); // Max valid port
    }
}
