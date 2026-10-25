use super::*;
const HEADERS: &str =
    "a.id,a.occurred_at,a.actor_user_id,a.operation_kind,a.result,a.target_kind,a.target_id";
/// SQL literals are exclusively validated integers and closed Rust enum labels.
/// No request text or saved JSON value is interpolated into a statement.
pub(super) struct ReadQuery {
    pub cte: String,
    backend: DatabaseBackendKind,
}
impl ReadQuery {
    pub fn new(
        scope: &OperationReadScope,
        f: OperationAuditFilters,
        backend: DatabaseBackendKind,
    ) -> Result<Self, Error> {
        f.validate()?;
        if !scope
            .reader()
            .role()
            .allows(UserOperation::OperationAuditRead)
        {
            return Err(OperationAuditError::Forbidden.into());
        }
        let kinds = scope
            .permitted_record_kinds()
            .map(|v| format!("'{}'", label(&v)))
            .collect::<Vec<_>>()
            .join(",");
        let mut predicates = vec![format!("a.operation_kind IN ({kinds})")];
        if let Some(v) = f.from_ms {
            predicates.push(format!("a.occurred_at>={v}"));
        }
        if let Some(v) = f.to_ms {
            predicates.push(format!("a.occurred_at<{v}"));
        }
        if let Some(v) = f.actor_user_id {
            predicates.push(format!("a.actor_user_id={v}"));
        }
        if let Some(v) = f.kind {
            predicates.push(format!("a.operation_kind='{}'", label(&v)));
        }
        if let Some(v) = f.result {
            predicates.push(format!("a.result='{}'", label(&v)));
        }
        let base = predicates.join(" AND ");
        let targets = [
            f.target_kind.map(|kind| RecordTarget { kind, id: None }),
            f.target,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let cte = if targets.is_empty() {
            format!("WITH filtered AS (SELECT {HEADERS} FROM operation_audit a WHERE {base})")
        } else {
            let root = targets
                .iter()
                .map(|v| {
                    format!(
                        "a.target_kind='{}'{}",
                        label(&v.kind),
                        v.id.map(|v| format!(" AND a.target_id={}", v.get()))
                            .unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            if targets.iter().all(|v| v.kind != TargetKind::PhysicalModel) {
                format!(
                    "WITH filtered AS (SELECT {HEADERS} FROM operation_audit a WHERE {base} AND {root})"
                )
            } else {
                let children = targets
                    .iter()
                    .map(|v| {
                        let kind = path(backend, "j.value", &["target", "kind"]);
                        let id = path(backend, "j.value", &["target", "id"]);
                        let row = format!(
                            "{kind}='{}'{}",
                            label(&v.kind),
                            v.id.map(|v| format!(
                                " AND {} AND {id}='{}'",
                                id_is_text(backend, "j.value"),
                                v.get()
                            ))
                            .unwrap_or_default()
                        );
                        let root = format!(
                            "b.target_kind='{}'{}",
                            label(&v.kind),
                            v.id.map(|v| format!(" AND b.target_id={}", v.get()))
                                .unwrap_or_default()
                        );
                        format!(
                            "({root} OR EXISTS (SELECT 1 FROM {} WHERE {row}))",
                            items(backend, "b.detail_json")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" AND ");
                // Root targets use their normal index. Only the two batch kinds
                // enter JSON evaluation, after the same permission/scalar filters.
                format!(
                    "WITH batch_candidates AS MATERIALIZED (SELECT a.* FROM operation_audit a WHERE {base} AND a.operation_kind IN ('MODEL_IMPORT','MODEL_BATCH_UPDATE')),filtered AS (SELECT {HEADERS} FROM operation_audit a WHERE {base} AND {root} UNION SELECT b.id,b.occurred_at,b.actor_user_id,b.operation_kind,b.result,b.target_kind,b.target_id FROM batch_candidates b WHERE {children})"
                )
            }
        };
        Ok(Self { cte, backend })
    }
    pub fn rows(&self, page: &str) -> String {
        let summary = summary(self.backend);
        format!(
            "{},page AS MATERIALIZED ({page}) SELECT a.*,u.username AS actor_username,{summary} AS summary_json FROM page a JOIN operation_audit d ON d.id=a.id LEFT JOIN users u ON u.id=a.actor_user_id ORDER BY a.occurred_at DESC,a.id DESC",
            self.cte
        )
    }
    pub fn targets(&self) -> String {
        let kind = path(self.backend, "j.value", &["target", "kind"]);
        let raw = path(self.backend, "j.value", &["target", "id"]);
        let typed = id_is_text(self.backend, "j.value");
        let id = match self.backend {
            DatabaseBackendKind::Sqlite => format!(
                "CASE WHEN {typed} AND CAST(CAST({raw} AS INTEGER) AS TEXT)={raw} AND CAST({raw} AS INTEGER)>0 THEN CAST({raw} AS BIGINT) END"
            ),
            DatabaseBackendKind::Postgres => format!(
                "CASE WHEN {typed} AND length({raw}) BETWEEN 1 AND 19 AND {raw} ~ '^[1-9][0-9]*$' THEN CASE WHEN CAST({raw} AS NUMERIC)<=9223372036854775807 THEN CAST({raw} AS BIGINT) END END"
            ),
        };
        format!(
            "{},option_batches AS MATERIALIZED (SELECT a.detail_json FROM operation_audit a JOIN filtered f ON f.id=a.id WHERE a.operation_kind IN ('MODEL_IMPORT','MODEL_BATCH_UPDATE')),target_options AS (SELECT target_kind AS kind,target_id AS id FROM filtered WHERE target_id IS NOT NULL OR target_kind IN ('FX','GROUP_POLICY','KEY_POLICY','DIAGNOSTIC_SETTINGS','MODEL_BATCH') UNION SELECT {kind} AS kind,{id} AS id FROM option_batches b CROSS JOIN {} WHERE {kind}='PHYSICAL_MODEL') SELECT kind,id FROM target_options WHERE id IS NOT NULL OR kind IN ('FX','GROUP_POLICY','KEY_POLICY','DIAGNOSTIC_SETTINGS','MODEL_BATCH') ORDER BY kind,id LIMIT 101",
            self.cte,
            items(self.backend, "b.detail_json")
        )
    }
}
fn path(backend: DatabaseBackendKind, value: &str, fields: &[&str]) -> String {
    match backend {
        DatabaseBackendKind::Sqlite => format!("json_extract({value},'$.{}')", fields.join(".")),
        DatabaseBackendKind::Postgres => format!("({value}::jsonb #>> '{{{}}}')", fields.join(",")),
    }
}
fn id_is_text(backend: DatabaseBackendKind, value: &str) -> String {
    match backend {
        DatabaseBackendKind::Sqlite => format!("json_type({value},'$.target.id')='text'"),
        DatabaseBackendKind::Postgres => {
            format!("jsonb_typeof({value}::jsonb #> '{{target,id}}')='string'")
        }
    }
}
fn items(backend: DatabaseBackendKind, value: &str) -> String {
    match backend {
        DatabaseBackendKind::Sqlite => format!("json_each({value},'$.content.items') j"),
        DatabaseBackendKind::Postgres => format!(
            "jsonb_array_elements(CASE WHEN jsonb_typeof({value}::jsonb #> '{{content,items}}')='array' THEN {value}::jsonb #> '{{content,items}}' ELSE '[]'::jsonb END) j(value)"
        ),
    }
}
fn summary(backend: DatabaseBackendKind) -> String {
    let mut fields = vec![
        format!(
            "'schema',CAST({} AS BIGINT)",
            path(backend, "d.detail_json", &["schema_version"])
        ),
        format!(
            "'kind',{}",
            path(backend, "d.detail_json", &["content", "kind"])
        ),
    ];
    fields.push(format!(
        "'count',(SELECT COUNT(*) FROM {})",
        items(backend, "d.detail_json")
    ));
    for (key, outcome) in [
        ("modified", "APPLIED"),
        ("noop", "NOOP"),
        ("failed", "FAILED"),
        ("unknown", "UNKNOWN"),
    ] {
        fields.push(format!(
            "'{key}',(SELECT COUNT(*) FROM {} WHERE {}='{outcome}')",
            items(backend, "d.detail_json"),
            path(backend, "j.value", &["outcome", "outcome"])
        ));
    }
    fields.push(format!("'post',CASE WHEN {} IS NOT NULL THEN 1 ELSE 0 END+(SELECT COUNT(*) FROM {} WHERE {} IS NOT NULL)",path(backend,"d.detail_json",&["content","post_commit_failure"]),items(backend,"d.detail_json"),path(backend,"j.value",&["outcome","post_commit_failure"])));
    let constructor = match backend {
        DatabaseBackendKind::Sqlite => "json_object",
        DatabaseBackendKind::Postgres => "json_build_object",
    };
    format!("CAST({constructor}({}) AS TEXT)", fields.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestDatabase;
    use cyder_domain::{
        operation_audit::OperationActor,
        user::{UserIdentity, UserRole},
    };
    use diesel::{Connection, RunQueryDsl};
    #[derive(QueryableByName)]
    struct SqlitePlan {
        #[diesel(sql_type=Text)]
        detail: String,
    }
    #[derive(QueryableByName)]
    struct PgPlan {
        #[diesel(sql_type=Text,column_name="QUERY PLAN")]
        detail: String,
    }
    async fn plans(db: TestDatabase) {
        let scope = OperationReadScope::from_verified_actor(
            OperationActor::from_verified_identity(
                UserIdentity::try_new(900, "reader").unwrap(),
                UserRole::Manager,
            )
            .unwrap(),
        );
        let values=(1..=1000).map(|i|format!("({},{},{},'PROVIDER_UPDATE','FAILED','PROVIDER',{},'{{\"schema_version\":1,\"content\":{{\"kind\":\"FAILED\",\"reason\":\"CONFLICT\"}}}}')",500000+i,100+i,i%100+1,i%100+1)).collect::<Vec<_>>().join(",");
        db.execute_batch(format!("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES {values}")).await.unwrap();
        db.execute_batch("ANALYZE operation_audit").await.unwrap();
        for (name, filters, index) in [
            ("default", OperationAuditFilters::default(), None),
            (
                "actor",
                OperationAuditFilters {
                    actor_user_id: Some(7),
                    ..Default::default()
                },
                Some("operation_audit_actor_time"),
            ),
            (
                "target",
                OperationAuditFilters {
                    target: Some(RecordTarget {
                        kind: TargetKind::Provider,
                        id: Some(EntityId::new(7).unwrap()),
                    }),
                    ..Default::default()
                },
                Some("operation_audit_target_time"),
            ),
            (
                "batch",
                OperationAuditFilters {
                    target: Some(RecordTarget {
                        kind: TargetKind::PhysicalModel,
                        id: Some(EntityId::new(7).unwrap()),
                    }),
                    ..Default::default()
                },
                Some("operation_audit_target_time"),
            ),
        ] {
            let f = ReadQuery::new(&scope, filters, db.runtime().backend()).unwrap();
            if name == "default" {
                assert!(!f.cte.contains("detail_json"));
                assert!(!f.cte.contains("json_"));
            }
            if name == "target" {
                assert!(!f.cte.contains("detail_json"));
            }
            if name == "batch" {
                assert!(f.cte.contains("batch_candidates AS MATERIALIZED"));
                assert!(
                    f.cte
                        .contains("a.operation_kind IN ('MODEL_IMPORT','MODEL_BATCH_UPDATE')")
                );
            }
            let sql = format!(
                "EXPLAIN {} SELECT * FROM filtered ORDER BY occurred_at DESC,id DESC LIMIT 50",
                f.cte
            );
            let plan = if db.database_url().starts_with("postgres") {
                diesel::sql_query(sql)
                    .load::<PgPlan>(
                        &mut diesel::PgConnection::establish(db.database_url()).unwrap(),
                    )
                    .unwrap()
                    .into_iter()
                    .map(|v| v.detail)
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                diesel::sql_query(sql.replacen("EXPLAIN ", "EXPLAIN QUERY PLAN ", 1))
                    .load::<SqlitePlan>(
                        &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
                    )
                    .unwrap()
                    .into_iter()
                    .map(|v| v.detail)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            println!("operation-record-plan {name}:\n{plan}");
            if let Some(index) = index {
                assert!(plan.contains(index), "{name}: {plan}");
            }
            assert!(!plan.contains("operation_audit_stage"));
        }
        db.runtime().close_and_drain().await;
    }
    #[tokio::test]
    async fn sqlite_actual_metadata_and_candidate_query_plans() {
        plans(TestDatabase::new_sqlite_default("operation-read-plans.sqlite").await).await;
    }
    #[tokio::test]
    #[ignore = "dedicated phase3 PostgreSQL17 query plans"]
    async fn postgres_actual_metadata_and_candidate_query_plans() {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
        crate::test_support::source29::postgres::validate_url(&url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            crate::test_support::source29::postgres::DATABASE,
            "postgres",
        );
        plans(TestDatabase::new_postgres(&url).await).await;
    }
}
