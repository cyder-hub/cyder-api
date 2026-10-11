//! Native timings match the original benchmark's pre-ingest seed phase.
//! The later ingester and its resource/oracle workload are intentionally omitted.
use super::{Shape, observe};
use serde_json::json;

pub async fn run(sqlite: bool) {
    let backend = if sqlite { "sqlite" } else { "postgres17" };
    println!(
        "OPT_NATIVE_CONTEXT {}",
        json!({
            "backend":backend,"schema_epoch":3,"debug_assertions":cfg!(debug_assertions),
            "sample_sizes":[32,256,1024],"shapes":["dense","sparse"],
            "profiles":["plain","key_probe"],"warmups":1,"measurements":5,
            "source_request_ceiling":1024,"phase":"original pre-ingest native seed",
            "profile_note":"Both original profiles install any key probe after native timing; labels preserve independent original sample groups",
            "instrumentation":false,"ingest_resource_acceptance":false,
            "million":"SKIPPED_NOT_REQUIRED","hundred_thousand":"NOT_RUN","capacity_claim":false
        })
    );
    for shape in [Shape::Dense, Shape::Sparse] {
        for requests in [32, 256, 1024] {
            for profile in ["plain", "key_probe"] {
                for sample in 0..=5 {
                    let (db, ids, native_terminal_us) = super::seed::populate_observed(
                        super::fresh_database(sqlite).await,
                        shape,
                        requests,
                    )
                    .await;
                    assert_eq!(ids.len(), requests);
                    assert_eq!(native_terminal_us.len(), requests - 8);
                    crate::summary::audit(&db);
                    let facts = observe::source_digest(&db);
                    let context = observe::context(&db);
                    assert_eq!(observe::source_digest(&db), facts);
                    println!(
                        "OPT_NATIVE_SAMPLE {}",
                        json!({
                            "backend":backend,"shape":shape,"requests":requests,"profile":profile,
                            "sample":sample,"warmup":sample==0,"native_terminal_us":native_terminal_us,
                            "source_digest":facts,"database_context":context,
                            "native_receipts":"persisted through unchanged graph validation and durable transaction",
                            "summary_audit":"passed","read_only_source_digest":"preserved",
                            "limits":"Native phase only; full projection oracle and ingest resource sampling omitted; no claims for those phases"
                        })
                    );
                    db.runtime().close_and_drain().await;
                }
            }
        }
    }
}
