#[path = "contracts/s3.rs"]
mod s3;

use std::io::Read;

use cyder_object_store::{
    LocalStoreOptions, LocalStoreOptionsInput, NamespaceMarker, ObjectKey, ObjectStore,
    ObjectStoreErrorKind, ObjectStoreOperation, ObjectWriteCondition, ObjectWriteSpec,
    StagingObjectKey,
    test_support::{FaultScript, InMemoryObjectStore, ScriptedFault},
};

#[test]
#[cfg(unix)]
fn current_artifact_marker_does_not_claim_a_nonempty_old_root() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("old-root");
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let old_marker = root.join(".cyder-request-artifact-root-v1");
    let original = b"cyder-request-artifact-root:v1\n";
    std::fs::write(&old_marker, original).unwrap();
    std::fs::set_permissions(&old_marker, std::fs::Permissions::from_mode(0o600)).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let store = runtime
        .block_on(ObjectStore::construct_local(
            LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root: root.clone(),
                protected_roots: vec![],
            })
            .unwrap(),
        ))
        .unwrap();
    let marker = NamespaceMarker::try_new(
        ".cyder-request-artifact-root",
        bytes::Bytes::from_static(b"cyder-request-artifact-root\n"),
    )
    .unwrap();
    assert!(runtime.block_on(store.startup(&marker)).is_err());
    assert_eq!(std::fs::read(&old_marker).unwrap(), original);
    assert!(!root.join(".cyder-request-artifact-root").exists());
    assert!(!root.join("objects").exists());
    assert!(!root.join("staging").exists());
}

#[test]
#[cfg(unix)]
fn missing_local_parents_are_created_privately_without_following_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let marker =
        NamespaceMarker::try_new(".test-marker", bytes::Bytes::from_static(b"test")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let start = |root| {
        runtime.block_on(async {
            let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
                root,
                protected_roots: vec![],
            })
            .unwrap();
            ObjectStore::construct_local(options)
                .await
                .unwrap()
                .startup(&marker)
                .await
        })
    };
    start(temp.path().join("data/nested/artifacts")).unwrap();
    for directory in ["data", "data/nested", "data/nested/artifacts"] {
        assert_eq!(
            temp.path()
                .join(directory)
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let elsewhere = tempfile::tempdir().unwrap();
    symlink(elsewhere.path(), temp.path().join("linked")).unwrap();
    assert!(start(temp.path().join("linked/new/artifacts")).is_err());
    assert!(!elsewhere.path().join("new").exists());
}

#[test]
fn local_roots_are_isolated_and_publish_exact_bytes() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let construct = |root| {
        runtime
            .block_on(ObjectStore::construct_local(
                LocalStoreOptions::try_new(LocalStoreOptionsInput {
                    root,
                    protected_roots: vec![],
                })
                .unwrap(),
            ))
            .unwrap()
    };
    let first_store = construct(first.path().join("objects"));
    let second_store = construct(second.path().join("objects"));
    let marker = NamespaceMarker::try_new(
        "test-marker",
        bytes::Bytes::from_static(b"synthetic test namespace"),
    )
    .unwrap();
    runtime.block_on(first_store.startup(&marker)).unwrap();
    runtime.block_on(second_store.startup(&marker)).unwrap();
    let key = ObjectKey::parse("objects/test/payload").unwrap();
    let mut writer = first_store
        .begin_write_blocking(
            ObjectWriteSpec::new(key.clone(), ObjectWriteCondition::IfAbsent)
                .with_staging_key(StagingObjectKey::parse("staging/test/pending").unwrap()),
        )
        .unwrap();
    first_store
        .append_write_blocking(&mut writer, b"\0synthetic\xff")
        .unwrap();
    first_store.finish_write_blocking(writer).unwrap();
    let mut bytes = Vec::new();
    first_store
        .open_reader_blocking(&key)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"\0synthetic\xff");
    assert_eq!(
        second_store.head_blocking(&key).unwrap_err().kind(),
        ObjectStoreErrorKind::NotFound
    );
    first_store.delete_blocking(&key).unwrap();
    assert_eq!(
        first_store.head_blocking(&key).unwrap_err().kind(),
        ObjectStoreErrorKind::NotFound
    );
}

#[test]
fn injected_write_failure_has_no_cross_fixture_state_and_can_be_aborted() {
    let script = FaultScript::new([ScriptedFault {
        operation: ObjectStoreOperation::FinishWrite,
        kind: ObjectStoreErrorKind::Transport,
        repeat: 1,
    }]);
    let first = InMemoryObjectStore::new(script.clone());
    let second = InMemoryObjectStore::default();
    let key = ObjectKey::parse("objects/test/payload").unwrap();
    let writer = first
        .begin_write_blocking(ObjectWriteSpec::new(
            key.clone(),
            ObjectWriteCondition::IfAbsent,
        ))
        .unwrap();
    assert_eq!(
        first.finish_write_blocking(writer).unwrap_err().kind(),
        ObjectStoreErrorKind::Transport
    );
    assert_eq!(script.remaining(), 0);
    for store in [&first, &second] {
        assert_eq!(
            store.head_blocking(&key).unwrap_err().kind(),
            ObjectStoreErrorKind::NotFound
        );
    }
    let writer = first
        .begin_write_blocking(ObjectWriteSpec::new(
            key.clone(),
            ObjectWriteCondition::IfAbsent,
        ))
        .unwrap();
    first.abort_write_blocking(writer).unwrap();
    assert_eq!(
        first.head_blocking(&key).unwrap_err().kind(),
        ObjectStoreErrorKind::NotFound
    );
}
