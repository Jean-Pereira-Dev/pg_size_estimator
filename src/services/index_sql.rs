//! Turns index keys and conditions into SQL without ever passing on what was typed:
//! names and values are quoted, everything else comes from a fixed list.

use std::iter::Peekable;
use std::str::Chars;

/// Quotes a PostgreSQL identifier, doubling embedded double quotes.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quotes a PostgreSQL escape string, doubling apostrophes and backslashes.
pub fn quote_literal(value: &str) -> String {
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

/// Splits a list at top-level commas, trimming and discarding empty items.
pub fn split_list(list: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut chars = list.char_indices().peekable();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote = None;

    while let Some((i, c)) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                if chars.peek().map(|&(_, next)| next) == Some(q) {
                    chars.next();
                } else {
                    quote = None;
                }
            }
            continue;
        }

        match c {
            '\'' | '"' => quote = Some(c),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let item = list[start..i].trim();
                if !item.is_empty() {
                    items.push(item.to_owned());
                }
                start = i + 1;
            }
            _ => {}
        }
    }

    let item = list[start..].trim();
    if !item.is_empty() {
        items.push(item.to_owned());
    }
    items
}

/// A resolved column or a validated expression over one column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A plain column name.
    Column(String),
    /// A supported expression and its underlying column.
    Expression {
        /// The resolved column name.
        column: String,
        /// Generated PostgreSQL expression.
        sql: String,
    },
}

/// A validated condition and its referenced columns in encounter order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// Resolved column names, including repeated references.
    pub columns: Vec<String>,
    /// Generated PostgreSQL condition.
    pub sql: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
    Literal(String),
    Number(String),
    Symbol(&'static str),
}

fn read_quoted(chars: &mut Peekable<Chars<'_>>, delimiter: char) -> Result<String, String> {
    let mut value = String::new();

    while let Some(c) = chars.next() {
        if c != delimiter {
            value.push(c);
        } else if chars.peek() == Some(&delimiter) {
            chars.next();
            value.push(delimiter);
        } else {
            return Ok(value);
        }
    }

    Err(if delimiter == '"' {
        "unterminated quoted identifier".into()
    } else {
        "unterminated string literal".into()
    })
}

