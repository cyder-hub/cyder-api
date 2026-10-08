//! Group identity comes from the frozen compact key. No present catalog name
//! or current model membership participates in historical grouping.
use cyder_domain::statistics::operations::*;

pub(super) struct Expressions {
    pub kind: &'static str,
    pub id: &'static str,
    pub name: &'static str,
}
pub(super) fn expressions(selection: OperationsSelection) -> Expressions {
    match (selection.view, selection.grouping) {
        (OperationsView::Request, OperationsGrouping::Physical) => Expressions {
            kind: "CASE WHEN k.primary_model_id>0 THEN 'PHYSICAL' ELSE 'UNKNOWN' END",
            id: "k.primary_model_id",
            name: "k.primary_name",
        },
        (OperationsView::Component, OperationsGrouping::Physical) => Expressions {
            kind: "CASE WHEN k.storage_mode='FILTERED' THEN k.group_kind WHEN k.single_model_id>0 THEN 'PHYSICAL' ELSE 'UNKNOWN' END",
            id: "CASE WHEN k.storage_mode='FILTERED' THEN k.group_id ELSE k.single_model_id END",
            name: "k.single_name",
        },
        (OperationsView::Request, OperationsGrouping::Logical) => Expressions {
            kind: "CASE WHEN k.logical_model_id>0 THEN 'LOGICAL' WHEN k.primary_model_id>0 THEN 'PHYSICAL_DIRECT' ELSE 'UNKNOWN' END",
            id: "k.logical_model_id",
            name: "CASE WHEN k.logical_model_id>0 THEN k.logical_name ELSE NULL END",
        },
        (OperationsView::Component, OperationsGrouping::Logical) => Expressions {
            // Persisted execution components have positive frozen model IDs.
            // The TOTAL selector deduplicates all matched leaves for this group.
            kind: "CASE WHEN k.logical_model_id>0 THEN 'LOGICAL' ELSE 'PHYSICAL_DIRECT' END",
            id: "k.logical_model_id",
            name: "CASE WHEN k.logical_model_id>0 THEN k.logical_name ELSE NULL END",
        },
    }
}

pub(super) fn encode(group: OperationsGroup) -> (&'static str, i64) {
    match group {
        OperationsGroup::Physical(id) => ("PHYSICAL", id),
        OperationsGroup::Logical(id) => ("LOGICAL", id),
        OperationsGroup::PhysicalDirect => ("PHYSICAL_DIRECT", 0),
        OperationsGroup::Unknown => ("UNKNOWN", 0),
    }
}

pub(super) fn predicate(
    selection: OperationsSelection,
    groups: &[OperationsGroup],
) -> Result<String, super::PersistenceError> {
    let expressions = expressions(selection);
    let mut kinds = std::collections::BTreeMap::<&str, Vec<i64>>::new();
    for group in groups {
        let (kind, id) = encode(*group);
        decode(kind, id)?;
        kinds.entry(kind).or_default().push(id);
    }
    if kinds.is_empty() {
        return Ok("1=0".into());
    }
    Ok(kinds
        .into_iter()
        .map(|(kind, ids)| {
            format!(
                "({}='{kind}' AND {} IN ({}))",
                expressions.kind,
                expressions.id,
                ids.into_iter()
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(" OR "))
}
pub(super) fn decode(kind: &str, id: i64) -> Result<OperationsGroup, super::PersistenceError> {
    match (kind, id) {
        ("PHYSICAL", id) if id > 0 => Ok(OperationsGroup::Physical(id)),
        ("LOGICAL", id) if id > 0 => Ok(OperationsGroup::Logical(id)),
        ("PHYSICAL_DIRECT", 0) => Ok(OperationsGroup::PhysicalDirect),
        ("UNKNOWN", 0) => Ok(OperationsGroup::Unknown),
        _ => Err(super::integrity("invalid frozen group identity")),
    }
}
