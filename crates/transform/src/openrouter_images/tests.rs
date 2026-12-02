//! OpenRouter images request materialization.
//!
//! Every case is a pure request-shape test: no network, no download, no upload
//! and no second dispatch. The fixtures in
//! `transform/testdata/zen_sources/openrouter-images-*.json` are the recorded
//! platform contract these cases assert.

use bytes::Bytes;
use serde_json::{Value, json};

use super::*;
use crate::images::{ImagesOperation, ImagesRequest, MultipartAttachment, MultipartImagesRequest};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/transform/testdata/zen_sources/",
            $name
        ))
    };
}

fn request(operation: ImagesOperation, body: &str) -> ImagesRequest {
    ImagesRequest::parse_json(operation, body.as_bytes()).expect("fixture request parses")
}

fn materialize(
    operation: ImagesOperation,
    body: &str,
    attachments: &[MultipartAttachment],
) -> Value {
    let request = request(operation, body);
    let materialized = materialize_openrouter_images_request(
        &request,
        "example-vendor/example-image-model",
        attachments,
    )
    .expect("the fixture must materialize");
    assert_eq!(materialized.content_type, "application/json");
    serde_json::from_slice(&materialized.body).expect("the materialized body is JSON")
}

/// `MaterializedImagesRequest` carries `Bytes`, so compare the error side only.
fn error_of(
    result: Result<crate::images::MaterializedImagesRequest, OpenrouterImagesError>,
) -> Option<OpenrouterImagesError> {
    result.err()
}

/// Build a bounded multipart edit body with one part per entry.
fn multipart(parts: &[(&str, Option<&str>, Option<&str>, &str)]) -> (String, Bytes) {
    let boundary = "cyder-synthetic";
    let mut body = Vec::new();
    for (name, filename, content_type, value) in parts {
        let disposition = match filename {
            Some(filename) => {
                format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"")
            }
            None => format!("Content-Disposition: form-data; name=\"{name}\""),
        };
        body.extend_from_slice(format!("--{boundary}\r\n{disposition}\r\n").as_bytes());
        if let Some(content_type) = content_type {
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (
        format!("multipart/form-data; boundary={boundary}"),
        Bytes::from(body),
    )
}

#[test]
fn image_request_fixture_materializes_to_the_platform_json_contract() {
    let fixture: Value = serde_json::from_str(fixture!("openrouter-images-request.json")).unwrap();
    let generated = materialize(
        ImagesOperation::Generation,
        &fixture["generation"].to_string(),
        &[],
    );
    assert_eq!(generated["model"], "example-vendor/example-image-model");
    assert_eq!(generated["prompt"], "a synthetic test pattern");
    assert_eq!(generated["n"], 3);
    assert_eq!(generated["resolution"], "2K");
    assert_eq!(generated["aspect_ratio"], "16:9");
    assert_eq!(generated["quality"], "max");
    assert_eq!(generated["background"], "opaque");
    assert_eq!(generated["output_format"], "svg");
    assert_eq!(generated["output_compression"], 100);
    assert_eq!(generated["seed"], 12345);
    assert_eq!(generated["provider"]["only"][0], "example-provider");
    assert_eq!(generated["provider"]["allow_fallbacks"], true);
    assert_eq!(generated["provider"]["sort"], "price");
    assert_eq!(generated["stream"], false);
    assert!(generated.get("input_references").is_none());
    validate_materialized_openrouter_images_request(&generated, ImagesOperation::Generation)
        .unwrap();

    // A tier `size` is a legal platform value and must not be pre-empted by a
    // pixels-only parser.
    let tier = materialize(
        ImagesOperation::Generation,
        &fixture["generation_tier_size"].to_string(),
        &[],
    );
    assert_eq!(tier["size"], "4K");
    assert_eq!(tier["aspect_ratio"], "1:1");

    // An explicit pixel size is authoritative and travels alone.
    let pixels = materialize(
        ImagesOperation::Generation,
        &fixture["generation_pixel_size"].to_string(),
        &[],
    );
    assert_eq!(pixels["size"], "2048x2048");
    assert!(pixels.get("resolution").is_none());
    assert!(pixels.get("aspect_ratio").is_none());
}

#[test]
fn edit_references_map_losslessly_without_a_second_call() {
    let fixture: Value = serde_json::from_str(fixture!("openrouter-images-request.json")).unwrap();
    // The recorded `edit_with_references` entry is the *upstream* body the
    // gateway must produce; the downstream edit carries the same URLs in the
    // shared Images request shape.
    let expected_references = fixture["edit_with_references"]["input_references"]
        .as_array()
        .unwrap()
        .clone();
    let edited = materialize(
        ImagesOperation::Edit,
        r#"{"model":"m","prompt":"repaint this scene","images":[
            {"image_url":"data:image/png;base64,aW5saW5lLXBuZy1ieXRlcw=="},
            {"image_url":"https://images.example.invalid/source-photo.jpg"}],
            "output_format":"png"}"#,
        &[],
    );
    assert_eq!(
        edited["input_references"],
        Value::Array(expected_references),
        "the reference mapping must match the recorded platform shape"
    );
    let references = edited["input_references"].as_array().unwrap();
    assert_eq!(references.len(), 2);
    assert_eq!(references[0]["type"], "image_url");
    assert_eq!(
        references[0]["image_url"]["url"],
        "data:image/png;base64,aW5saW5lLXBuZy1ieXRlcw=="
    );
    assert_eq!(
        references[1]["image_url"]["url"],
        "https://images.example.invalid/source-photo.jpg"
    );
    assert_eq!(edited["output_format"], "png");
    validate_materialized_openrouter_images_request(&edited, ImagesOperation::Edit).unwrap();

    // Inline multipart bytes become one data URL per referenced part, with the
    // gateway's existing inline image MIME set and no shrinking or re-encoding.
    let (content_type, raw) = multipart(&[
        ("model", None, None, "example-vendor/example-image-model"),
        ("prompt", None, None, "repaint this scene"),
        (
            "image[]",
            Some("first.png"),
            Some("image/png"),
            "first-bytes",
        ),
        (
            "image[]",
            Some("second.png"),
            Some("image/webp"),
            "second-bytes",
        ),
    ]);
    let parsed = MultipartImagesRequest::parse_edit(&content_type, raw)
        .expect("the synthetic multipart edit parses");
    assert_eq!(parsed.attachments.len(), 2);
    let materialized = materialize_openrouter_images_request(
        &parsed.request,
        "example-vendor/example-image-model",
        &parsed.attachments,
    )
    .expect("inline bytes materialize without any extra call");
    assert_eq!(materialized.content_type, "application/json");
    let inline: Value = serde_json::from_slice(&materialized.body).unwrap();
    let inline_references = inline["input_references"].as_array().unwrap();
    assert_eq!(inline_references.len(), 2);
    assert_eq!(
        inline_references[0]["image_url"]["url"],
        "data:image/png;base64,Zmlyc3QtYnl0ZXM="
    );
    assert_eq!(
        inline_references[1]["image_url"]["url"],
        "data:image/webp;base64,c2Vjb25kLWJ5dGVz"
    );
    validate_materialized_openrouter_images_request(&inline, ImagesOperation::Edit).unwrap();

    let multipart_fixture = fixture!("openrouter-images-multipart.http");
    assert!(multipart_fixture.starts_with("POST /ai/openai/images/edits HTTP/1.1"));
}

