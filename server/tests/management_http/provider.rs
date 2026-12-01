use crate::native_http::{application, request, send};
use axum::http::{Method, StatusCode};
use cyder_domain::channel::{ChannelConfig, ChannelConfigShape, ChannelType, GenerationApiPolicy};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[test]
fn native_sources_and_go_options_round_trip_through_management_http() {
    crate::native_http::run_child("provider::sources_child");
}

fn config(channel: ChannelType) -> Value {
    let mut inner = match channel.definition().config_shape {
        ChannelConfigShape::KnownApiRoot => json!({"base_url_override":null}),
        ChannelConfigShape::CompatibleApiRoot => json!({"base_url":"https://source.invalid/v1"}),
        ChannelConfigShape::DeploymentRoot => json!({"base_url":"https://source.invalid/gateway"}),
        ChannelConfigShape::VertexDeployment => {
            json!({"project":"native-project","location":"us-central1"})
        }
    };
    inner["use_proxy"] = json!(false);
    inner["generation_api_policy"] =
        serde_json::to_value(GenerationApiPolicy::initial(channel)).unwrap();
    serde_json::to_value(ChannelConfig::from_json(channel, &inner.to_string()).unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn sources_child() {
    let (_database, _state, router) = application().await;
    let (status, boot, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let access = boot["data"]["access_token"].as_str().unwrap();
    let (status, definitions, _) = send(
        &router,
        request(
            Method::GET,
            "/api/admin/provider/channel-definitions",
            Some(access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let definitions = definitions["data"].as_array().unwrap();
    assert_eq!(definitions.len(), 19);
    for definition in definitions {
        assert_eq!(
            definition
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                "channel_type",
                "credential_form",
                "config_shape",
                "options_shape",
                "default_base_url",
                "allows_base_url_override",
                "model_discovery",
                "apis",
                "generation_api_priority",
            ])
        );
    }
    let mut go = Value::Null;
    for (index, channel) in ChannelType::ALL.into_iter().enumerate() {
        let mut channel_config = config(channel);
        if channel == ChannelType::OpencodeGo {
            channel_config["config"]["options"] = json!({"fixed_session_id":"native-session"});
        }
        let payload = json!({"name":channel.as_str(),"provider_key":format!("source-{index}"),"channel_type":channel,"channel_config":channel_config});
        let (status, created, _) = send(
            &router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(access),
                Some(payload),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{channel:?}");
        let created = &created["data"];
        assert_eq!(created["channel_config"], channel_config);
        assert!(created.get("config_structure_version").is_none());
        assert!(created.get("rules_version").is_none());
        let path = format!("/api/admin/provider/{}", created["id"].as_i64().unwrap());
        let (status, read, _) =
            send(&router, request(Method::GET, &path, Some(access), None)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(read["data"]["channel_config"], channel_config);
        if channel == ChannelType::OpencodeGo {
            go = created.clone();
        }
    }
    let (status, list, _) = send(
        &router,
        request(Method::GET, "/api/admin/provider/list", Some(access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 19);

    for invalid in [
        json!(null),
        json!({"fixed_session_id":" leading"}),
        json!({"fixed_session_id":"trailing "}),
        json!({"fixed_session_id":"a\nb"}),
    ] {
        let mut channel_config = config(ChannelType::OpencodeGo);
        channel_config["config"]["options"] = invalid;
        let payload = json!({"name":"Invalid","provider_key":"invalid","channel_type":"OPENCODE_GO","channel_config":channel_config});
        let (status, _, _) = send(
            &router,
            request(
                Method::POST,
                "/api/admin/provider",
                Some(access),
                Some(payload),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let mut command = config(ChannelType::CommandCode);
    command["config"]["options"] = json!({"fixed_session_id":"forbidden"});
    let (status, _, _) = send(&router, request(Method::POST, "/api/admin/provider", Some(access), Some(json!({"name":"Invalid","provider_key":"invalid","channel_type":"COMMAND_CODE","channel_config":command})))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let path = format!("/api/admin/provider/{}", go["id"].as_i64().unwrap());
    let payload = json!({"expected_revision":go["revision"],"name":"Switched","is_enabled":true,"credential_selection_mode":"QUEUE","channel_type":"COMMAND_CODE","channel_config":config(ChannelType::CommandCode)});
    let (status, changed, _) = send(
        &router,
        request(Method::PUT, &path, Some(access), Some(payload)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changed["data"]["channel_type"], "COMMAND_CODE");
    assert!(
        changed["data"]["channel_config"]["config"]
            .get("options")
            .is_none()
    );
    let (status, _, _) = send(&router, request(Method::DELETE, &path, Some(access), None)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, list, _) = send(
        &router,
        request(Method::GET, "/api/admin/provider/list", Some(access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 18);
}
