//! These repository-backed projector cases belong to task15/26 server acceptance.
use super::*;
use cyder_database::{
    TestDatabase, catalog::CatalogRepository as Catalog, query::RequestQueryRepository as Requests,
    terminal::TerminalStore, test_support::terminal as fixture,
};
use cyder_domain::cost::{
    accounting::AccountingMode,
    pricing_adjustment::PricingAdjustment,
    rating::{FrozenAdjustment, FrozenOwnerPricing, request::FrozenRequestPricing},
};
use serde_json::Value;

fn no_internal_references(value: &Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                assert!(
                    ![
                        "rate_card_id",
                        "rate_card_version_id",
                        "pricing_adjustment_id",
                        "billing_profile_version_id",
                        "model_version_id",
                        "fx_rate_fact_id",
                        "accounting_flags",
                        "accounting_mode",
                        "secret_ciphertext",
                    ]
                    .contains(&key.as_str()),
                    "private reference {key} escaped"
                );
                no_internal_references(value);
            }
        }
        Value::Array(items) => items.iter().for_each(no_internal_references),
        _ => (),
    }
}

fn hidden(owner: &Value) {
    assert!(owner["pricing"].is_null());
    for field in ["usage", "images"] {
        for item in owner[field].as_array().unwrap() {
            assert!(item.get("price").is_none());
            assert!(item.get("issues").is_none());
        }
    }
}