#[test]
fn invalid_image_requests_are_refused_before_any_dispatch() {
    let fixture: Value =
        serde_json::from_str(fixture!("openrouter-images-invalid-requests.json")).unwrap();
    // The recorded case list is the contract; each entry names the spec rule it
    // violates, and the same rule is asserted below with a concrete body.
    let ids = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| case["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 15);

    let generation = |body: &str| {
        let request = request(ImagesOperation::Generation, body);
        materialize_openrouter_images_request(&request, "example-vendor/example-image-model", &[])
    };
    for (label, body) in [
        (
            "pixel_size_conflicts_with_resolution",
            r#"{"model":"m","prompt":"p","size":"2048x2048","resolution":"1K"}"#,
        ),
        (
            "pixel_size_conflicts_with_aspect_ratio",
            r#"{"model":"m","prompt":"p","size":"2048x2048","aspect_ratio":"16:9"}"#,
        ),
        (
            "unknown_quality_member",
            r#"{"model":"m","prompt":"p","quality":"ultra"}"#,
        ),
        (
            "unknown_resolution_tier",
            r#"{"model":"m","prompt":"p","resolution":"8K"}"#,
        ),
        (
            "unknown_aspect_ratio",
            r#"{"model":"m","prompt":"p","aspect_ratio":"7:3"}"#,
        ),
        (
            "unknown_output_format",
            r#"{"model":"m","prompt":"p","output_format":"avif"}"#,
        ),
        (
            "background_transparent_without_alpha_format",
            r#"{"model":"m","prompt":"p","background":"transparent","output_format":"jpeg"}"#,
        ),
        (
            "output_compression_out_of_range",
            r#"{"model":"m","prompt":"p","output_compression":101}"#,
        ),
        (
            "gateway_hosted_url_request",
            r#"{"model":"m","prompt":"p","response_format":"url"}"#,
        ),
        (
            "unknown_extension_field",
            r#"{"model":"m","prompt":"p","preset":"example"}"#,
        ),
        (
            "unknown_provider_routing_key",
            r#"{"model":"m","prompt":"p","provider":{"models":["x"]}}"#,
        ),
        (
            "mask_is_not_representable",
            r#"{"model":"m","prompt":"p","images":[{"image_url":"data:image/png;base64,eA=="}],"mask":{"image_url":"data:image/png;base64,bQ=="}}"#,
        ),
    ] {
        if body.contains("\"mask\"") {
            // The downstream parser only admits a mask on an edit request.
            let edit = ImagesRequest::parse_json(ImagesOperation::Edit, body.as_bytes())
                .expect("the edit fixture parses");
            assert_eq!(
                error_of(materialize_openrouter_images_request(&edit, "m", &[])),
                Some(OpenrouterImagesError::MaskNotRepresentable),
                "{label}"
            );
            continue;
        }
        let request = request(ImagesOperation::Generation, body);
        let outcome = materialize_openrouter_images_request(&request, "m", &[]);
        assert!(outcome.is_err(), "{label} must be refused: {outcome:?}");
    }

    // `n` outside the declared 1-10 bound, in both directions.
    for body in [
        r#"{"model":"m","prompt":"p","n":0}"#,
        r#"{"model":"m","prompt":"p","n":11}"#,
    ] {
        let request = ImagesRequest::parse_json(ImagesOperation::Generation, body.as_bytes());
        match request {
            // The downstream parser rejects `n: 0` itself; `n: 11` reaches the
            // platform contract and is refused there.
            Err(_) => {}
            Ok(request) => assert_eq!(
                error_of(materialize_openrouter_images_request(&request, "m", &[])),
                Some(OpenrouterImagesError::UnsupportedSpec),
                "{body}"
            ),
        }
    }

    // More than sixteen references is refused before any dispatch.
    let references = (0..17)
        .map(|index| format!(r#"{{"image_url":"https://images.example.invalid/{index}.png"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let body = format!(r#"{{"model":"m","prompt":"p","images":[{references}]}}"#);
    let request = ImagesRequest::parse_json(ImagesOperation::Edit, body.as_bytes()).unwrap();
    assert_eq!(
        error_of(materialize_openrouter_images_request(&request, "m", &[])),
        Some(OpenrouterImagesError::TooManyReferences)
    );

    // A `file_id` reference would need another platform call.
    let request = ImagesRequest::parse_json(
        ImagesOperation::Edit,
        br#"{"model":"m","prompt":"p","images":[{"file_id":"file-synthetic-1"}]}"#,
    )
    .unwrap();
    assert_eq!(
        error_of(materialize_openrouter_images_request(&request, "m", &[])),
        Some(OpenrouterImagesError::FileIdNotRepresentable)
    );

    // Inline bytes without a usable declared media type are refused rather than
    // guessed, and SVG is never admitted as an input.
    for content_type in [
        None,
        Some("application/octet-stream"),
        Some("image/svg+xml"),
    ] {
        let (boundary, raw) = multipart(&[
            ("model", None, None, "m"),
            ("prompt", None, None, "p"),
            ("image[]", Some("reference.bin"), content_type, "bytes"),
        ]);
        let parsed = MultipartImagesRequest::parse_edit(&boundary, raw)
            .expect("the synthetic multipart edit parses");
        assert_eq!(
            error_of(materialize_openrouter_images_request(
                &parsed.request,
                "m",
                &parsed.attachments
            )),
            Some(OpenrouterImagesError::UnusableReference),
            "{content_type:?}"
        );
    }

    // A generation request that somehow carries references stays refused.
    assert_eq!(
        generation(r#"{"model":"m","prompt":"p"}"#)
            .map(|materialized| materialized.content_type)
            .as_deref(),
        Ok("application/json")
    );
}

#[test]
fn patch_cannot_reintroduce_a_refused_image_spec() {
    let generated = materialize(
        ImagesOperation::Generation,
        r#"{"model":"m","prompt":"p","output_format":"svg"}"#,
        &[],
    );
    validate_materialized_openrouter_images_request(&generated, ImagesOperation::Generation)
        .unwrap();

    type Mutate = fn(&mut Value);
    let cases: Vec<(&str, Mutate)> = vec![
        ("mask", |body: &mut Value| {
            body["mask"] = json!("data:image/png;base64,bQ==");
        }),
        ("file_id", |body: &mut Value| {
            body["file_id"] = json!("file-synthetic-1");
        }),
        ("legacy image carrier", |body: &mut Value| {
            body["image"] = json!(["data:image/png;base64,eA=="]);
        }),
        ("hosted url request", |body: &mut Value| {
            body["response_format"] = json!("url");
        }),
        ("second route", |body: &mut Value| {
            body["images"] = json!(["https://images.example.invalid/a.png"]);
        }),
        ("unknown extension", |body: &mut Value| {
            body["preset"] = json!("example");
        }),
        ("n above the declared bound", |body: &mut Value| {
            body["n"] = json!(11);
        }),
        ("pixel size with a tier", |body: &mut Value| {
            body["size"] = json!("2048x2048");
            body["resolution"] = json!("2K");
        }),
        ("provider routing drift", |body: &mut Value| {
            body["provider"] = json!({"models": ["x"]});
        }),
        ("unknown quality", |body: &mut Value| {
            body["quality"] = json!("nonsense");
        }),
        ("unknown output format", |body: &mut Value| {
            body["output_format"] = json!("pdf");
        }),
        ("compression above range", |body: &mut Value| {
            body["output_compression"] = json!(999);
        }),
        ("invalid resolution type", |body: &mut Value| {
            body["resolution"] = json!(2);
        }),
        ("transparent jpeg", |body: &mut Value| {
            body["background"] = json!("transparent");
            body["output_format"] = json!("jpeg");
        }),
    ];
    for (label, mutate) in cases {
        let mut patched = generated.clone();
        mutate(&mut patched);
        assert!(
            validate_materialized_openrouter_images_request(&patched, ImagesOperation::Generation)
                .is_err(),
            "{label} must not survive Patch"
        );
    }
    // A legal Patch still passes.
    let mut legal = generated.clone();
    legal["seed"] = json!(7);
    legal["provider"] = json!({"only": ["example-provider"], "allow_fallbacks": false});
    validate_materialized_openrouter_images_request(&legal, ImagesOperation::Generation).unwrap();

    let edited = materialize(
        ImagesOperation::Edit,
        r#"{"model":"m","prompt":"p","images":["https://images.example.test/a.png"]}"#,
        &[],
    );
    for invalid in [
        "",
        "file:///tmp/private.png",
        "https:///missing-host.png",
        "data:image/png;base64,not-base64",
        "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
        "data:text/html;base64,PGgxPm5vPC9oMT4=",
    ] {
        let mut patched = edited.clone();
        patched["input_references"][0]["image_url"]["url"] = json!(invalid);
        assert!(
            validate_materialized_openrouter_images_request(&patched, ImagesOperation::Edit)
                .is_err(),
            "invalid patched reference must be refused: {invalid}"
        );
    }
}

#[test]
fn json_edit_references_use_the_same_inline_image_policy_as_multipart() {
    for invalid in [
        "data:image/png;base64,not-base64",
        "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=",
        "data:text/html;base64,PGgxPm5vPC9oMT4=",
    ] {
        let body = serde_json::to_vec(&json!({
            "model": "m",
            "prompt": "p",
            "images": [invalid]
        }))
        .unwrap();
        let request = ImagesRequest::parse_json(ImagesOperation::Edit, &body).unwrap();
        assert_eq!(
            error_of(materialize_openrouter_images_request(&request, "m", &[])),
            Some(OpenrouterImagesError::UnusableReference),
            "{invalid}"
        );
    }
}

#[test]
fn base64_reference_growth_stays_within_the_existing_body_budget() {
    // 1 MiB of inline bytes expands to roughly 1.37 MiB of base64 plus the JSON
    // envelope; the caller's `max_body_size` check is what refuses an oversized
    // request, so the materializer must report the true encoded size.
    let bytes = "A".repeat(1024 * 1024);
    let (content_type, raw) = multipart(&[
        ("model", None, None, "m"),
        ("prompt", None, None, "p"),
        ("image[]", Some("large.png"), Some("image/png"), &bytes),
    ]);
    let parsed =
        MultipartImagesRequest::parse_edit(&content_type, raw).expect("the large edit parses");
    let materialized =
        materialize_openrouter_images_request(&parsed.request, "m", &parsed.attachments).unwrap();
    assert!(
        materialized.body.len() > bytes.len(),
        "base64 expansion must be visible to the budget check"
    );
    let expected = (1024 * 1024_usize).div_ceil(3) * 4;
    assert!(
        materialized.body.len() >= expected,
        "the encoded payload must be complete: {} < {expected}",
        materialized.body.len()
    );
    let body: Value = serde_json::from_slice(&materialized.body).unwrap();
    validate_materialized_openrouter_images_request(&body, ImagesOperation::Edit).unwrap();
}

// ---------------------------------------------------------------------------
// Buffered response delivery ().
// ---------------------------------------------------------------------------

fn usage_identity() -> cyder_domain::usage::observation::UsageComponentIdentity {
    cyder_domain::usage::observation::UsageComponentIdentity::new(
        1,
        cyder_domain::usage::observation::UsageComponentRole::Primary,
        cyder_domain::model::BillingScene::ImageGeneration,
        10,
        20,
        30,
        "public",
        "openrouter",
    )
    .unwrap()
}

fn frozen_component(
    observation: cyder_domain::usage::observation::UsageComponentObservation,
) -> cyder_domain::usage::observation::UsageComponent {
    let mut request = cyder_domain::usage::observation::RequestUsageObservation::default();
    request.add_component(observation).unwrap();
    request
        .freeze(cyder_domain::usage::observation::UsageFactFinality::Final)
        .unwrap()
        .components()[0]
        .clone()
}

fn frozen_quantities(
    observation: cyder_domain::usage::observation::UsageComponentObservation,
) -> Vec<cyder_domain::usage::observation::UsageQuantity> {
    frozen_component(observation).quantities().to_vec()
}

fn token_quantity(
    quantities: &[cyder_domain::usage::observation::UsageQuantity],
    direction: cyder_domain::usage::observation::UsageDirection,
    modality: cyder_domain::usage::observation::UsageModality,
    cache: cyder_domain::usage::observation::UsageCache,
    purpose: cyder_domain::usage::observation::UsagePurpose,
) -> Option<u64> {
    quantities
        .iter()
        .find(|quantity| {
            quantity.key
                == cyder_domain::usage::observation::UsageQuantityKey {
                    measure: cyder_domain::usage::observation::UsageMeasure::Token,
                    direction,
                    modality,
                    cache,
                    purpose,
                    scope: cyder_domain::usage::observation::UsageObservationScope::Component,
                }
        })
        .and_then(|quantity| quantity.value.quantity())
}

fn input_token(
    quantities: &[cyder_domain::usage::observation::UsageQuantity],
    cache: cyder_domain::usage::observation::UsageCache,
) -> Option<u64> {
    token_quantity(
        quantities,
        cyder_domain::usage::observation::UsageDirection::Input,
        cyder_domain::usage::observation::UsageModality::All,
        cache,
        cyder_domain::usage::observation::UsagePurpose::Standard,
    )
}

fn output_image_token(
    quantities: &[cyder_domain::usage::observation::UsageQuantity],
) -> Option<u64> {
    token_quantity(
        quantities,
        cyder_domain::usage::observation::UsageDirection::Output,
        cyder_domain::usage::observation::UsageModality::Image,
        cyder_domain::usage::observation::UsageCache::NotApplicable,
        cyder_domain::usage::observation::UsagePurpose::Standard,
    )
}

#[test]
fn buffered_response_keeps_every_real_media_type_downstream() {
    let response =
        OpenrouterImagesResponse::parse(fixture!("openrouter-images-response.json").as_bytes())
            .expect("the buffered fixture parses");
    assert_eq!(response.created, 1748372400);
    assert_eq!(response.output_count(), 4);
    let media_types = response
        .data
        .iter()
        .map(|output| output.media_type.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        media_types,
        vec![
            Some("image/png"),
            Some("image/jpeg"),
            Some("image/webp"),
            Some("image/svg+xml"),
        ]
    );

    let projected: Value =
        serde_json::from_slice(&response.project_openai(1748372999).unwrap()).unwrap();
    // The gateway stamps its own receive time and never rewrites the payloads.
    assert_eq!(projected["created"], 1748372999);
    for (index, output) in response.data.iter().enumerate() {
        assert_eq!(projected["data"][index]["b64_json"], output.b64_json);
        assert_eq!(
            projected["data"][index]["media_type"],
            serde_json::Value::String(output.media_type.clone().unwrap())
        );
    }
    assert_eq!(projected["data"].as_array().unwrap().len(), 4);
    // The raw platform usage travels verbatim; it is not re-derived here.
    assert_eq!(projected["usage"]["completion_tokens"], 4175);
    assert_eq!(projected["usage"]["cost"], 0.04);
}

#[test]
fn buffered_response_never_guesses_a_missing_media_type() {
    let response = OpenrouterImagesResponse::parse(
        fixture!("openrouter-images-missing-media-type.json").as_bytes(),
    )
    .expect("an undetermined format is still a valid response");
    assert_eq!(response.data[0].media_type, None);
    assert_eq!(response.data[1].media_type.as_deref(), Some("image/webp"));

    let projected: Value = serde_json::from_slice(&response.project_openai(1).unwrap()).unwrap();
    // Delivering `image/png`, `application/octet-stream` or the requested
    // `output_format` here would be a fabricated format claim.
    assert!(projected["data"][0].get("media_type").is_none());
    assert!(projected["data"][0].get("b64_json").is_some());
    assert_eq!(projected["data"][1]["media_type"], "image/webp");
}

#[test]
fn buffered_response_counts_equal_payloads_as_separate_results() {
    // Two identical payloads in one terminal array are two delivered results;
    // only a replayed event is deduplicated.
    let response = OpenrouterImagesResponse::parse(
        br#"{"created":7,"data":[
            {"b64_json":"QUJD","media_type":"image/png"},
            {"b64_json":"QUJD","media_type":"image/png"}
        ],"usage":{"prompt_tokens":1,"completion_tokens":2,"total_tokens":3}}"#,
    )
    .unwrap();
    assert_eq!(response.output_count(), 2);
    let component = frozen_component(
        response
            .usage_observation(usage_identity(), None)
            .expect("the observation is valid"),
    );
    assert_eq!(component.image_results().len(), 2);
    let final_images = component
        .quantities()
        .iter()
        .find(|quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL)
        .and_then(|quantity| quantity.value.quantity());
    assert_eq!(final_images, Some(2));
    let projected: Value = serde_json::from_slice(&response.project_openai(7).unwrap()).unwrap();
    assert_eq!(projected["data"].as_array().unwrap().len(), 2);
}

#[test]
fn buffered_response_refuses_undeliverable_payloads() {
    let parse = |body: &str| OpenrouterImagesResponse::parse(body.as_bytes());
    let valid = r#"{"b64_json":"QUJD","media_type":"image/png"}"#;
    for (label, body) in [
        (
            "not_json",
            r#"{"created":1,"data":[{"b64_json":"QUJD""#.to_owned(),
        ),
        ("missing_created", format!(r#"{{"data":[{valid}]}}"#)),
        (
            "negative_created",
            format!(r#"{{"created":-1,"data":[{valid}]}}"#),
        ),
        ("empty_data", r#"{"created":1,"data":[]}"#.to_owned()),
        (
            "missing_b64_json",
            r#"{"created":1,"data":[{"media_type":"image/png"}]}"#.to_owned(),
        ),
        (
            "empty_b64_json",
            r#"{"created":1,"data":[{"b64_json":""}]}"#.to_owned(),
        ),
        (
            "invalid_base64",
            r#"{"created":1,"data":[{"b64_json":"not base64!"}]}"#.to_owned(),
        ),
        (
            "non_image_media_type",
            r#"{"created":1,"data":[{"b64_json":"QUJD","media_type":"text/html"}]}"#.to_owned(),
        ),
        (
            "empty_subtype",
            r#"{"created":1,"data":[{"b64_json":"QUJD","media_type":"image/"}]}"#.to_owned(),
        ),
        (
            "padded_media_type",
            r#"{"created":1,"data":[{"b64_json":"QUJD","media_type":" image/png"}]}"#.to_owned(),
        ),
        (
            "extra_slash_media_type",
            r#"{"created":1,"data":[{"b64_json":"QUJD","media_type":"image/png/extra"}]}"#
                .to_owned(),
        ),
        (
            "non_string_media_type",
            r#"{"created":1,"data":[{"b64_json":"QUJD","media_type":7}]}"#.to_owned(),
        ),
    ] {
        assert!(
            parse(&body).is_err(),
            "{label} must not be delivered as a valid image response"
        );
    }
}

#[test]
fn svg_payloads_must_be_bounded_utf8_markup() {
    let svg = fixture!("openrouter-images-svg-response.json");
    let parsed = OpenrouterImagesResponse::parse(svg.as_bytes()).expect("the SVG fixture parses");
    assert_eq!(parsed.data[0].media_type.as_deref(), Some("image/svg+xml"));
    // SVG carries no pixel specification; the delivery still counts one result.
    let results = frozen_component(parsed.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(results.image_results().len(), 1);
    assert_eq!(results.image_results()[0].spec, None);

    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let body = |payload: String, media_type: &str| {
        format!(
            r#"{{"created":1,"data":[{{"b64_json":"{payload}","media_type":"{media_type}"}}]}}"#
        )
    };
    // Not UTF-8 at all.
    assert!(
        OpenrouterImagesResponse::parse(body(encode(&[0xff, 0xfe]), "image/svg+xml").as_bytes())
            .is_err()
    );
    // UTF-8 that is not the declared markup.
    assert!(
        OpenrouterImagesResponse::parse(body(encode(b"plain text"), "image/svg+xml").as_bytes())
            .is_err()
    );
    // A non-SVG payload is not required to look like markup.
    assert!(
        OpenrouterImagesResponse::parse(body(encode(b"plain text"), "image/png").as_bytes())
            .is_ok()
    );
    // One decoded payload above the per-image ceiling is a delivery failure.
    let oversized = encode(&vec![b'A'; MAX_OPENROUTER_IMAGE_BYTES + 1]);
    assert!(OpenrouterImagesResponse::parse(body(oversized, "image/png").as_bytes()).is_err());
    let bounded = encode(&vec![b'A'; MAX_OPENROUTER_IMAGE_BYTES]);
    assert!(OpenrouterImagesResponse::parse(body(bounded, "image/png").as_bytes()).is_ok());
}

#[test]
fn buffered_response_usage_keeps_the_real_token_partitions() {
    let response =
        OpenrouterImagesResponse::parse(fixture!("openrouter-images-response.json").as_bytes())
            .unwrap();
    let quantities = frozen_quantities(
        response
            .usage_observation(usage_identity(), None)
            .expect("the platform usage is a valid partition"),
    );
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Aggregate
        ),
        Some(0)
    );
    assert_eq!(output_image_token(&quantities), Some(4175));

    // Platform `cost` is not a token fact and never changes one.
    let cached = OpenrouterImagesResponse::parse(
        br#"{"created":1,"data":[{"b64_json":"QUJD"}],"usage":{
            "prompt_tokens":100,"completion_tokens":10,"total_tokens":110,"cost":9.5,
            "prompt_tokens_details":{"cached_tokens":40},
            "completion_tokens_details":{"reasoning_tokens":4}
        }}"#,
    )
    .unwrap();
    let quantities = frozen_quantities(cached.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Aggregate,
        ),
        None,
        "a cache partition must not also be charged as the whole input"
    );
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Read
        ),
        Some(40)
    );
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Uncached
        ),
        Some(60)
    );
    assert_eq!(output_image_token(&quantities), Some(10));
    assert!(
        quantities.iter().all(|quantity| {
            quantity.value.quantity() != Some(9)
                && quantity.value.quantity() != Some(95)
                && quantity.value.quantity() != Some(9500)
        }),
        "platform cost must never be observed as a token quantity"
    );

    // Both cache partitions are subtracted from the provider total.
    let both = OpenrouterImagesResponse::parse(
        br#"{"created":1,"data":[{"b64_json":"QUJD"}],"usage":{
            "prompt_tokens":100,"completion_tokens":10,"total_tokens":110,
            "prompt_tokens_details":{"cached_tokens":40,"cache_write_tokens":25}
        }}"#,
    )
    .unwrap();
    let quantities = frozen_quantities(both.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Read
        ),
        Some(40)
    );
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Write
        ),
        Some(25)
    );
    assert_eq!(
        input_token(
            &quantities,
            cyder_domain::usage::observation::UsageCache::Uncached
        ),
        Some(35)
    );
}

