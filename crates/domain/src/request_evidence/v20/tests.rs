use crate::{
    cost::accounting::AccountingMode,
    request_evidence::v19::{EvidenceEnvelopeV19, tests::input},
    user::UserIdentity,
};

use super::*;

#[test]
fn v20_digest_freezes_user_id_and_username_without_changing_cost_or_settlement() {
    let graph = input(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    let old = EvidenceEnvelopeV19::try_new(graph.clone()).unwrap();
    let first = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(42, "chen").unwrap(),
        graph: graph.clone(),
    })
    .unwrap();
    let repeat = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(42, "chen").unwrap(),
        graph: graph.clone(),
    })
    .unwrap();
    assert_eq!(first.content_digest(), repeat.content_digest());
    assert_eq!(first.canonical_bytes(), repeat.canonical_bytes());
    assert_eq!(first.graph().content_digest(), old.content_digest());
    assert_eq!(first.graph().cost_fact(), old.cost_fact());
    assert_eq!(first.graph().terminal_credit(), old.terminal_credit());
    let changed_id = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(43, "chen").unwrap(),
        graph: graph.clone(),
    })
    .unwrap();
    let changed_username = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(42, "other").unwrap(),
        graph,
    })
    .unwrap();
    assert_ne!(first.content_digest(), changed_id.content_digest());
    assert_ne!(first.content_digest(), changed_username.content_digest());
    let canonical: serde_json::Value = serde_json::from_slice(first.canonical_bytes()).unwrap();
    assert_eq!(canonical["schema_version"], 20);
    assert_eq!(canonical["user_identity"]["user_id"], 42);
    assert_eq!(canonical["user_identity"]["username"], "chen");
    assert_eq!(canonical["cost_fact"]["schema_version"], 6);
    assert_eq!(canonical["rating_context"]["schema_version"], 5);
}

#[test]
fn v20_rejects_forged_v19_graph_and_keeps_pre_dispatch_shape() {
    let mut graph = input(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    graph
        .terminal_credit
        .as_mut()
        .unwrap()
        .transaction
        .as_mut()
        .unwrap()
        .amount_picos -= 1;
    assert!(matches!(
        EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
            user_identity: UserIdentity::try_new(42, "chen").unwrap(),
            graph,
        }),
        Err(EvidenceV20Error::Graph(
            EvidenceV19Error::CreditSettlementMismatch
        ))
    ));
    let graph = input(AccountingMode::CostOnly, AccountingMode::ValuationOnly);
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(42, "chen").unwrap(),
        graph,
    })
    .unwrap();
    assert!(envelope.graph().terminal_credit().is_none());
}
