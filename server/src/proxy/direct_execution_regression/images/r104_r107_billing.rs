//! R10.4/R10.7 terminal billing regression: dispatch-time admission, terminal
//! rating, Credit settlement and Artifact closure for the new operations.
//!
//! Every case enters through a public protocol surface, uses the real Router
//! with a loopback mock upstream, and then reads the persisted V22 unified price,
//! usage, actual debit and Artifact facts. Platform `cost`/`cost_details` stay
//! visible in the delivered body and never change an internal amount.

use super::*;
use cyder_database::credit_account::CreditAccountRepository;
use cyder_database::request_artifact::v22::RequestArtifactRepositoryV22;
use cyder_database::statistics::StatisticsRepository;
use cyder_domain::cost::rate_card::v2::{
    ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2,
};
use cyder_domain::request_evidence::{ArtifactCaptureOutcomeV4, ArtifactFailureCodeV4};

fn all_openrouter_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
        ModelCapability::ImageGeneration,
        ModelCapability::ImageEdit,
        ModelCapability::Embedding,
        ModelCapability::Rerank,
    ])
}

fn fixture(name: &str) -> Value {
    let bytes: &[u8] = match name {
        "chat" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-chat-response.json"
        ))
        .as_slice(),
        "embeddings" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-embeddings-response.json"
        ))
        .as_slice(),
        "rerank" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-rerank-response.json"
        ))
        .as_slice(),
        "images" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-images-response.json"
        ))
        .as_slice(),
        "images-svg" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-images-svg-response.json"
        ))
        .as_slice(),
        other => panic!("unknown R10.4/R10.7 billing fixture {other}"),
    };
    serde_json::from_slice(bytes).unwrap()
}

/// Meters exactly the declared scenes with an explicit flat price per selector.
async fn meter_scenes(
    fixture: &ImageRouterFixture,
    scenes: &[(BillingScene, Vec<(UsageQuantityKey, i64)>)],
) {
    let mut latest_effective_from = 0;
    for (scene, items) in scenes {
        let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 1_000;
        latest_effective_from = latest_effective_from.max(effective_from);
        let card = fixture.app_state.admin().rate_card.create_v5(CreateRateCardV5Input {
                name: format!("R10.4/R10.7 {scene:?} {}", fixture.physical_model_id),
                description: Some("R10.4/R10.7 metered evidence regression".to_owned()),
                scene: *scene,
                currency_code: "USD".to_owned(),
                effective_from,
                schedule_id: None,
                pricing: PricingPayloadV5 {
                    standard: Some(PriceProfileV5 {
                        tier_mode: TierModeV5::None,
                        base: PriceBandV5 {
                            min_basis_quantity: 0,
                            items: items
                                .iter()
                                .map(|(key, amount_picos)| PriceItemV5 {
                                    selector: PriceSelectorV2::Usage { key: *key },
                                    unit_price: UnitPriceV5::Flat {
                                        amount_picos: amount_picos.checked_mul(cyder_domain::cost::rate_card::v5::fixed_pricing_quantity(PriceSelectorV2::Usage {key:*key})).expect("fixed-unit synthetic price"),

                                    },
                                    charge_trigger: None,
                                })
                                .collect(),
                        },
                        tiers: Vec::new(),
                    }),
                    scheduled: None,
                },
            })
            .await
            .expect("metered Rate Card create");
        fixture
            .app_state
            .admin()
            .model
            .update_billing_profile(
                fixture.physical_model_id,
                *scene,
                UpdateBillingProfileInput {
                    expected_revision: 0,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: AccountingMode::WalletAndCost,
                        rate_card_id: Some(card.id),
                    },
                },
            )
            .await
            .expect("metered billing profile update");
    }
    let wait_ms = latest_effective_from
        .saturating_sub(chrono::Utc::now().timestamp_millis())
        .saturating_add(5);
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(wait_ms).unwrap_or_default(),
    ))
    .await;
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
}

