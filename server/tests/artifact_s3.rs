use bytes::Bytes;
use cyder_object_store::{NamespaceMarker, ObjectKey, test_support::FixedMinioFixture};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated loopback MinIO and CYDER_S3_CONFORMANCE credentials"]
async fn finite_and_stream_capture_preserve_hashes_small_put_multipart_and_recovery() {
    cyder_api::service::artifact_test_support::fixed_minio_artifact_end_to_end().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback MinIO and CYDER_S3_CONFORMANCE credentials"]
async fn old_marker_without_current_marker_is_rejected_without_claiming_or_removing_objects() {
    let fixture = FixedMinioFixture::create(
        tokio::runtime::Handle::current(),
        format!("old-marker-rejection/{}", uuid::Uuid::new_v4()),
    )
    .await;
    let owned = fixture.clone();
    let case = async move {
        let fixture = owned;
        let old = ".cyder-request-artifact-root-v1";
        fixture
            .put_raw_logical(old, Bytes::from_static(b"cyder-request-artifact-root:v1\n"))
            .await;
        fixture
            .put_raw_logical(
                "objects/v1/retained",
                Bytes::from_static(b"synthetic retained object"),
            )
            .await;
        let marker = NamespaceMarker::try_new(
            ".cyder-request-artifact-root",
            Bytes::from_static(b"cyder-request-artifact-root\n"),
        )
        .unwrap();
        let store = fixture.store();
        assert!(store.startup(&marker).await.is_err());
        let store = store.clone();
        tokio::task::spawn_blocking(move || {
            assert!(store.head_blocking(&ObjectKey::parse(old).unwrap()).is_ok());
            assert!(
                store
                    .head_blocking(&ObjectKey::parse("objects/v1/retained").unwrap())
                    .is_ok()
            );
            assert!(
                store
                    .head_blocking(&ObjectKey::parse(".cyder-request-artifact-root").unwrap())
                    .is_err()
            );
        })
        .await
        .unwrap();
    };
    let outcome = tokio::spawn(case).await;
    fixture.cleanup().await;
    outcome.unwrap();
}
