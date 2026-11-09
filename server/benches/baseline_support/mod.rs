pub mod dataset;
pub mod frontend_host;
pub mod gateway;
pub mod http;
pub mod observation;
pub mod pricing;
pub mod records;
pub mod seed;
pub mod transform;
pub mod wallet;

use crate::Job;
use std::os::unix::fs::PermissionsExt;

pub struct Configuration {
    _private: tempfile::TempDir,
    pub listener: Option<std::net::TcpListener>,
}
pub fn configuration(job: &Job) -> Configuration {
    let mut builder = tempfile::Builder::new();
    builder.prefix("cyder-benchmark-");
    let private = if let Some(root) = &job.private_root {
        builder.tempdir_in(root).unwrap()
    } else {
        builder.tempdir().unwrap()
    };
    std::fs::set_permissions(private.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let data = private.path().join("data");
    std::fs::create_dir_all(data.join("config")).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(data.join("config"), std::fs::Permissions::from_mode(0o700)).unwrap();
    let secret = || {
        format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        )
    };
    let mut config = serde_json::json!({"host":"127.0.0.1","port":29528,"timezone":"Asia/Shanghai","jwt_secret":secret(),"secret_encryption":{"encryption_key":secret()},"db_url":data.join("db.sqlite"),"request_artifact":{"backend":{"type":"LOCAL","root":private.path().join("artifacts")}},"performance_log":{"enabled":false}});
    if job.group == "gateway-artifact" {
        config["performance_log"] =
            serde_json::json!({"enabled":true,"slow_request_ms":1,"slow_database_ms":1});
    }
    let listener = if job.group == "frontend" {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        config["port"] = serde_json::json!(port);
        config["manager_auth"] =
            serde_json::json!({"browser_origin":format!("http://127.0.0.1:{port}")});
        config["performance_log"] = serde_json::json!({"enabled":true});
        Some(listener)
    } else {
        None
    };
    let p = &job.scenarios[0].parameters;
    if p["admission"] == "redis" || p["backend"] == "redis" {
        let redis_url =
            url::Url::parse(&std::env::var("CYDER_TEST_REDIS_URL").expect("isolated Redis"))
                .unwrap();
        assert_eq!(redis_url.scheme(), "redis");
        assert_eq!(redis_url.host_str(), Some("127.0.0.1"));
        assert_eq!(redis_url.path(), "/15");
        let prefix = format!("cyder:benchmark:{}:", uuid::Uuid::new_v4().simple());
        config["redis"] = serde_json::json!({"url":std::env::var("CYDER_TEST_REDIS_URL").expect("isolated Redis"),"key_prefix":prefix});
        config["runtime_state"] = serde_json::json!({"backend":"redis","fallback_to_memory":false,"redis":{"key_prefix":prefix}});
    }
    let selected = data.join("config/config.yaml");
    std::fs::write(&selected, serde_yaml::to_string(&config).unwrap()).unwrap();
    std::fs::set_permissions(&selected, std::fs::Permissions::from_mode(0o600)).unwrap();
    // The benchmark owns this process and creates its runtime only after these writes.
    unsafe {
        for name in [
            "CYDER_HOST",
            "CYDER_PORT",
            "CYDER_LOG_LEVEL",
            "CYDER_TIMEZONE",
            "CYDER_MANAGER_AUTH_BROWSER_ORIGIN",
            "CYDER_BASE_PATH",
        ] {
            std::env::remove_var(name);
        }
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &selected);
    }
    Configuration {
        _private: private,
        listener,
    }
}