async fn verify(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(32,30,10,'VALUATION_ONLY',100,1),(33,30,10,'WALLET_ONLY',100,1),(34,30,10,'WALLET_AND_COST',100,1),(42,40,20,'COST_ONLY',200,1)").await.unwrap();
    Catalog::insert_adjustment(
        &db,
        PricingAdjustment {
            id: 400,
            model_id: 10,
            name: "Known zero".into(),
            description: None,
            factor_permille: 0,
            starts_at: 1,
            ends_at: 200,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let mut cases = vec![];
    for mode in [
        AccountingMode::CostOnly,
        AccountingMode::ValuationOnly,
        AccountingMode::WalletOnly,
        AccountingMode::WalletAndCost,
    ] {
        for tool_wallet in [false, true] {
            cases.push((mode, tool_wallet, 0, false, false));
        }
    }
    // Positive partial, partial known zero, settled zero and unknown price.
    cases.extend([
        (AccountingMode::WalletOnly, false, 1, false, false),
        (AccountingMode::WalletOnly, false, 1, true, false),
        (AccountingMode::WalletOnly, false, 0, true, false),
        (AccountingMode::WalletOnly, false, 0, false, true),
    ]);
    let mut saved = vec![];
    for (index, (mode, tool_wallet, output, zero, unavailable)) in cases.into_iter().enumerate() {
        let base = fixture::input_with_tool(90_000 + index as i64);
        let original = base.pricing().unwrap();
        let mut primary = original.primary().draft().clone();
        primary.mode = mode;
        primary.billing_profile_version_id = FactId::try_new(match mode {
            AccountingMode::CostOnly => 31,
            AccountingMode::ValuationOnly => 32,
            AccountingMode::WalletOnly => 33,
            AccountingMode::WalletAndCost => 34,
        })
        .unwrap();
        if zero {
            primary.adjustment =
                Some(FrozenAdjustment::try_new(FactId::try_new(400).unwrap(), 0).unwrap());
        }
        if unavailable {
            primary.card = None;
        }
        let mut tool = original.tools().next().unwrap().draft().clone();
        if !tool_wallet {
            tool.mode = AccountingMode::CostOnly;
            tool.billing_profile_version_id = FactId::try_new(42).unwrap();
        }
        let pricing = FrozenRequestPricing::try_new(
            100,
            FrozenOwnerPricing::try_new(primary).unwrap(),
            [(2, FrozenOwnerPricing::try_new(tool).unwrap())]
                .into_iter()
                .collect(),
            (mode.requires_wallet() || tool_wallet).then_some(MoneyCurrency::Usd),
            original.fx(),
        )
        .unwrap();
        let input = fixture::rated_input(
            base.terminal().input().clone(),
            fixture::normalized_usage(output, 1),
            Some(pricing),
        );
        let id = input
            .terminal()
            .input()
            .record
            .request_id
            .as_str()
            .to_owned();
        TerminalStore::persist(&db, input).await.unwrap();
        assert!(
            Requests::get_user_detail(&db.runtime(), 8, id.clone())
                .await
                .unwrap()
                .is_none()
        );
        let detail = Requests::get_user_detail(&db.runtime(), 7, id.clone())
            .await
            .unwrap()
            .unwrap();
        let value = serde_json::to_value(project(&detail).unwrap()).unwrap();
        no_internal_references(&value);
        assert_eq!(value["tools"].as_array().unwrap().len(), 1);
        assert_eq!(
            value["tools"][0]["images"][0]["result_id"],
            detail.tools[0].billing.images[0].result_id
        );
        if mode.requires_wallet() {
            let price = &value["pricing"];
            assert!(price.is_object());
            assert_eq!(
                price["subtotal_after_picos"],
                if zero || unavailable { "0" } else { "10" }
            );
            assert_eq!(
                price["wallet_amount_picos"],
                if zero || unavailable { "0" } else { "10" }
            );
            if zero {
                assert_eq!(price["adjustment_factor_permille"], 0);
            }
            if unavailable {
                assert_eq!(price["status"], "UNRATED");
            }
            assert_eq!(
                price["wallet_settlement_status"],
                detail.summary.data.primary_wallet_settlement_status
            );
        } else {
            hidden(&value);
            assert!(value["request_charge"].is_null());
            assert!(
                !value["usage"].as_array().unwrap().is_empty(),
                "observed quantities stay visible"
            );
        }
        let tool = &value["tools"][0];
        if tool_wallet {
            assert_eq!(tool["pricing"]["currency"], "CNY");
            assert_eq!(tool["pricing"]["subtotal_after_picos"], "7");
            assert_eq!(tool["pricing"]["usd_amount_picos"], "1");
            assert_eq!(tool["pricing"]["wallet_amount_picos"], "1");
            assert_eq!(tool["pricing"]["fx"]["numerator"], "1");
            assert_eq!(tool["pricing"]["fx"]["denominator"], "7");
        } else {
            hidden(tool);
        }
        saved.push((id, value));
    }
    assert!(
        Requests::get_user_detail(
            &db.runtime(),
            7,
            "00000000-0000-0000-0000-000000999999".into()
        )
        .await
        .unwrap()
        .is_none()
    );
    db.execute_transactional_fixture_batch("UPDATE api_key SET is_enabled=FALSE,revoked_at=200,updated_at=200,revision=revision+1 WHERE id=50; UPDATE api_key_credential SET api_key_hash=NULL,revoked_at=200,secret_ciphertext=NULL,secret_nonce=NULL,secret_key_fingerprint=NULL WHERE id=52; UPDATE model_billing_profile SET current_version_id=34,updated_at=200,revision=revision+1 WHERE id=30; UPDATE model_billing_profile SET current_version_id=42,updated_at=200,revision=revision+1 WHERE id=40; INSERT INTO fx_rate_fact VALUES(501,'CNY',21,1,'MANUAL',NULL,NULL,200)").await.unwrap();
    for (id, before) in saved {
        let detail = Requests::get_user_detail(&db.runtime(), 7, id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::to_value(project(&detail).unwrap()).unwrap(),
            before,
            "saved owner flags and saved FX govern history after Key/profile/FX changes"
        );
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

#[tokio::test]
async fn sqlite_saved_wallet_visibility_is_owner_scoped_and_immutable() {
    verify(TestDatabase::new_sqlite_default("saved-wallet-privacy.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
async fn postgres_saved_wallet_visibility_is_owner_scoped_and_immutable() {
    let resource = cyder_database::test_support::fresh::OwnedPostgres::new();
    verify(TestDatabase::new_postgres(resource.url()).await).await;
}
