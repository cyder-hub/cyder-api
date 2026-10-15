//! Frozen catalog assertions, never a second schema initializer.
use super::super::MigrationBootstrapResult;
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

pub(crate) fn validate_source(conn: &mut SqliteConnection) -> MigrationBootstrapResult {
    validate(conn, include_str!("sqlite_source_catalog.json"), "source27")
}
pub(crate) fn validate_target(conn: &mut SqliteConnection) -> MigrationBootstrapResult {
    validate(conn, include_str!("sqlite_target_catalog.json"), "target28")
}
fn validate(
    conn: &mut SqliteConnection,
    contract: &str,
    boundary: &str,
) -> MigrationBootstrapResult {
    let expected: Vec<Object> = serde_json::from_str(contract)?;
    let actual = diesel::sql_query("SELECT type AS kind,name,tbl_name AS owner,sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND tbl_name<>'__diesel_schema_migrations' ORDER BY type,name").load::<Object>(conn)?;
    let project = |objects: Vec<Object>| {
        objects
            .into_iter()
            .map(|o| ((o.kind, o.name), (o.owner, tokens(&o.sql))))
            .collect::<BTreeMap<_, _>>()
    };
    let actual = project(actual);
    let expected = project(expected);
    if actual != expected {
        let name = expected
            .keys()
            .chain(actual.keys())
            .find(|k| actual.get(*k) != expected.get(*k))
            .map(|(_, n)| n.as_str())
            .unwrap_or("unknown");
        return Err(format!("phase1 {boundary} catalog definition mismatch: {name}").into());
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
