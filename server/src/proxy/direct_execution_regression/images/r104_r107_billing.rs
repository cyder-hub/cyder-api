//! R10.4/R10.7 terminal billing regression: dispatch-time admission, terminal
//! rating, Credit settlement and Artifact closure for the new operations.
//!
//! Every case enters through a public protocol surface, uses the real Router
//! with a loopback mock upstream, and then reads the persisted V19 cost,
//! usage, settlement and Artifact facts. Platform `cost`/`cost_details` stay
//! visible in the delivered body and never change an internal amount.

use super::*;
use cyder_database::credit_account::CreditAccountRepository;
use cyder_database::request_artifact::RequestArtifactV4Repository;
use cyder_database::statistics::StatisticsRepository;
use cyder_domain::cost::rate_card::v2::{
    ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2, UnitPriceV2,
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
        let card = fixture
            .app_state
            .admin()
            .rate_card
            .create(CreateRateCardInput {
                name: format!("R10.4/R10.7 {scene:?} {}", fixture.physical_model_id),
                description: Some("R10.4/R10.7 metered evidence regression".to_owned()),
                scene: *scene,
                currency_code: "USD".to_owned(),
                effective_from,
                pricing: PricingPayloadV2 {
                    standard: Some(PriceProfileV2 {
                        tier_basis: None,
                        base: PriceBandV2 {
                            min_basis_quantity: 0,
                            items: items
                                .iter()
                                .map(|(key, amount_picos)| PriceItemV2 {
                                    selector: PriceSelectorV2::Usage { key: *key },
                                    unit_price: UnitPriceV2::Flat {
                                        amount_picos: *amount_picos,
                                        pricing_quantity: 1,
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
) -> cyder_database::query_v2::RequestSummaryV2 {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        fixture.app_state.flush_request_records().await;
        match QueryV2Repository::get_request(fixture.database(), request_id.to_owned()).await {
            Ok(record) => return record,
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => panic!("request {request_id} was not persisted: {error:?}"),
        }
    }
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
        .assert_v20(request_id, operation, "SUCCESS", true)
        .await;
    let request = persisted_record(fixture, request_id).await;
    let issues = QueryV2Repository::load_cost_issues(fixture.database(), request.record_id)
        .await
        .unwrap();
    assert!(
        issues.is_empty(),
        "a settled request must carry no rating issue: {issues:?}"
    );
    assert_eq!(
        request.settlement_status.as_deref(),
        Some("SETTLED"),
        "request={request:?}"
    );
    let components = QueryV2Repository::load_cost_components(fixture.database(), request.record_id)
        .await
        .unwrap();
    // One primary component per operation; a chat image never invents a second
    // billing component.
    assert_eq!(components.len(), 1, "{components:?}");
    assert_eq!(components[0].component_ordinal, 1);
    assert_eq!(components[0].rating_status, "RATED");
    assert_eq!(components[0].model_id, fixture.physical_model_id);
    assert!(
        request.cost.known_source_amount_picos.is_some(),
        "{request:?}"
    );
    request.cost.known_source_amount_picos.unwrap()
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
    QueryV2Repository::load_usage_quantities(fixture.database(), record.record_id)
        .await
        .unwrap()
        .into_iter()
        .find(|row| {
            row.component_ordinal == 1
                && row.measure == enum_text(&key.measure)
                && row.direction == enum_text(&key.direction)
                && row.cache_kind == enum_text(&key.cache)
                && row.purpose == enum_text(&key.purpose)
        })
        .and_then(|row| row.quantity)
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
    let chat_issues =
        QueryV2Repository::load_cost_issues(fixture.database(), chat_record.record_id)
            .await
            .unwrap();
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
    let results =
        QueryV2Repository::load_image_results(fixture.database(), generation_record.record_id)
            .await
            .unwrap();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|result| {
        result.result_class == "FINAL"
            && result.resolution_namespace.as_deref() == Some("openrouter")
            && result.resolution_value.as_deref() == Some("1K")
            && result.width.is_none()
            && result.height.is_none()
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
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - expected_total
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + expected_total
    );
    assert_eq!(after.projection.unknown_exposure_count, 0);

    let pending = StatisticsRepository::pending_items(fixture.database(), 5_000)
        .await
        .unwrap();
    if !pending.is_empty() {
        let result = fixture.app_state.metrics().tick_statistics_worker().await;
        assert_eq!(result.failed, 0);
    }
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .admin()
        .auth
        .bootstrap("openrouter accounting statistics password")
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
    assert_eq!(all["current"]["totals"]["requests"]["total"], 5);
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
            page["current"]["totals"]["requests"]["total"], 1,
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
        .create(CreateRateCardInput {
            name: format!("R10.4/R10.7 spec table {}", fixture.physical_model_id),
            description: Some("R10.4/R10.7 image spec billing regression".to_owned()),
            scene: BillingScene::ImageGeneration,
            currency_code: "USD".to_owned(),
            effective_from,
            pricing: PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![
                            PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: aggregate_input_total(),
                                },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos: 0,
                                    pricing_quantity: 1,
                                },
                                charge_trigger: None,
                            },
                            PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: image_output_tokens(),
                                },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos: 0,
                                    pricing_quantity: 1,
                                },
                                charge_trigger: None,
                            },
                            PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPriceV2::SpecTable {
                                    pricing_quantity: 1,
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
    let results = QueryV2Repository::load_image_results(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    // The declared tier is kept as the gateway-observed spec; the SVG viewBox
    // is never converted into guessed pixels.
    assert_eq!(
        results[0].resolution_namespace.as_deref(),
        Some("openrouter")
    );
    assert_eq!(results[0].resolution_value.as_deref(), Some("1K"));
    assert!(results[0].width.is_none() && results[0].height.is_none());
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 7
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
        .assert_v20(&refused_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    let refused = persisted_record(&fixture, &refused_id).await;
    let refused_costs =
        QueryV2Repository::load_cost_components(fixture.database(), refused.record_id)
            .await
            .unwrap();
    assert!(
        refused_costs
            .iter()
            .all(|component| component.source_amount_picos.is_none()),
        "a request that never dispatched must not be charged: {refused_costs:?}"
    );
    let after_refusal =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        after_refusal.projection.available_amount_picos,
        before.projection.available_amount_picos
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
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let request = persisted_record(&fixture, &request_id).await;
    // The declared token usage is priced, so the component is only partially
    // rated: the image price itself has no trusted specification.
    assert_eq!(
        request.settlement_status.as_deref(),
        Some("PARTIALLY_SETTLED")
    );
    let issues = QueryV2Repository::load_cost_issues(fixture.database(), request.record_id)
        .await
        .unwrap();
    assert!(
        issues
            .iter()
            .any(|issue| issue.code == "UNKNOWN_SPEC" && issue.component_ordinal == 1),
        "a spec-table price without a trusted specification must stay unknown: {issues:?}"
    );
    let components = QueryV2Repository::load_cost_components(fixture.database(), request.record_id)
        .await
        .unwrap();
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].rating_status, "PARTIALLY_RATED");
    // Only the zero-priced token selectors contributed; the four images were
    // never charged from the request-declared size.
    assert_eq!(components[0].source_amount_picos, Some(0));
    assert_eq!(components[0].usd_amount_picos, Some(0));
    // The undetermined amount is recorded as unknown exposure instead of a
    // fabricated zero.
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos
    );
    assert_eq!(
        after.projection.unknown_exposure_count,
        before.projection.unknown_exposure_count + 1
    );
    // The delivered image facts are kept even though the amount is unknown.
    let results = QueryV2Repository::load_image_results(fixture.database(), request.record_id)
        .await
        .unwrap();
    assert_eq!(results.len(), 4);
    assert!(results.iter().all(|result| result.result_class == "FINAL"));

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
        .assert_v20(&request_id, "IMAGE_GENERATION", "ERROR", true)
        .await;
    let request = persisted_record(&fixture, &request_id).await;
    assert!(request.error_code.is_some(), "{request:?}");
    // The platform's usage cannot be trusted from an answer the gateway refused
    // to deliver, so it stays explicitly unknown instead of becoming zero.
    let quantities =
        QueryV2Repository::load_usage_quantities(fixture.database(), request.record_id)
            .await
            .unwrap();
    assert!(
        quantities.iter().any(|row| {
            row.availability == "UNKNOWN" && row.unknown_reason.as_deref() == Some("NOT_OBSERVED")
        }),
        "{quantities:?}"
    );
    let issues = QueryV2Repository::load_cost_issues(fixture.database(), request.record_id)
        .await
        .unwrap();
    assert!(
        issues.iter().any(|issue| issue.code == "MISSING_USAGE"),
        "{issues:?}"
    );
    // The platform's own `cost` of 0.5 never becomes an internal amount.
    assert_ne!(request.cost.known_source_amount_picos, Some(500));
    assert_ne!(request.cost.known_source_amount_picos, Some(5));
    // No image was delivered, so no per-image fact is invented either.
    assert!(
        QueryV2Repository::load_image_results(fixture.database(), request.record_id)
            .await
            .unwrap()
            .is_empty()
    );
    // No priced line is known. V6 preserves unknown instead of the old zero
    // subtotal, so V3 records an unsettled request with unknown exposure.
    assert_eq!(request.settlement_status.as_deref(), Some("UNSETTLED"));
    assert_eq!(request.cost.known_source_amount_picos, None);
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos
    );
    assert_eq!(
        after.projection.unknown_exposure_count,
        before.projection.unknown_exposure_count + 1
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
        RequestArtifactV4Repository::get_record_context(fixture.app_state.database(), &request_id)
            .await
            .unwrap();
    assert_eq!(context.artifacts.len(), 4);
    for artifact in context.artifacts {
        assert_eq!(
            artifact.initial_manifest.capture_outcome(),
            ArtifactCaptureOutcomeV4::Failed
        );
        assert_eq!(
            artifact.initial_manifest.failure_code(),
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
        .assert_v20(&request_id, "IMAGE_EDIT", "SUCCESS", true)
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