fn token_partition(
    measure: UsageMeasure,
    direction: UsageDirection,
    cache: UsageCache,
    purpose: UsagePurpose,
) -> UsageQuantityKey {
    UsageQuantityKey {
        measure,
        direction,
        modality: if measure == UsageMeasure::Image {
            UsageModality::Image
        } else {
            UsageModality::Text
        },
        cache,
        purpose,
        scope: UsageObservationScope::Component,
    }
}

/// Reads a persisted request record after the evidence writer flushed it.
async fn persisted_record(
    fixture: &ImageRouterFixture,
    request_id: &str,
) -> cyder_database::query_v2::v22::RequestDetailV22 {
    fixture.committed_terminal(request_id).await;
    cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_detail(
        fixture.database(),
        request_id.to_owned(),
    )
    .await
    .unwrap()
}

fn primary_issues(
    record: &cyder_database::query_v2::v22::RequestDetailV22,
) -> Vec<&cyder_domain::request_evidence::v22::PricingIssueV22> {
    record
        .billing
        .issues
        .iter()
        .chain(record.billing.usage.iter().flat_map(|q| q.issues.iter()))
        .chain(
            record
                .billing
                .images
                .iter()
                .flat_map(|image| image.issues.iter()),
        )
        .collect()
}

/// The platform's aggregate input-token total (`prompt_tokens`).
fn aggregate_input_total() -> UsageQuantityKey {
    UsageQuantityKey {
        measure: UsageMeasure::Token,
        direction: UsageDirection::Input,
        modality: UsageModality::All,
        cache: UsageCache::Aggregate,
        purpose: UsagePurpose::Standard,
        scope: UsageObservationScope::Component,
    }
}

/// The platform's image-output token count (`completion_tokens`).
fn image_output_tokens() -> UsageQuantityKey {
    UsageQuantityKey {
        measure: UsageMeasure::Token,
        direction: UsageDirection::Output,
        modality: UsageModality::Image,
        cache: UsageCache::NotApplicable,
        purpose: UsagePurpose::Standard,
        scope: UsageObservationScope::Component,
    }
}

async fn settled_amount(fixture: &ImageRouterFixture, request_id: &str, operation: &str) -> i64 {
    fixture
        .assert_v23(request_id, operation, "SUCCESS", true)
        .await;
    let request = persisted_record(fixture, request_id).await;
    let issues = primary_issues(&request);
    assert!(
        issues.is_empty(),
        "a settled request must carry no rating issue: {issues:?}"
    );
    assert_eq!(
        request.summary.data.wallet_settlement_status, "SETTLED",
        "{request:?}"
    );
    assert!(
        request.billing.tool.is_none(),
        "one primary owner per ordinary operation"
    );
    assert_eq!(
        request.summary.record.model_id,
        Some(fixture.physical_model_id)
    );
    assert_eq!(request.summary.data.pricing_status, "RATED");
    let amount = request
        .summary
        .data
        .pricing_amount_picos
        .expect("known rated amount");
    assert_eq!(request.summary.data.wallet_amount_picos, amount);
    assert_eq!(
        request
            .pricing_amounts()
            .unwrap()
            .0
            .subtotal_after_picos
            .unwrap()
            .get(),
        amount
    );
    amount
}

/// The persisted text of a typed enum, exactly as the writer stores it.
fn enum_text<T: serde::Serialize>(value: &T) -> String {
    match serde_json::to_value(value).unwrap() {
        Value::String(text) => text,
        other => panic!("a usage enum must serialize to a string: {other}"),
    }
}

async fn quantity_of(
    fixture: &ImageRouterFixture,
    request_id: &str,
    key: UsageQuantityKey,
) -> Option<i64> {
    let record = persisted_record(fixture, request_id).await;
    record
        .billing
        .usage
        .clone()
        .into_iter()
        .find(|row| {
            record.billing.tool.is_none()
                && row.measure == key.measure
                && row.direction == key.direction
                && row.cache_kind == key.cache
                && row.purpose == key.purpose
        })
        .and_then(|row| row.quantity.map(|n| n.get()))
}