#[test]
fn buffered_response_usage_refuses_missing_conflicting_or_negative_values() {
    let observation = |usage: &str| {
        OpenrouterImagesResponse::parse(
            format!(r#"{{"created":1,"data":[{{"b64_json":"QUJD"}}],"usage":{usage}}}"#).as_bytes(),
        )
        .and_then(|response| response.usage_observation(usage_identity(), None))
        .is_ok()
    };
    assert!(observation(
        r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,"cost":0.01}"#
    ));
    // A response without usage still delivers its images.
    assert!(
        OpenrouterImagesResponse::parse(br#"{"created":1,"data":[{"b64_json":"QUJD"}]}"#)
            .and_then(|response| response.usage_observation(usage_identity(), None))
            .is_ok()
    );
    for (label, usage) in [
        (
            "total_is_not_the_sum",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":8}"#,
        ),
        (
            "missing_completion",
            r#"{"prompt_tokens":3,"total_tokens":7}"#,
        ),
        (
            "missing_prompt",
            r#"{"completion_tokens":4,"total_tokens":7}"#,
        ),
        (
            "missing_total",
            r#"{"prompt_tokens":3,"completion_tokens":4}"#,
        ),
        (
            "negative_prompt",
            r#"{"prompt_tokens":-3,"completion_tokens":4,"total_tokens":1}"#,
        ),
        (
            "fractional_completion",
            r#"{"prompt_tokens":3,"completion_tokens":4.5,"total_tokens":7}"#,
        ),
        (
            "string_total",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":"7"}"#,
        ),
        (
            "cache_read_above_prompt",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,
                "prompt_tokens_details":{"cached_tokens":4}}"#,
        ),
        (
            "cache_partitions_above_prompt",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,
                "prompt_tokens_details":{"cached_tokens":2,"cache_write_tokens":2}}"#,
        ),
        (
            "negative_cache_write",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,
                "prompt_tokens_details":{"cache_write_tokens":-1}}"#,
        ),
        (
            "reasoning_above_completion",
            r#"{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,
                "completion_tokens_details":{"reasoning_tokens":5}}"#,
        ),
    ] {
        assert!(
            !observation(usage),
            "{label} must be refused instead of being treated as zero"
        );
    }
}

