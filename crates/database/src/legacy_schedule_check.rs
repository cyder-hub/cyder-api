//! One-statement, read-only snapshot of legacy inline periodic Rate Cards.
//! The statement includes every Card version and every current model binding,
//! so PostgreSQL READ COMMITTED cannot mix commits between pages or queries.

use std::collections::{BTreeMap, BTreeSet};

use cyder_domain::cost::rate_card::v3::{RateCardTimelineEntry, effective_timeline_entry};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};
use serde::Serialize;

use crate::{
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LegacyScheduleClass {
    Current,
    Future,
    Historical,
    Cancelled,
}

impl LegacyScheduleClass {
    fn sort_order(self) -> u8 {
        match self {
            Self::Current => 0,
            Self::Future => 1,
            Self::Historical => 2,
            Self::Cancelled => 3,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LegacyScheduleCounts {
    pub current: usize,
    pub future: usize,
    pub historical: usize,
    pub cancelled: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LegacyScheduleDetail {
    pub rate_card_id: i64,
    pub rate_card_name: String,
    pub rate_card_archived_at: Option<i64>,
    pub version_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub cancelled_at: Option<i64>,
    pub classification: LegacyScheduleClass,
    pub bound_model_ids: Vec<i64>,
    pub bound_model_count: usize,
    pub rate_card_link: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LegacyScheduleCheck {
    pub checked_at: i64,
    pub scan_complete: bool,
    pub rate_card_count: usize,
    pub version_count: usize,
    pub legacy_version_count: usize,
    pub counts: LegacyScheduleCounts,
    pub blocking_count: usize,
    pub configuration_transition_ready: bool,
    pub details: Vec<LegacyScheduleDetail>,
}

#[derive(QueryableByName)]
struct ScanRow {
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = Text)]
    rate_card_name: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_archived_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    version_no: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    effective_from: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pricing_schema_version: Option<i64>,
    #[diesel(sql_type = Bool)]
    legacy_scheduled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    bound_model_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VersionProbe {
    id: i64,
    version_no: i64,
    effective_from: i64,
    cancelled_at: Option<i64>,
    pricing_schema_version: i64,
    legacy_scheduled: bool,
}

impl RateCardTimelineEntry for VersionProbe {
    fn timeline_id(&self) -> i64 {
        self.id
    }
    fn timeline_effective_from(&self) -> i64 {
        self.effective_from
    }
    fn timeline_cancelled_at(&self) -> Option<i64> {
        self.cancelled_at
    }
}

#[derive(Default)]
struct CardProbe {
    name: String,
    archived_at: Option<i64>,
    versions: BTreeMap<i64, VersionProbe>,
    bound_model_ids: BTreeSet<i64>,
}

impl CatalogV2Repository {
    pub async fn check_legacy_schedules(
        database: &DatabaseRuntime,
        checked_at: i64,
    ) -> Result<LegacyScheduleCheck, CatalogV2PersistenceError> {
        if checked_at < 0 {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        let rows = database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<ScanRow>(diesel::sql_query(
                    r#"SELECT c.id AS rate_card_id,c.name AS rate_card_name,c.archived_at AS rate_card_archived_at,
                              v.id AS version_id,v.version_no,v.effective_from,v.cancelled_at,v.pricing_schema_version,
                              CASE WHEN v.pricing_schema_version=2 AND EXISTS (
                                  SELECT 1 FROM rate_price_profile p
                                  WHERE p.rate_card_version_id=v.id AND p.profile_kind='PERIODIC_DEFAULT'
                              ) THEN TRUE ELSE FALSE END AS legacy_scheduled,
                              b.model_id AS bound_model_id
                         FROM rate_card c
                    LEFT JOIN rate_card_version v ON v.rate_card_id=c.id
                    LEFT JOIN model_billing_profile b ON EXISTS (
                        SELECT 1 FROM model_billing_profile_version bv
                        WHERE bv.id=b.current_version_id AND bv.profile_id=b.id AND bv.rate_card_id=c.id
                    ) ORDER BY c.id,v.version_no,b.model_id"#
                ), &mut **conn).await.map_err(PersistenceError::from).map_err(CatalogV2PersistenceError::from)
            })
        })).await?;
        project_scan(rows, checked_at)
    }
}

fn project_scan(
    rows: Vec<ScanRow>,
    checked_at: i64,
) -> Result<LegacyScheduleCheck, CatalogV2PersistenceError> {
    let mut cards = BTreeMap::<i64, CardProbe>::new();
    for row in rows {
        let card = cards.entry(row.rate_card_id).or_insert_with(|| CardProbe {
            name: row.rate_card_name.clone(),
            archived_at: row.rate_card_archived_at,
            ..CardProbe::default()
        });
        if card.name != row.rate_card_name || card.archived_at != row.rate_card_archived_at {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        if let Some(model_id) = row.bound_model_id {
            card.bound_model_ids.insert(model_id);
        }
        let (Some(id), Some(version_no), Some(effective_from), Some(schema)) = (
            row.version_id,
            row.version_no,
            row.effective_from,
            row.pricing_schema_version,
        ) else {
            return Err(CatalogV2PersistenceError::Inconsistent);
        };
        if id <= 0 || version_no <= 0 || effective_from < 0 || !matches!(schema, 2 | 3) {
            return Err(CatalogV2PersistenceError::Inconsistent);
        }
        let version = VersionProbe {
            id,
            version_no,
            effective_from,
            cancelled_at: row.cancelled_at,
            pricing_schema_version: schema,
            legacy_scheduled: row.legacy_scheduled,
        };
        match card.versions.entry(id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(version);
            }
            std::collections::btree_map::Entry::Occupied(entry) if entry.get() == &version => {}
            _ => return Err(CatalogV2PersistenceError::Inconsistent),
        }
    }
    let mut version_count = 0;
    let mut counts = LegacyScheduleCounts::default();
    let mut details = Vec::new();
    for (card_id, card) in &cards {
        let versions = card.versions.values().cloned().collect::<Vec<_>>();
        version_count += versions.len();
        let effective_id = effective_timeline_entry(&versions, checked_at).map(|value| value.id);
        let bound_model_ids = card.bound_model_ids.iter().copied().collect::<Vec<_>>();
        for version in versions {
            if version.pricing_schema_version != 2 || !version.legacy_scheduled {
                continue;
            }
            let classification = if version.cancelled_at.is_some() {
                counts.cancelled += 1;
                LegacyScheduleClass::Cancelled
            } else if version.effective_from > checked_at {
                counts.future += 1;
                LegacyScheduleClass::Future
            } else if effective_id == Some(version.id) {
                counts.current += 1;
                LegacyScheduleClass::Current
            } else {
                counts.historical += 1;
                LegacyScheduleClass::Historical
            };
            details.push(LegacyScheduleDetail {
                rate_card_id: *card_id,
                rate_card_name: card.name.clone(),
                rate_card_archived_at: card.archived_at,
                version_id: version.id,
                version_no: version.version_no,
                effective_from: version.effective_from,
                cancelled_at: version.cancelled_at,
                classification,
                bound_model_count: bound_model_ids.len(),
                bound_model_ids: bound_model_ids.clone(),
                rate_card_link: format!("/rate-card/edit/{card_id}"),
            });
        }
    }
    details.sort_by_key(|value| {
        (
            value.classification.sort_order(),
            value.rate_card_id,
            value.version_no,
            value.version_id,
        )
    });
    let blocking_count = counts.current + counts.future;
    Ok(LegacyScheduleCheck {
        checked_at,
        scan_complete: true,
        rate_card_count: cards.len(),
        version_count,
        legacy_version_count: details.len(),
        counts,
        blocking_count,
        configuration_transition_ready: blocking_count == 0,
        details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        card: i64,
        version: i64,
        version_no: i64,
        effective_from: i64,
        schema: i64,
        scheduled: bool,
        cancelled_at: Option<i64>,
    ) -> ScanRow {
        ScanRow {
            rate_card_id: card,
            rate_card_name: format!("Card {card}"),
            rate_card_archived_at: (card == 6).then_some(50),
            version_id: Some(version),
            version_no: Some(version_no),
            effective_from: Some(effective_from),
            cancelled_at,
            pricing_schema_version: Some(schema),
            legacy_scheduled: scheduled,
            bound_model_id: None,
        }
    }

    #[test]
    fn complete_timeline_classifies_all_legacy_states_and_ignores_standard_v2() {
        let rows = vec![
            row(1, 11, 1, 10, 2, true, None),
            row(1, 12, 2, 200, 3, false, None),
            row(2, 21, 1, 10, 3, false, None),
            row(2, 22, 2, 200, 2, true, None),
            row(3, 31, 1, 5, 2, true, None),
            row(3, 32, 2, 10, 3, false, None),
            row(4, 41, 1, 200, 2, true, Some(50)),
            row(5, 51, 1, 10, 2, false, None),
            row(6, 61, 1, 10, 2, true, None),
            row(7, 71, 1, 200, 2, true, None),
        ];
        let check = project_scan(rows, 100).unwrap();
        assert_eq!(check.rate_card_count, 7);
        assert_eq!(check.version_count, 10);
        assert_eq!(check.legacy_version_count, 6);
        assert_eq!(
            check.counts,
            LegacyScheduleCounts {
                current: 2,
                future: 2,
                historical: 1,
                cancelled: 1,
            }
        );
        assert_eq!(check.blocking_count, 4);
        assert!(!check.configuration_transition_ready);
        assert_eq!(
            check
                .details
                .iter()
                .map(|detail| detail.classification)
                .collect::<Vec<_>>(),
            vec![
                LegacyScheduleClass::Current,
                LegacyScheduleClass::Current,
                LegacyScheduleClass::Future,
                LegacyScheduleClass::Future,
                LegacyScheduleClass::Historical,
                LegacyScheduleClass::Cancelled
            ]
        );
        assert!(
            check
                .details
                .iter()
                .any(|detail| detail.rate_card_id == 6 && detail.rate_card_archived_at == Some(50))
        );
        assert!(!check.details.iter().any(|detail| detail.rate_card_id == 5));
    }

    #[test]
    fn only_historical_and_cancelled_legacy_versions_are_transition_ready() {
        let check = project_scan(
            vec![
                row(3, 31, 1, 5, 2, true, None),
                row(3, 32, 2, 10, 3, false, None),
                row(4, 41, 1, 200, 2, true, Some(50)),
                row(5, 51, 1, 10, 2, false, None),
            ],
            100,
        )
        .unwrap();
        assert!(check.scan_complete);
        assert!(check.configuration_transition_ready);
        assert_eq!(check.blocking_count, 0);
        assert_eq!(check.counts.historical, 1);
        assert_eq!(check.counts.cancelled, 1);
    }

    #[test]
    fn incomplete_card_rows_fail_without_a_ready_projection() {
        let mut broken = row(1, 11, 1, 10, 2, true, None);
        broken.version_id = None;
        assert!(matches!(
            project_scan(vec![broken], 100),
            Err(CatalogV2PersistenceError::Inconsistent)
        ));
    }
}
