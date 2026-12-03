//! Native statistics fixtures use current producer observations and the atomic Store.
use cyder_database::{
    TestDatabase,
    terminal::{TerminalRequestInput, TerminalStore},
    test_support::terminal as fixture,
    user::{UserKeyRepository, UserKeySnapshot},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    enums::*,
    request_evidence::facts::*,
    usage::{observation::*, owners::*},
};

pub(crate) fn cancelled(
    database: &TestDatabase,
    key: &UserKeySnapshot,
    received_at: i64,
) -> TerminalRequestInput {
    let record = database.runtime().id_generator().generate_id();
    let template = fixture::input(record, AccountingMode::CostOnly, None);
    let mut g = template.terminal().input().clone();
    g.artifacts.clear();
    let r = &mut g.record;
    r.user_id = FactId::try_new(key.user_id).unwrap();
    r.api_key_id = Some(FactId::try_new(key.id).unwrap());
    r.api_key_credential_id = Some(FactId::try_new(key.credential_id).unwrap());
    r.model_id = None;
    r.model_version_id = None;
    r.provider_id = None;
    r.provider_version_id = None;
    r.provider_credential_id = None;
    r.api_id = None;
    r.requested_model_name = Some("unidentified-call".into());
    r.status = RequestRecordStatus::Cancelled;
    r.upstream_outcome = UpstreamOutcome::NotDispatched;
    r.actual_response_mode = ActualResponseMode::NotFormed;
    r.visibility = ResponseVisibility::NotVisible;
    r.upstream_http_status = None;
    r.error_code = Some(ProxyErrorCode::ClientCancelledError);
    r.received_at = received_at;
    r.persisted_at = received_at + 1;
    r.total_duration_ms = 1;
    g.record.upstream_request_sent_after_ms = None;
    g.data.first_response_body_after_ms = None;
    g.data.first_token_after_ms = None;
    g.data.detail_json = serde_json::from_value(serde_json::json!({
        "terminal_stage":"PRE_DISPATCH","error_summary":"SECRET_UPSTREAM_FAILURE"
    }))
    .unwrap();
    fixture::rated_input(g, NormalizedRequestUsage::default(), None)
}

pub(crate) async fn seed(database: &TestDatabase) -> UserKeySnapshot {
    fixture::seed(database, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(database).await;
    let key = UserKeyRepository::get_by_id(database, 50).await.unwrap();
    let value = fixture::input_with_tool(1001);
    let mut observation = RequestUsageObservation::default();
    let mut primary = UsageComponentObservation::new(
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            cyder_domain::model::BillingScene::Conversation,
            1,
            10,
            11,
            "native-terminal",
            "upstream",
        )
        .unwrap(),
        UsageProducerProfile::OpenAiConversation,
    )
    .unwrap();
    for (key, n) in [(TOKEN_INPUT_STANDARD, 10), (TOKEN_OUTPUT_STANDARD, 0)] {
        primary
            .observe_quantity(
                key,
                n,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    primary.observe_terminal();
    observation.add_component(primary).unwrap();
    let mut tool = UsageComponentObservation::new(
        UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            cyder_domain::model::BillingScene::HostedImageTool,
            1,
            20,
            21,
            "native-tool",
            "tool-upstream",
        )
        .unwrap(),
        UsageProducerProfile::HostedImageTool,
    )
    .unwrap();
    tool.observe_quantity(
        IMAGE_OUTPUT_FINAL,
        1,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
    tool.observe_image_result(
        ImageResultIdentity::new("statistics-tool", "result-1").unwrap(),
        ImageResultClass::Final,
        ImageResultSource::ProviderResponse,
        None,
        true,
        true,
    )
    .unwrap();
    tool.observe_execution();
    tool.observe_terminal();
    observation.add_component(tool).unwrap();
    let usage =
        normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.received_at = 120000;
    graph.record.persisted_at = 120010;
    graph.data.detail_json.upstream_request_sent_at = Some(120000);
    TerminalStore::persist(
        database,
        fixture::rated_input(graph, usage, value.pricing().cloned()),
    )
    .await
    .unwrap();
    let value = fixture::input(1002, AccountingMode::WalletAndCost, None);
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.status = RequestRecordStatus::Error;
    graph.record.upstream_outcome = UpstreamOutcome::Failed;
    graph.record.upstream_http_status = Some(500);
    graph.record.error_code = Some(ProxyErrorCode::UpstreamServiceError);
    graph.record.received_at = 119000;
    graph.record.persisted_at = 119020;
    graph.record.total_duration_ms = 20;
    graph.data.detail_json.upstream_request_sent_at = Some(119000);
    graph.data.detail_json.terminal_stage = TerminalStage::Upstream;
    TerminalStore::persist(
        database,
        fixture::rated_input(
            graph,
            fixture::token_observations(&value),
            value.pricing().cloned(),
        ),
    )
    .await
    .unwrap();
    TerminalStore::persist(database, cancelled(database, &key, 118000))
        .await
        .unwrap();
    key
}
