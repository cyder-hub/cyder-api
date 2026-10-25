// Source29 is frozen: keep its exact SQL-token comparison semantics here.
// SQLite rewrites identifier quotes on ALTER TABLE. Ignore only those quotes,
// keyword case, comments and spacing; retain every literal and SQL token.
pub(super) fn tokens(sql: &str) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '-' && chars.get(i + 1) == Some(&'-') {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == '\'' || c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == c {
                    i += 1;
                    if chars.get(i) == Some(&c) {
                        i += 1;
                        continue;
                    }
                    break;
                }
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            out.push(if c == '"' {
                raw[1..raw.len() - 1]
                    .replace("\"\"", "\"")
                    .to_ascii_lowercase()
            } else {
                raw
            });
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(
                chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase(),
            );
        } else {
            out.push(c.to_string());
            i += 1;
        }
    }
    while out.last().is_some_and(|t| t == ";") {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::tokens;
    #[test]
    fn catalog_token_comparison_preserves_sql_semantics() {
        assert_eq!(
            tokens("CREATE TABLE \"Thing\"(v TEXT CHECK(v='Case'));"),
            tokens("create /* note */ table thing (v text check (v = 'Case'))")
        );
        assert_ne!(tokens("CHECK(v='Case')"), tokens("CHECK(v='case')"));
        assert_ne!(tokens("UNIQUE(a,b)"), tokens("UNIQUE(a)"));
        assert_ne!(
            tokens("FOREIGN KEY(a) REFERENCES p(a) DEFERRABLE INITIALLY DEFERRED"),
            tokens("FOREIGN KEY(a) REFERENCES p(a)")
        );
    }
}