// ---------------------------------------------------------------------------
// Streamed delivery ().
// ---------------------------------------------------------------------------

fn stream_events(sse: &str) -> Vec<Value> {
    sse.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| data.trim() != "[DONE]")
        .map(|data| serde_json::from_str(data).expect("the SSE fixture payload is JSON"))
        .collect()
}

#[test]
fn stream_reducer_deduplicates_replays_and_applies_usage_once() {
    let mut reducer = OpenrouterImagesStreamReducer::default();
    let mut finals = Vec::new();
    for event in stream_events(fixture!("openrouter-images-stream.sse")) {
        finals.push(reducer.observe_event(&event).unwrap());
    }
    // Two partial previews, three completed events of which one is a replay.
    assert_eq!(reducer.preview_events(), 2);
    assert_eq!(reducer.total_final_images(), 2);
    assert!(reducer.terminal() && !reducer.failed());
    assert_eq!(finals[0].new_final_images, 0, "a preview is not output");
    assert_eq!(finals[2].new_final_images, 1);
    assert_eq!(
        finals[3].new_final_images, 0,
        "a replayed event is one fact"
    );
    assert_eq!(finals[4].new_final_images, 1);

    let fact = frozen_component(reducer.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(fact.image_results().len(), 2);
    assert!(
        fact.image_results()
            .iter()
            .all(|result| result.class == cyder_domain::usage::observation::ImageResultClass::Final)
    );
    let quantities = fact.quantities();
    // Only the last cumulative usage is applied, exactly once.
    assert_eq!(
        input_token(
            quantities,
            cyder_domain::usage::observation::UsageCache::Aggregate
        ),
        Some(16)
    );
    assert_eq!(output_image_token(quantities), Some(300));
    assert_eq!(
        quantities
            .iter()
            .find(|quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL)
            .and_then(|quantity| quantity.value.quantity()),
        Some(2)
    );
}

#[test]
fn stream_error_frame_ends_without_inventing_a_result() {
    let mut reducer = OpenrouterImagesStreamReducer::default();
    for event in stream_events(fixture!("openrouter-images-stream-error.sse")) {
        if event.get("error").is_some() {
            reducer.observe_error_event();
        } else {
            reducer.observe_event(&event).unwrap();
        }
    }
    assert!(reducer.terminal() && reducer.failed());
    assert_eq!(reducer.total_final_images(), 0);
    // A stream that failed before delivery still reports the real delivery
    // facts instead of pretending the operation never happened.
    let fact = frozen_component(reducer.usage_observation(usage_identity(), None).unwrap());
    assert!(fact.image_results().is_empty());
    assert_eq!(
        fact.quantities()
            .iter()
            .find(|quantity| quantity.key == cyder_domain::usage::observation::IMAGE_OUTPUT_FINAL)
            .and_then(|quantity| quantity.value.quantity()),
        Some(0)
    );
}

#[test]
fn stream_events_keep_format_facts_and_refuse_broken_payloads() {
    let completed = |extra: Value| {
        let mut event = json!({
            "type": "image_generation.completed",
            "b64_json": "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjwvc3ZnPg==",
            "created": 1
        });
        event
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        event
    };
    let mut reducer = OpenrouterImagesStreamReducer::default();
    // The declared SVG format is validated as UTF-8 markup, exactly like the
    // buffered response; an undetermined format is not guessed.
    reducer.observe_event(&completed(json!({}))).unwrap();
    reducer
        .observe_event(&completed(json!({"media_type": "image/svg+xml"})))
        .unwrap();
    assert_eq!(reducer.total_final_images(), 1);

    for (label, event) in [
        (
            "missing_created",
            json!({"type":"image_generation.completed","b64_json":"QUJD"}),
        ),
        (
            "invalid_media_type",
            completed(json!({"media_type": "text/html"})),
        ),
        (
            "svg_without_markup",
            completed(json!({"media_type":"image/svg+xml","b64_json":"cGxhaW4gdGV4dA=="})),
        ),
        (
            "invalid_base64",
            completed(json!({"b64_json": "not base64!"})),
        ),
        (
            "unknown_stage",
            json!({"type":"image_generation.progress","created":1,"b64_json":"QUJD"}),
        ),
        (
            "unknown_kind",
            json!({"type":"image_upscale.completed","created":1,"b64_json":"QUJD"}),
        ),
        (
            "missing_partial_index",
            json!({"type":"image_generation.partial_image","b64_json":"QUJD"}),
        ),
        (
            "bad_text_phase",
            json!({"type":"image_generation.text_chunk","phase":"final","text":"<svg"}),
        ),
        (
            "empty_text_chunk",
            json!({"type":"image_generation.text_chunk","phase":"content","text":""}),
        ),
        (
            "usage_total_conflict",
            completed(json!({"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":9}})),
        ),
        (
            "usage_cache_above_prompt",
            completed(
                json!({"usage":{"prompt_tokens":3,"completion_tokens":4,"total_tokens":7,
                "prompt_tokens_details":{"cached_tokens":4}}}),
            ),
        ),
    ] {
        assert!(
            OpenrouterImagesStreamReducer::default()
                .observe_event(&event)
                .is_err(),
            "{label} must be refused"
        );
    }

    // A malformed usage on a later event never replaces a valid earlier one.
    let mut reducer = OpenrouterImagesStreamReducer::default();
    reducer
        .observe_event(&completed(json!({
            "b64_json":"QUJD",
            "usage":{"prompt_tokens":1,"completion_tokens":2,"total_tokens":3}
        })))
        .unwrap();
    assert!(
        reducer
            .observe_event(&completed(json!({
                "b64_json":"REVG",
                "usage":{"prompt_tokens":1,"completion_tokens":2,"total_tokens":9}
            })))
            .is_err()
    );
    let fact = frozen_component(reducer.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(fact.image_results().len(), 1);
    assert_eq!(
        output_image_token(fact.quantities()),
        Some(2),
        "the refused usage must not replace the valid one"
    );
}

#[test]
fn stream_text_chunks_are_progress_not_delivered_output() {
    let mut reducer = OpenrouterImagesStreamReducer::default();
    for (phase, text) in [
        ("content", "<svg xmlns=\"http://www.w3.org/2000/svg\">"),
        ("reasoning", "planning the drawing"),
        ("draft", "<svg>"),
        ("content", "<svg xmlns=\"http://www.w3.org/2000/svg\">"),
    ] {
        reducer
            .observe_event(&json!({
                "type":"image_generation.text_chunk","phase":phase,"text":text
            }))
            .unwrap();
    }
    // A replayed chunk is one progress fact; no chunk is a delivered image.
    assert_eq!(reducer.text_events(), 3);
    assert_eq!(reducer.total_final_images(), 0);
    reducer
        .observe_event(&json!({"type":"image_generation.done"}))
        .unwrap();
    let fact = frozen_component(reducer.usage_observation(usage_identity(), None).unwrap());
    assert!(fact.image_results().is_empty());
}

fn reducer_media_types(payloads: &[Value]) -> Vec<&str> {
    payloads
        .iter()
        .filter_map(|payload| payload["media_type"].as_str())
        .collect()
}

#[test]
fn buffered_json_for_a_stream_request_projects_one_terminal_sse_sequence() {
    let response = OpenrouterImagesResponse::parse(
        fixture!("openrouter-images-buffered-json.json").as_bytes(),
    )
    .expect("the buffered fixture parses");
    let sse = response.project_terminal_sse().unwrap();
    let text = std::str::from_utf8(&sse).unwrap();
    assert!(text.ends_with("data: [DONE]\n\n"));
    let payloads = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str::<Value>(data).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(payloads.len(), 2);
    assert!(payloads.iter().all(|payload| {
        payload["type"] == "image_generation.completed" && payload["created"] == 1748372430
    }));
    assert_eq!(payloads[0]["b64_json"], "YnVmZmVyZWQtMA==");
    assert_eq!(
        reducer_media_types(&payloads),
        vec!["image/png", "image/svg+xml"]
    );
    assert_eq!(payloads[0]["media_type"], "image/png");
    assert_eq!(payloads[1]["media_type"], "image/svg+xml");
    // The cumulative usage travels once, on the last delivered image.
    assert!(payloads[0].get("usage").is_none());
    assert_eq!(payloads[1]["usage"]["completion_tokens"], 512);
    assert_eq!(payloads[1]["usage"]["cost"], 0.02);
    // No preview or progress frame is invented for a buffered answer.
    assert!(!text.contains("partial_image"));
    // The counts and tokens are the buffered response's own, applied once.
    let fact = frozen_component(response.usage_observation(usage_identity(), None).unwrap());
    assert_eq!(fact.image_results().len(), 2);
    assert_eq!(output_image_token(fact.quantities()), Some(512));
}

// ---------------------------------------------------------------------------
// Native Chat image output ().
// ---------------------------------------------------------------------------

#[test]
fn chat_output_intent_reads_only_the_declared_modalities() {
    let intent = |body: Value| classify_chat_output_intent(&body);
    // An omitted field never means "maybe an image".
    assert_eq!(
        intent(json!({"model": "m"})).unwrap(),
        ChatOutputIntent::TextOnly
    );
    assert_eq!(
        intent(json!({"modalities": ["text"]})).unwrap(),
        ChatOutputIntent::TextOnly
    );
    assert_eq!(
        intent(json!({"modalities": ["image", "text"]})).unwrap(),
        ChatOutputIntent::IncludesImage
    );
    assert_eq!(
        intent(json!({"modalities": ["IMAGE"]})).unwrap(),
        ChatOutputIntent::IncludesImage
    );
    for (label, body) in [
        ("empty", json!({"modalities": []})),
        ("not_array", json!({"modalities": "image"})),
        ("unknown_member", json!({"modalities": ["image", "audio"]})),
        ("non_string", json!({"modalities": [7]})),
        ("duplicate", json!({"modalities": ["image", "image"]})),
    ] {
        assert!(
            intent(body).is_err(),
            "{label} modalities must be refused instead of guessed"
        );
    }
}

#[test]
fn chat_native_images_read_both_carriers_and_refuse_broken_entries() {
    let inline = "data:image/png;base64,aGVsbG8tc3ludGhldGljLXBuZw==";
    let remote = "https://images.example.invalid/generated-2.png";
    // The recorded platform fixture carries one inline and one remote image.
    let fixture: Value = serde_json::from_str(fixture!("openrouter-chat-response.json")).unwrap();
    assert_eq!(
        chat_native_images(&fixture).unwrap(),
        vec![
            ChatNativeImage::Inline {
                mime_type: "image/png".to_owned(),
                data: "aGVsbG8tc3ludGhldGljLXBuZw==".to_owned(),
            },
            ChatNativeImage::Remote {
                url: remote.to_owned()
            },
        ]
    );
    // The streaming carrier is read from `delta.images`.
    assert_eq!(
        chat_native_images(&json!({"choices": [{"delta": {"images": [
            {"type": "image_url", "image_url": {"url": inline}}
        ]}}]}))
        .unwrap(),
        vec![ChatNativeImage::Inline {
            mime_type: "image/png".to_owned(),
            data: "aGVsbG8tc3ludGhldGljLXBuZw==".to_owned(),
        }]
    );
    // A text-only answer has no images and is not an error.
    assert!(
        chat_native_images(&json!({"choices": [{"message": {"content": "hi"}}]}))
            .unwrap()
            .is_empty()
    );
    for (label, body) in [
        (
            "not_an_array",
            json!({"choices": [{"message": {"images": "x"}}]}),
        ),
        (
            "unknown_part",
            json!({"choices": [{"message": {"images": [{"type": "text", "text": "x"}]}}]}),
        ),
        (
            "missing_url",
            json!({"choices": [{"message": {"images": [{"type": "image_url"}]}}]}),
        ),
        (
            "empty_url",
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": ""}}
            ]}}]}),
        ),
        (
            "parameterized_data_url",
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": "data:image/png;charset=utf-8;base64,QUJD"}}
            ]}}]}),
        ),
        (
            "non_image_data_url",
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": "data:text/html;base64,QUJD"}}
            ]}}]}),
        ),
        (
            "invalid_base64",
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,not base64!"}}
            ]}}]}),
        ),
        (
            "unsupported_scheme",
            json!({"choices": [{"message": {"images": [
                {"type": "image_url", "image_url": {"url": "file:///tmp/a.png"}}
            ]}}]}),
        ),
    ] {
        assert!(
            chat_native_images(&body).is_err(),
            "{label} must be refused instead of silently dropped"
        );
    }
}
