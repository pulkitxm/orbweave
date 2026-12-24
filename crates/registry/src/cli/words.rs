pub fn split_words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => current.push(inner),
                        None => return Err("unterminated single quote".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(escaped @ ('"' | '\\' | '$' | '`')) => current.push(escaped),
                            Some(other) => {
                                current.push('\\');
                                current.push(other);
                            }
                            None => return Err("unterminated double quote".into()),
                        },
                        Some(inner) => current.push(inner),
                        None => return Err("unterminated double quote".into()),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some(escaped) => current.push(escaped),
                    None => return Err("trailing backslash".into()),
                }
            }
            other => {
                in_word = true;
                current.push(other);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_whitespace() {
        assert_eq!(split_words("  tab  open\thttps://a.test ").unwrap(), vec!["tab", "open", "https://a.test"]);
        assert!(split_words("").unwrap().is_empty());
    }

    #[test]
    fn honours_quotes_and_escapes() {
        assert_eq!(
            split_words(r#"fill e7 "Crash on \"resume\"" 'it''s' a\ b"#).unwrap(),
            vec!["fill", "e7", "Crash on \"resume\"", "its", "a b"]
        );
        assert_eq!(split_words(r#"x '{"a":1}'"#).unwrap(), vec!["x", r#"{"a":1}"#]);
        assert_eq!(split_words("''").unwrap(), vec![""]);
    }

    #[test]
    fn reports_unterminated_input() {
        assert!(split_words("'open").is_err());
        assert!(split_words("\"open").is_err());
        assert!(split_words("open\\").is_err());
    }
}
