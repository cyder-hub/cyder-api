//! Record selection reuses the exact raw-edge/history predicate. Only bound
//! values and fixed SQL generated from closed domain enums enter the query.
use super::{
    PersistenceError,
    scope::Bind,
    source_scope::{JOINS, SourceScope},
};
use cyder_domain::statistics::operations::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsRecordSelection {
    pub selection: OperationsSelection,
    pub group: Option<OperationsGroup>,
}

pub(crate) struct OperationsRecordScope {
    pub joins: &'static str,
    pub predicate: String,
    pub values: Vec<Bind>,
}

impl OperationsRecordScope {
    pub(crate) fn new(
        input: StatisticsOperationsRecordSelection,
    ) -> Result<Self, PersistenceError> {
        let source = SourceScope::with_group(input.selection, input.group)?;
        Ok(Self {
            joins: JOINS,
            predicate: numbered_parameters(&source.scope.predicate, '$', 33),
            values: source.scope.values,
        })
    }
}

/// SQLite `$N` names bind by first occurrence, whereas `?N` uses the explicit
/// index. Extra predicates precede LIMIT $32/$33 but start at index 34.
pub(crate) fn numbered_parameters(sql: &str, prefix: char, offset: usize) -> String {
    let mut output = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' && chars.peek().is_some_and(char::is_ascii_digit) {
            let mut digits = String::new();
            while chars.peek().is_some_and(char::is_ascii_digit) {
                digits.push(chars.next().expect("peeked parameter digit"));
            }
            let number: usize = digits.parse().expect("generated parameter number");
            output.push(prefix);
            output.push_str(&(number + offset).to_string());
        } else {
            output.push(c);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbered_parameters_keep_sqlite_limit_and_extra_predicates_in_their_bound_slots() {
        assert_eq!(
            numbered_parameters("r.user_id=$1 AND r.status=$2", '$', 33),
            "r.user_id=$34 AND r.status=$35"
        );
        assert_eq!(
            numbered_parameters("$1 AND $34 LIMIT $32 OFFSET $33", '?', 0),
            "?1 AND ?34 LIMIT ?32 OFFSET ?33"
        );
    }
}