fn read_digits(chars: &mut Peekable<Chars<'_>>, number: &mut String) {
    while matches!(chars.peek(), Some(c) if c.is_ascii_digit()) {
        number.push(chars.next().unwrap());
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    if text.contains('\0') {
        return Err("NUL character in input".into());
    }

    let mut chars = text.chars().peekable();
    let mut tokens = Vec::new();

    while let Some(c) = chars.next() {
        let token = match c {
            c if c.is_whitespace() => continue,
            '"' => Token::Quoted(read_quoted(&mut chars, '"')?),
            '\'' => Token::Literal(read_quoted(&mut chars, '\'')?),
            c if c == '_' || c.is_alphabetic() => {
                let mut word = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_alphabetic() || next.is_ascii_digit() || next == '_' || next == '$' {
                        word.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                Token::Word(word.to_lowercase())
            }
            '-' if chars.peek() == Some(&'>') => {
                chars.next();
                if chars.peek() == Some(&'>') {
                    chars.next();
                    Token::Symbol("->>")
                } else {
                    Token::Symbol("->")
                }
            }
            c if c.is_ascii_digit() || c == '-' => {
                if c == '-' && !matches!(chars.peek(), Some(d) if d.is_ascii_digit()) {
                    return Err("expected digits after minus".into());
                }
                let mut number = String::from(c);
                read_digits(&mut chars, &mut number);
                if chars.peek() == Some(&'.') {
                    chars.next();
                    number.push('.');
                    if !matches!(chars.peek(), Some(d) if d.is_ascii_digit()) {
                        return Err("expected digits after decimal point".into());
                    }
                    read_digits(&mut chars, &mut number);
                }
                Token::Number(number)
            }
            '(' => Token::Symbol("("),
            ')' => Token::Symbol(")"),
            ',' => Token::Symbol(","),
            '.' => Token::Symbol("."),
            '=' => Token::Symbol("="),
            '<' => match chars.peek() {
                Some('=') => {
                    chars.next();
                    Token::Symbol("<=")
                }
                Some('>') => {
                    chars.next();
                    Token::Symbol("<>")
                }
                _ => Token::Symbol("<"),
            },
            '>' => {
                if chars.peek() == Some(&'=') {
                    chars.next();
                    Token::Symbol(">=")
                } else {
                    Token::Symbol(">")
                }
            }
            '!' if chars.peek() == Some(&'=') => {
                chars.next();
                Token::Symbol("<>")
            }
            _ => return Err(format!("unexpected character {c:?}")),
        };
        tokens.push(token);
    }

    Ok(tokens)
}

struct Parser {
    tokens: Peekable<std::vec::IntoIter<Token>>,
}

impl Parser {
    fn new(text: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: tokenize(text)?.into_iter().peekable(),
        })
    }

    fn symbol(&mut self, expected: &str) -> bool {
        if matches!(self.tokens.peek(), Some(Token::Symbol(s)) if *s == expected) {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn keyword(&mut self, expected: &str) -> bool {
        if matches!(self.tokens.peek(), Some(Token::Word(w)) if w == expected) {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn expect_symbol(&mut self, expected: &str) -> Result<(), String> {
        if self.symbol(expected) {
            Ok(())
        } else {
            Err(format!("expected {expected:?}"))
        }
    }

    fn identifier(&mut self) -> Result<String, String> {
        match self.tokens.next() {
            Some(Token::Word(name)) | Some(Token::Quoted(name)) => Ok(name),
            _ => Err("expected column name".into()),
        }
    }

    fn key(&mut self) -> Result<Key, String> {
        let function = match self.tokens.peek() {
            Some(Token::Word(word)) => match word.as_str() {
                "lower" => Some("lower"),
                "upper" => Some("upper"),
                "date" => Some("date"),
                _ => None,
            },
            _ => None,
        };

        let column = self.identifier()?;

        if self.symbol("(") {
            let function = function.ok_or_else(|| "unsupported key function".to_string())?;
            let column = self.identifier()?;
            self.expect_symbol(")")?;
            // Qualified, so that no function in another schema can take its place.
            let sql = format!("pg_catalog.{function}({})", quote_ident(&column));
            return Ok(Key::Expression { column, sql });
        }

        let mut sql = quote_ident(&column);
        let mut has_path = false;

        loop {
            let operator = if self.symbol("->>") {
                "->>"
            } else if self.symbol("->") {
                "->"
            } else {
                break;
            };

            has_path = true;
            sql.push_str(operator);
            match self.tokens.next() {
                Some(Token::Literal(value)) => sql.push_str(&quote_literal(&value)),
                Some(Token::Number(n)) if n.bytes().all(|b| b.is_ascii_digit()) => {
                    sql.push_str(&n);
                }
                _ => return Err("expected JSON string key or non-negative index".into()),
            }
        }

        if has_path {
            Ok(Key::Expression {
                column,
                sql: format!("({sql})"),
            })
        } else {
            Ok(Key::Column(column))
        }
    }

    fn value(&mut self) -> Result<String, String> {
        match self.tokens.next() {
            Some(Token::Literal(value)) => Ok(quote_literal(&value)),
            Some(Token::Number(number)) => Ok(number),
            Some(Token::Word(word)) if word == "true" => Ok("true".into()),
            Some(Token::Word(word)) if word == "false" => Ok("false".into()),
            _ => Err("expected string, number, true or false".into()),
        }
    }

    fn comparison(&mut self) -> Result<(String, String), String> {
        let negated = self.keyword("not");
        let (column, lhs, plain) = match self.key()? {
            Key::Column(column) => {
                let sql = quote_ident(&column);
                (column, sql, true)
            }
            Key::Expression { column, sql } => (column, sql, false),
        };

        let sql = if negated {
            if !plain {
                return Err("NOT requires a plain boolean column".into());
            }
            format!("not {lhs}")
        } else if self.keyword("is") {
            let not = self.keyword("not");
            if !self.keyword("null") {
                return Err("expected NULL after IS or IS NOT".into());
            }
            if not {
                format!("{lhs} is not null")
            } else {
                format!("{lhs} is null")
            }
        } else if self.keyword("in") {
            self.expect_symbol("(")?;
            let mut values = vec![self.value()?];
            while self.symbol(",") {
                values.push(self.value()?);
            }
            self.expect_symbol(")")?;
            format!("{lhs} in ({})", values.join(", "))
        } else {
            let operator = match self.tokens.peek() {
                Some(Token::Symbol(op)) if matches!(*op, "=" | "<>" | "<" | "<=" | ">" | ">=") => {
                    Some(*op)
                }
                _ => None,
            };

            if let Some(op) = operator {
                self.tokens.next();
                format!("{lhs} {op} {}", self.value()?)
            } else if plain {
                lhs
            } else {
                return Err("expected comparison after key expression".into());
            }
        };

        Ok((column, format!("({sql})")))
    }
}

/// Parses a column, supported function or JSON path with optional outer parentheses.
pub fn parse_key(item: &str) -> Result<Key, String> {
    let mut parser = Parser::new(item)?;
    let mut depth = 0usize;
    while parser.symbol("(") {
        depth += 1;
    }

    let key = parser.key()?;
    for _ in 0..depth {
        parser.expect_symbol(")")?;
    }
    if parser.tokens.peek().is_some() {
        return Err("unexpected token after key".into());
    }
    Ok(key)
}

/// Parses comparisons joined exclusively by AND and generates PostgreSQL SQL.
pub fn parse_condition(text: &str) -> Result<Condition, String> {
    let mut parser =
        Parser::new(text).map_err(|error| format!("{error}; only AND is supported"))?;
    let mut columns = Vec::new();
    let mut comparisons = Vec::new();

    loop {
        let (column, sql) = parser
            .comparison()
            .map_err(|error| format!("{error}; only AND is supported"))?;
        columns.push(column);
        comparisons.push(sql);

        if parser.tokens.peek().is_none() {
            break;
        }
        if !parser.keyword("and") {
            return Err("unexpected token after comparison; only AND is supported".into());
        }
    }

    Ok(Condition {
        columns,
        sql: comparisons.join(" and "),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        for (input, expected) in [("id", "\"id\""), ("we\"ird", "\"we\"\"ird\""), ("", "\"\"")] {
            assert_eq!(quote_ident(input), expected);
        }

        for (input, expected) in [
            ("", "E''"),
            ("it's", "E'it''s'"),
            ("a\\b", "E'a\\\\b'"),
            ("\\'", "E'\\\\'''"),
        ] {
            assert_eq!(quote_literal(input), expected);
        }
    }

    #[test]
    fn lists() {
        for (input, expected) in [
            ("", vec![]),
            (" , a, , b ,", vec!["a", "b"]),
            ("a, f(b,c), d", vec!["a", "f(b,c)", "d"]),
            ("a, ((b,c)), d", vec!["a", "((b,c))", "d"]),
            ("\"a,b\", 'c,d'", vec!["\"a,b\"", "'c,d'"]),
            ("'a'',b', c", vec!["'a'',b'", "c"]),
            ("\"a\"\",b\", c", vec!["\"a\"\",b\"", "c"]),
            ("a, '(', b", vec!["a", "'('", "b"]),
            ("'a\\', b", vec!["'a\\'", "b"]),
        ] {
            assert_eq!(split_list(input), expected, "{input:?}");
        }
    }

    #[test]
    fn plain_keys() {
        for (input, column) in [
            ("ID", "id"),
            ("_Ab$12", "_ab$12"),
            ("Äpfel", "äpfel"),
            ("\"Mixed Case\"", "Mixed Case"),
            ("\"we\"\"ird\"", "we\"ird"),
            (" (( Id )) ", "id"),
            ("lower", "lower"),
        ] {
            assert_eq!(
                parse_key(input).unwrap(),
                Key::Column(column.into()),
                "{input:?}"
            );
        }
    }

    #[test]
    fn expression_keys() {
        for (input, column, sql) in [
            ("lower(Name)", "name", "pg_catalog.lower(\"name\")"),
            ("UPPER(\"Name\")", "Name", "pg_catalog.upper(\"Name\")"),
            ("(date(Created))", "created", "pg_catalog.date(\"created\")"),
            ("doc->'k'", "doc", "(\"doc\"->E'k')"),
            ("doc->>'k'", "doc", "(\"doc\"->>E'k')"),
            ("doc->0", "doc", "(\"doc\"->0)"),
            ("doc->>012", "doc", "(\"doc\"->>012)"),
            ("doc->'a'->>'b'", "doc", "(\"doc\"->E'a'->>E'b')"),
            ("(doc -> 1 ->> 'x')", "doc", "(\"doc\"->1->>E'x')"),
            ("doc->'a''b'", "doc", "(\"doc\"->E'a''b')"),
            ("doc->'a\\b'", "doc", "(\"doc\"->E'a\\\\b')"),
        ] {
            assert_eq!(
                parse_key(input).unwrap(),
                Key::Expression {
                    column: column.into(),
                    sql: sql.into(),
                },
                "{input:?}"
            );
        }
    }

    #[test]
    fn conditions() {
        for (input, columns, sql) in [
            ("x = 0", vec!["x"], "(\"x\" = 0)"),
            ("x <> 1", vec!["x"], "(\"x\" <> 1)"),
            ("x != 1", vec!["x"], "(\"x\" <> 1)"),
            ("x < -2", vec!["x"], "(\"x\" < -2)"),
            ("x <= -01.20", vec!["x"], "(\"x\" <= -01.20)"),
            ("x > 3", vec!["x"], "(\"x\" > 3)"),
            ("x >= 4.5", vec!["x"], "(\"x\" >= 4.5)"),
            ("x = TRUE", vec!["x"], "(\"x\" = true)"),
            ("x = False", vec!["x"], "(\"x\" = false)"),
            ("x IS NULL", vec!["x"], "(\"x\" is null)"),
            ("x Is Not Null", vec!["x"], "(\"x\" is not null)"),
            ("x in (1)", vec!["x"], "(\"x\" in (1))"),
            (
                "x IN ('a', -2, TRUE, false)",
                vec!["x"],
                "(\"x\" in (E'a', -2, true, false))",
            ),
            ("active", vec!["active"], "(\"active\")"),
            ("NOT active", vec!["active"], "(not \"active\")"),
            (
                "active AnD NOT hidden AND x = 1",
                vec!["active", "hidden", "x"],
                "(\"active\") and (not \"hidden\") and (\"x\" = 1)",
            ),
            (
                "x > 0 and x < 10",
                vec!["x", "x"],
                "(\"x\" > 0) and (\"x\" < 10)",
            ),
            (
                "lower(Name) = 'alice'",
                vec!["name"],
                "(pg_catalog.lower(\"name\") = E'alice')",
            ),
            (
                "upper(Name) IS NOT NULL",
                vec!["name"],
                "(pg_catalog.upper(\"name\") is not null)",
            ),
            (
                "date(created) >= '2025-01-01'",
                vec!["created"],
                "(pg_catalog.date(\"created\") >= E'2025-01-01')",
            ),
            (
                "doc->'a'->>0 = 'b'",
                vec!["doc"],
                "((\"doc\"->E'a'->>0) = E'b')",
            ),
            (
                "doc->>'status' IN ('a','b')",
                vec!["doc"],
                "((\"doc\"->>E'status') in (E'a', E'b'))",
            ),
        ] {
            let result = parse_condition(input).unwrap();
            assert_eq!(result.columns, columns, "{input:?}");
            assert_eq!(result.sql, sql, "{input:?}");
        }
    }

    #[test]
    fn rejected_keys() {
        for input in [
            "",
            "()",
            "(id",
            "id)",
            "id, other",
            "id); drop table t; --",
            "lower(pg_sleep(1))",
            "pg_sleep(1)",
            "lower()",
            "lower(a,b)",
            "\"lower\"(a)",
            "lower(a)->'k'",
            "a.b",
            "a -- b",
            "a /* b */",
            "a->",
            "a->-1",
            "a->1.5",
            "a->name",
            "a->'unterminated",
            "\"unterminated",
            "a\0b",
            "\"a\0b\"",
            "a->'x\0y'",
            "1abc",
            "$name",
        ] {
            assert!(parse_key(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn rejected_conditions() {
        for input in [
            "",
            "id); drop table t; --",
            "lower(pg_sleep(1))",
            "pg_sleep(1)",
            "status = 'a' or 1=1",
            "a -- b",
            "a /* b */ = 1",
            "x = (select 1)",
            "a.b = 1",
            "(x) = 1",
            "(x = 1)",
            "x =",
            "x = other",
            "x = NULL",
            "x = 1.",
            "x = .5",
            "x = +1",
            "x = 1e4",
            "x = --1",
            "x = 'unterminated",
            "x = 'a\0b'",
            "x IS TRUE",
            "x IS NOT",
            "x IN ()",
            "x IN (1,)",
            "x IN (SELECT 1)",
            "x NOT IN (1)",
            "x = 1 AND",
            "x = 1 OR y = 2",
            "x = 1 XOR y = 2",
            "x = 1 AND AND y = 2",
            "lower(x)",
            "NOT lower(x)",
            "NOT x = 1",
            "doc->'a'",
            "NOT doc->'a'",
            "doc->-1 = 2",
        ] {
            let error = parse_condition(input).unwrap_err();
            assert!(
                error.contains("only AND is supported"),
                "{input:?}: {error}"
            );
        }
    }

    #[test]
    fn injection_payloads_remain_quoted() {
        for (input, expected) in [
            (
                "status = 'x''; drop table t'",
                "(\"status\" = E'x''; drop table t')",
            ),
            ("status = 'a\\'", "(\"status\" = E'a\\\\')"),
            ("\"we\"\"ird\" = 1", "(\"we\"\"ird\" = 1)"),
            (
                "\"id); drop table t; --\" = 1",
                "(\"id); drop table t; --\" = 1)",
            ),
            (
                "doc->>'x''; drop table t' = 'ok'",
                "((\"doc\"->>E'x''; drop table t') = E'ok')",
            ),
        ] {
            assert_eq!(parse_condition(input).unwrap().sql, expected, "{input:?}");
        }
    }
}