#[tokio::test]
async fn r104_r107_openrouter_token_and_image_operations_settle_exact_amounts() {
    let upstream = MockUpstream::spawn_json_routes(vec![
        ("/api/v1/chat/completions", fixture("chat")),
        ("/api/v1/embeddings", fixture("embeddings")),
        ("/api/v1/rerank", fixture("rerank")),
        ("/api/v1/images", fixture("images")),
    ])
    .await;
    let fixture = ImageRouterFixture::new(
        "r104-billing-exact-amounts.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        all_openrouter_capabilities(),
    )
    .await;
    meter_scenes(
        &fixture,
        &[
            (
                BillingScene::Conversation,
                vec![
                    (TOKEN_INPUT_STANDARD, 2),
                    (
                        token_partition(
                            UsageMeasure::Token,
                            UsageDirection::Input,
                            UsageCache::Read,
                            UsagePurpose::Standard,
                        ),
                        1,
                    ),
                    (
                        token_partition(
                            UsageMeasure::Token,
                            UsageDirection::Input,
                            UsageCache::Write,
                            UsagePurpose::Standard,
                        ),
                        1,
                    ),
                    (TOKEN_OUTPUT_STANDARD, 3),
                    // The conversation scene declares its input-reference
                    // selector; this answer carries none, so it is priced at
                    // zero instead of being left without a price.
                    (
                        token_partition(
                            UsageMeasure::Image,
                            UsageDirection::Input,
                            UsageCache::NotApplicable,
                            UsagePurpose::ReferenceImage,
                        ),
                        0,
                    ),
                    (IMAGE_OUTPUT_FINAL, 500),
                ],
            ),
            (BillingScene::Embedding, vec![(TOKEN_INPUT_STANDARD, 3)]),
            (BillingScene::Rerank, vec![(TOKEN_INPUT_STANDARD, 4)]),
            (
                BillingScene::ImageGeneration,
                vec![
                    // The platform declares image tokens next to the delivered
                    // images; both are real usage and both need a price even
                    // when the operator charges only per image.
                    (aggregate_input_total(), 0),
                    (image_output_tokens(), 0),
                    (IMAGE_OUTPUT_FINAL, 5),
                ],
            ),
            (
                BillingScene::ImageEdit,
                vec![
                    (aggregate_input_total(), 0),
                    (image_output_tokens(), 0),
                    (IMAGE_OUTPUT_FINAL, 600),
                ],
            ),
        ],
    )
    .await;
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    let model = fixture.requested_model.clone();

    // 1. A Chat answer with cache read/write, contained reasoning tokens and two
    //    native images on the primary component.
    let (response, chat_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({
                "model": model,
                "messages": [{"role": "user", "content": "draw something"}],
                "modalities": ["image", "text"]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The platform's own monetary fields stay in the delivered body...
    assert_eq!(body["usage"]["cost"], 0.00042);
    assert_eq!(
        body["usage"]["cost_details"]["upstream_inference_cost"],
        0.00042
    );
    // ...and the two native images are counted per image on component 1.
    assert_eq!(
        quantity_of(
            &fixture,
            &chat_id,
            token_partition(
                UsageMeasure::Image,
                UsageDirection::Output,
                UsageCache::NotApplicable,
                UsagePurpose::FinalImage,
            ),
        )
        .await,
        Some(2)
    );
    assert_eq!(
        quantity_of(
            &fixture,
            &chat_id,
            token_partition(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageCache::Uncached,
                UsagePurpose::Standard,
            ),
        )
        .await,
        Some(72)
    );
    assert_eq!(
        quantity_of(
            &fixture,
            &chat_id,
            token_partition(
                UsageMeasure::Token,
                UsageDirection::Input,
                UsageCache::Write,
                UsagePurpose::Standard,
            ),
        )
        .await,
        Some(16)
    );
    // 72 uncached x 2 + 32 read x 1 + 16 write x 1 + 64 output x 3 + 2 images x 500
    let chat_amount = settled_amount(&fixture, &chat_id, "CONVERSATION").await;
    assert_eq!(chat_amount, 1_384);
    // The contained reasoning detail is never charged a second time: the two
    // chargeable output facts are the 64 standard tokens and the image count.
    let chat_record = persisted_record(&fixture, &chat_id).await;
    let chat_issues = primary_issues(&chat_record);
    assert!(chat_issues.is_empty(), "{chat_issues:?}");

    // 2. Embeddings meter the declared prompt/total tokens once.
    let (response, embeddings_id) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model": model, "input": ["first", "second"]}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["usage"]["cost"], 0.000004);
    assert_eq!(
        settled_amount(&fixture, &embeddings_id, "EMBEDDING").await,
        48
    );

    // 3. Rerank meters `total_tokens` only; `search_units` is not a token.
    let (response, rerank_id) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({"model": model, "query": "gateway", "documents": ["first", "second"]}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["usage"]["search_units"], 1);
    assert_eq!(settled_amount(&fixture, &rerank_id, "RERANK").await, 600);

    // 4. Independent image generation prices the delivered images per image.
    let (response, generation_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": model, "prompt": "four formats", "n": 4, "resolution": "1K"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 4);
    assert_eq!(
        settled_amount(&fixture, &generation_id, "IMAGE_GENERATION").await,
        20
    );
    let generation_record = persisted_record(&fixture, &generation_id).await;
    let results = generation_record.billing.images.clone();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|result| {
        result.result_class == cyder_domain::usage::v2::ImageResultClass::Final
            && generation_record.summary.display.channel_type.as_deref() == Some("OPENROUTER")
            && result
                .spec
                .as_ref()
                .and_then(|spec| spec.resolution.as_ref())
                .is_some_and(|label| label.value == "1K")
            && result
                .spec
                .as_ref()
                .and_then(|spec| spec.dimensions.as_ref())
                .is_none()
    }));

    // 5. An edit with a data URL and a URL-only reference stays on its own
    //    scene and never downloads the remote reference.
    let (response, edit_id) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model": model,
                "prompt": "repaint this scene",
                "images": [
                    {"image_url": "data:image/png;base64,aW5saW5lLXBuZy1ieXRlcw=="},
                    {"image_url": "https://images.example.invalid/source-photo.jpg"}
                ]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        settled_amount(&fixture, &edit_id, "IMAGE_EDIT").await,
        2_400
    );
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 5);
    let wire: Value = serde_json::from_slice(&requests[4].body).unwrap();
    assert_eq!(
        wire["input_references"][1]["image_url"]["url"],
        "https://images.example.invalid/source-photo.jpg"
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.path == "/api/v1/images")
            .count(),
        2,
        "generation and edit share the platform's single images route"
    );

    // The whole chain debits exactly the sum of the five rated components.
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let expected_total = 1_384 + 48 + 600 + 20 + 2_400;
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - expected_total
    );
    assert_eq!(
        after.amounts().consumed(),
        before.amounts().consumed() + expected_total
    );
    assert_eq!(after.amounts().unknown_exposure_count(), 0);

    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("openrouter accounting statistics password")
        .await
        .unwrap();
    let access = &tokens.access_token;
    let all = super::accounting::manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "VALUATION",
        json!({}),
    )
    .await;
    assert_eq!(all["current"]["totals"]["requests"]["total"], "5");
    assert_eq!(
        super::accounting::statistics_money(&all)["known_usd_picos"],
        expected_total.to_string()
    );
    for (operation, amount) in [
        ("CONVERSATION", 1_384),
        ("EMBEDDING", 48),
        ("RERANK", 600),
        ("IMAGE_GENERATION", 20),
        ("IMAGE_EDIT", 2_400),
    ] {
        let page = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "WALLET_DEBIT",
            json!({ "operation": operation }),
        )
        .await;
        assert_eq!(
            page["current"]["totals"]["requests"]["total"], "1",
            "{operation}"
        );
        assert_eq!(
            super::accounting::statistics_money(&page)["known_usd_picos"],
            amount.to_string(),
            "{operation}"
        );
        if operation == "CONVERSATION" {
            assert_eq!(
                page["current"]["totals"]["tokens"]["uncached_input"]["known_sum"],
                "72"
            );
            assert_eq!(
                page["current"]["totals"]["tokens"]["cache_read_input"]["known_sum"],
                "32"
            );
            assert_eq!(
                page["current"]["totals"]["tokens"]["cache_write_input"]["known_sum"],
                "16"
            );
            assert_eq!(
                page["current"]["totals"]["tokens"]["output"]["known_sum"],
                "64"
            );
            assert_eq!(
                page["current"]["totals"]["tokens"]["total_known_lower_bound"],
                "184"
            );
        }
    }

    upstream.stop().await;
    fixture.close().await;
}

