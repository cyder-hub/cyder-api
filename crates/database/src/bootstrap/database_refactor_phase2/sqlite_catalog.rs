//! Exact reviewed target definitions. This is a validator, never an initializer.
use super::*;
use diesel::{QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(QueryableByName, Deserialize)]
struct Object {
    #[diesel(sql_type=Text)]
    #[serde(rename = "type")]
    kind: String,
    #[diesel(sql_type=Text)]
    name: String,
    #[diesel(sql_type=Text)]
    #[serde(rename = "table")]
    owner: String,
    #[diesel(sql_type=Text)]
    sql: String,
}
pub(crate) fn validate(conn: &mut SqliteConnection) -> Result {
    let expected: Vec<Object> = serde_json::from_str(include_str!("sqlite_target_catalog.json"))
        .map_err(|_| source::db("catalog asset"))?;
    let actual=diesel::sql_query("SELECT type AS kind,name,tbl_name AS owner,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name").load::<Object>(conn).map_err(|_|source::db("target29"))?;
    let project = |objects: Vec<Object>| {
        objects
            .into_iter()
            .map(|o| ((o.kind, o.name), (o.owner, tokens(&o.sql))))
            .collect::<BTreeMap<_, _>>()
    };
    let expected = project(expected);
    let actual = project(actual);
    if actual != expected {
        let field = expected
            .keys()
            .find(|k| actual.get(*k) != expected.get(*k))
            .map(|(_, name)| format!("catalog object {name}"))
            .unwrap_or_else(|| "unexpected catalog object".into());
        return Err(PreparationError::new(
            PreparationCode::Catalog,
            "target29",
            None,
            field,
        ));
    }
    Ok(())
}

// SQLite rewrites identifier quotes on ALTER TABLE. Ignore only those quotes,
// keyword case, comments and spacing; retain every literal and SQL token.
fn tokens(sql: &str) -> Vec<String> {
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