/// Meters an image scene with a price table keyed by the delivered pixel size.
async fn meter_spec_table(fixture: &ImageRouterFixture, amount_picos: i64) {
    let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 1_000;
    let card = fixture
        .app_state
        .admin()
        .rate_card
        .create_v5(CreateRateCardV5Input {
            name: format!("R10.4/R10.7 spec table {}", fixture.physical_model_id),
            description: Some("R10.4/R10.7 image spec billing regression".to_owned()),
            scene: BillingScene::ImageGeneration,
            currency_code: "USD".to_owned(),
            effective_from,
            schedule_id: None,
            pricing: PricingPayloadV5 {
                standard: Some(PriceProfileV5 {
                    tier_mode: TierModeV5::None,
                    base: PriceBandV5 {
                        min_basis_quantity: 0,
                        items: vec![
                            PriceItemV5 {
                                selector: PriceSelectorV2::Usage {
                                    key: aggregate_input_total(),
                                },
                                unit_price: UnitPriceV5::Flat { amount_picos: 0 },
                                charge_trigger: None,
                            },
                            PriceItemV5 {
                                selector: PriceSelectorV2::Usage {
                                    key: image_output_tokens(),
                                },
                                unit_price: UnitPriceV5::Flat { amount_picos: 0 },
                                charge_trigger: None,
                            },
                            PriceItemV5 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPriceV5::SpecTable {
                                    dimensions: ImageSpecDimensionsV2 {
                                        pixel_size: true,
                                        resolution_tier: false,
                                        quality: false,
                                    },
                                    rows: vec![ImageSpecPriceRowV2 {
                                        spec: ImageSpecKeyV2 {
                                            width: Some(1024),
                                            height: Some(1024),
                                            resolution_tier: None,
                                            quality: None,
                                        },
                                        amount_picos,
                                    }],
                                    unmatched_spec_default_price: None,
                                },
                                charge_trigger: None,
                            },
                        ],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        })
        .await
        .expect("spec-table Rate Card create");
    fixture
        .app_state
        .admin()
        .model
        .update_billing_profile(
            fixture.physical_model_id,
            BillingScene::ImageGeneration,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(card.id),
                },
            },
        )
        .await
        .expect("spec-table billing profile update");
    let wait_ms = effective_from
        .saturating_sub(chrono::Utc::now().timestamp_millis())
        .saturating_add(5);
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(wait_ms).unwrap_or_default(),
    ))
    .await;
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
}

#[tokio::test]
async fn r104_r107_openrouter_svg_settles_flat_without_a_pixel_specification() {
    let upstream =
        MockUpstream::spawn_json_routes(vec![("/api/v1/images", fixture("images-svg"))]).await;
    let fixture = ImageRouterFixture::new(
        "r104-billing-svg-flat.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    meter_scenes(
        &fixture,
        &[(
            BillingScene::ImageGeneration,
            vec![
                (aggregate_input_total(), 0),
                (image_output_tokens(), 0),
                (IMAGE_OUTPUT_FINAL, 7),
            ],
        )],
    )
    .await;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model": fixture.requested_model,
                "prompt": "a vector mark",
                "n": 1,
                "resolution": "1K",
                "output_format": "svg"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The SVG payload is delivered with its own media type...
    assert_eq!(body["data"][0]["media_type"], "image/svg+xml");
    assert_eq!(
        body["data"][0]["b64_json"],
        "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI+PGNpcmNsZSBjeD0iMTIiIGN5PSIxMiIgcj0iMTAiLz48L3N2Zz4="
    );
    // ...and a flat per-image price settles without any pixel specification.
    assert_eq!(
        settled_amount(&fixture, &request_id, "IMAGE_GENERATION").await,
        7
    );
    let record = persisted_record(&fixture, &request_id).await;
    let results = record.billing.images.clone();
    assert_eq!(results.len(), 1);
    // The declared tier is kept as the gateway-observed spec; the SVG viewBox
    // is never converted into guessed pixels.
    assert_eq!(
        record.summary.display.channel_type.as_deref(),
        Some("OPENROUTER")
    );
    assert_eq!(
        results[0]
            .spec
            .as_ref()
            .and_then(|spec| spec.resolution.as_ref())
            .map(|label| label.value.as_str()),
        Some("1K")
    );
    assert!(
        results[0]
            .spec
            .as_ref()
            .and_then(|spec| spec.dimensions.as_ref())
            .is_none()
    );
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 7
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_spec_table_needs_a_trusted_specification() {
    let upstream =
        MockUpstream::spawn_json_routes(vec![("/api/v1/images", fixture("images"))]).await;
    let fixture = ImageRouterFixture::new(
        "r104-billing-spec-table.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    meter_spec_table(&fixture, 9).await;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();

    // 1. Without any declared specification the dispatch-time admission cannot
    //    select a price, so nothing is sent upstream and nothing is consumed.
    let (response, refused_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": fixture.requested_model, "prompt": "no spec", "n": 1}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert!(!status.is_success(), "{body}");
    assert!(
        upstream.requests().await.is_empty(),
        "an unpriceable image request must never reach the platform"
    );
    fixture
        .assert_v23(&refused_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    let refused = persisted_record(&fixture, &refused_id).await;
    assert!(refused.billing.usage.is_empty());
    assert!(refused.billing.request_charge.is_none());
    assert_eq!(refused.summary.data.pricing_amount_picos, Some(0));
    assert_eq!(refused.summary.data.wallet_amount_picos, 0);
    assert_eq!(refused.summary.data.pricing_status, "NOT_BILLABLE");
    let after_refusal =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        after_refusal.amounts().available(),
        before.amounts().available()
    );

    // 2. A declared pixel size passes admission, but the platform answer never
    //    reports the delivered size. The request-declared size is not a trusted
    //    terminal fact, so the specification price stays UnknownSpec while the
    //    business response is still delivered in full.
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model": fixture.requested_model,
                "prompt": "declared only",
                "n": 1,
                "size": "1024x1024"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 4);
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v23(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let request = persisted_record(&fixture, &request_id).await;
    // The declared token usage is priced, so the component is only partially
    // rated: the image price itself has no trusted specification.
    assert_eq!(
        Some(request.summary.data.wallet_settlement_status.as_str()),
        Some("PARTIALLY_SETTLED")
    );
    let issues = primary_issues(&request);
    assert!(
        issues.iter().any(|issue| issue.code
            == cyder_domain::request_evidence::v22::PricingIssueCodeV22::UnknownSpec),
        "a spec-table price without a trusted specification must stay unknown: {issues:?}"
    );
    assert!(request.billing.tool.is_none());
    assert_eq!(request.summary.data.pricing_status, "PARTIALLY_RATED");
    // Only explicitly zero-priced tokens contributed; images remain unpriced.
    assert_eq!(request.summary.data.pricing_amount_picos, Some(0));
    assert_eq!(request.summary.data.pricing_usd_amount_picos, Some(0));
    assert!(
        request
            .billing
            .images
            .iter()
            .all(|image| image.price.is_none())
    );
    // The undetermined amount is recorded as unknown exposure instead of a
    // fabricated zero.
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.amounts().available(), before.amounts().available());
    assert_eq!(
        after.amounts().unknown_exposure_count(),
        before.amounts().unknown_exposure_count() + 1
    );
    // The delivered image facts are kept even though the amount is unknown.
    let results = request.billing.images.clone();
    assert_eq!(results.len(), 4);
    assert!(
        results
            .iter()
            .all(|result| result.result_class == cyder_domain::usage::v2::ImageResultClass::Final)
    );

    upstream.stop().await;
    fixture.close().await;
}

/// One deliverable payload, one payload the OpenAI Images contract cannot
/// express, plus the platform's own usage and cost.
const OPENROUTER_IMAGES_PARTIAL_JSON: &[u8] = br#"{
  "created": 1748372430,
  "data": [
    { "b64_json": "UE5HQllURVM=", "media_type": "image/png" },
    { "b64_json": "bm90LWFuLWltYWdl", "media_type": "text/html" }
  ],
  "usage": { "prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3, "cost": 0.5 }
}"#;

#[tokio::test]
async fn r104_r107_openrouter_post_dispatch_failure_is_never_reported_as_free() {
    let upstream = MockUpstream::spawn_raw(
        "application/json",
        Bytes::from_static(OPENROUTER_IMAGES_PARTIAL_JSON),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r104-billing-post-dispatch-failure.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    meter_scenes(
        &fixture,
        &[(
            BillingScene::ImageGeneration,
            vec![
                (aggregate_input_total(), 1),
                (image_output_tokens(), 3),
                (
                    token_partition(
                        UsageMeasure::Image,
                        UsageDirection::Input,
                        UsageCache::NotApplicable,
                        UsagePurpose::ReferenceImage,
                    ),
                    0,
                ),
                (IMAGE_OUTPUT_FINAL, 5),
            ],
        )],
    )
    .await;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": fixture.requested_model, "prompt": "one bad payload", "n": 2}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert!(!status.is_success(), "{body}");
    // The one dispatch really happened and produced real platform consumption.
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v23(&request_id, "IMAGE_GENERATION", "ERROR", true)
        .await;
    let request = persisted_record(&fixture, &request_id).await;
    assert!(request.summary.record.error_code.is_some(), "{request:?}");
    // The platform's usage cannot be trusted from an answer the gateway refused
    // to deliver, so it stays explicitly unknown instead of becoming zero.
    let quantities = request.billing.usage.clone();
    assert!(
        quantities.iter().any(|row| {
            row.quantity.is_none()
                && row.unknown_reason
                    == Some(cyder_domain::usage::v2::UsageUnknownReason::TerminalNotObserved)
        }),
        "{quantities:?}"
    );
    assert!(
        request.summary.data.primary_pricing_issue_flags & 2 != 0,
        "missing quantity pricing impact remains explicit"
    );
    // The platform's own `cost` of 0.5 never becomes an internal amount.
    assert_ne!(request.summary.data.pricing_amount_picos, Some(500));
    assert_ne!(request.summary.data.pricing_amount_picos, Some(5));
    // No image was delivered, so no per-image fact is invented either.
    assert!(request.billing.images.clone().is_empty());
    // A real zero-image input contributes a known zero while terminal quantities remain unknown.
    assert!(request.billing.rate_card_version_id.is_some());
    assert_eq!(
        request.summary.data.wallet_settlement_status,
        "PARTIALLY_SETTLED"
    );
    assert_eq!(request.summary.data.pricing_status, "PARTIALLY_RATED");
    assert_eq!(request.summary.data.pricing_amount_picos, Some(0));
    assert!(
        request
            .billing
            .usage
            .iter()
            .any(|q| q.quantity.map(|n| n.get()) == Some(0)
                && q.source == Some(cyder_domain::usage::v2::UsageQuantitySource::GatewayObserved)),
        "known zero retains the actual measured quantity; no zero unit price is synthesized"
    );
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.amounts().available(), before.amounts().available());
    assert_eq!(
        after.amounts().unknown_exposure_count(),
        before.amounts().unknown_exposure_count() + 1
    );
    // The raw platform body stays readable for the operator even though it was
    // refused downstream.
    let captured = read_artifact_identity(
        fixture.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
    )
    .await;
    assert_eq!(captured.as_ref(), OPENROUTER_IMAGES_PARTIAL_JSON);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_artifact_capture_failure_does_not_change_the_response() {
    let upstream =
        MockUpstream::spawn_json_routes(vec![("/api/v1/images", fixture("images"))]).await;
    let fixture = ImageRouterFixture::new(
        "r104-billing-artifact-unavailable.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    meter_scenes(
        &fixture,
        &[(
            BillingScene::ImageGeneration,
            vec![
                (aggregate_input_total(), 0),
                (image_output_tokens(), 0),
                (IMAGE_OUTPUT_FINAL, 5),
            ],
        )],
    )
    .await;
    // Artifact storage is evidence only: with the writer closed the business
    // response, the delivery and the settlement must not change.
    fixture.app_state.artifact_writer().close_and_drain().await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model": fixture.requested_model, "prompt": "artifact is evidence", "n": 4}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 4);
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(
        settled_amount(&fixture, &request_id, "IMAGE_GENERATION").await,
        20
    );
    let context =
        RequestArtifactRepositoryV22::get_record_context(fixture.app_state.database(), &request_id)
            .await
            .unwrap();
    assert_eq!(context.artifacts.len(), 4);
    for artifact in context.artifacts {
        assert_eq!(
            artifact.metadata.capture_outcome(),
            ArtifactCaptureOutcomeV4::Failed
        );
        assert_eq!(
            artifact.metadata.failure_code,
            Some(ArtifactFailureCodeV4::WriterUnavailable)
        );
    }

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_original_bytes_and_url_only_references_stay_verbatim() {
    let upstream =
        MockUpstream::spawn_json_routes(vec![("/api/v1/images", fixture("images"))]).await;
    let router = ImageRouterFixture::new(
        "r104-billing-artifact-bytes.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = router
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model": router.requested_model,
                "prompt": "keep the reference",
                "images": [{"image_url": "https://images.example.invalid/source-photo.jpg"}],
                "output_format": "png"
            }),
        )
        .await;
    let (status, _) = consume(response).await;
    assert_eq!(status, StatusCode::OK);
    // A URL-only reference is forwarded as the caller's own URL: the gateway
    // never downloads it and never rewrites it into bytes.
    router
        .assert_v23(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        wire["input_references"][0]["image_url"]["url"],
        "https://images.example.invalid/source-photo.jpg"
    );
    // The captured platform answer is the byte-exact upstream body.
    let upstream_bytes = read_artifact_identity(
        router.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
    )
    .await;
    assert_eq!(
        upstream_bytes.as_ref(),
        serde_json::to_vec(&fixture("images")).unwrap().as_slice(),
        "the captured platform answer is the byte-exact upstream body"
    );
    let request_bytes = read_artifact_identity(
        router.app_state(),
        &request_id,
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamRequest,
    )
    .await;
    assert_eq!(
        request_bytes, requests[0].body,
        "the captured upstream request is the byte-exact materialized body"
    );
    // The URL-only reference stayed a URL on the wire and in the evidence; it
    // was never downloaded, expanded or rewritten.
    let request_wire: Value = serde_json::from_slice(&request_bytes).unwrap();
    assert_eq!(
        request_wire["input_references"][0]["image_url"]["url"],
        "https://images.example.invalid/source-photo.jpg"
    );

    upstream.stop().await;
    router.close().await;
}
