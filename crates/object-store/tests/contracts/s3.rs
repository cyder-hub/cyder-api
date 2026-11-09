use std::{io::Read, sync::Arc};

use bytes::Bytes;

use cyder_object_store::{
    CompletedPart, MultipartUpload, NamespaceMarker, ObjectKey, ObjectStore, ObjectStoreErrorKind,
    ObjectWriteCondition, ObjectWriteDisposition, ObjectWriteOutcome, ObjectWriteSpec, ScanCursor,
    ScanEntryKind, ScanRequest, ScanSpace, test_support::FixedMinioFixture,
};

const MULTIPART_PART_BYTES: usize = 5 * 1024 * 1024;

async fn blocking<T>(
    store: Arc<ObjectStore>,
    operation: impl FnOnce(&ObjectStore) -> T + Send + 'static,
) -> T
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || operation(store.as_ref()))
        .await
        .expect("fixed MinIO blocking transport task must join")
}

async fn write(
    store: Arc<ObjectStore>,
    key: ObjectKey,
    condition: ObjectWriteCondition,
    bytes: Bytes,
) -> Result<ObjectWriteOutcome, cyder_object_store::ObjectStoreError> {
    blocking(store, move |store| {
        let spec = ObjectWriteSpec::new(key, condition).with_expected_size(bytes.len() as u64);
        let mut writer = store.begin_write_blocking(spec)?;
        store.append_write_blocking(&mut writer, bytes.as_ref())?;
        store.finish_write_blocking(writer)
    })
    .await
}

async fn read(store: Arc<ObjectStore>, key: ObjectKey) -> Bytes {
    blocking(store, move |store| {
        let mut reader = store.open_reader_blocking(&key).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        Bytes::from(bytes)
    })
    .await
}

async fn scan_all(
    store: Arc<ObjectStore>,
    space: ScanSpace,
    prefix: Option<String>,
    limit: usize,
) -> Vec<cyder_object_store::ScanEntry> {
    let mut entries = Vec::new();
    let mut cursor: Option<ScanCursor> = None;
    loop {
        let page = blocking(Arc::clone(&store), {
            let prefix = prefix.clone();
            move |store| {
                store.scan_blocking(
                    ScanRequest::try_new(space, prefix, cursor, limit)
                        .expect("fixed conformance scan request must be valid"),
                )
            }
        })
        .await
        .expect("fixed MinIO scan must succeed");
        assert!(page.examined <= limit);
        entries.extend(page.entries);
        let Some(next) = page.next_cursor else {
            break;
        };
        cursor = Some(next);
    }
    entries
}

async fn conformance_case(fixture: FixedMinioFixture) {
    let store = fixture.store();
    let marker = NamespaceMarker::try_new(
        ".cyder-object-store-conformance-v1",
        Bytes::from_static(b"cyder-object-store-conformance:v1\n"),
    )
    .unwrap();
    let initial = store.startup(&marker).await.unwrap();
    assert!(initial.marker_created);
    assert_eq!(initial.unknown_objects, 0);

    fixture
        .put_raw_logical("foreign/operator-note", Bytes::from_static(b"preserve"))
        .await;
    let observed = store.startup(&marker).await.unwrap();
    assert!(!observed.marker_created);
    assert!(observed.unknown_objects >= 1);

    let exact_key = ObjectKey::parse("objects/conformance/exact.bin").unwrap();
    let exact_bytes = Bytes::from_static(b"fixed-minio-generic-exact-bytes-v1\0\xff");
    let created = write(
        Arc::clone(&store),
        exact_key.clone(),
        ObjectWriteCondition::IfAbsent,
        exact_bytes.clone(),
    )
    .await
    .unwrap();
    assert_eq!(created.disposition, ObjectWriteDisposition::Created);
    assert_eq!(created.metadata.size_bytes, exact_bytes.len() as u64);
    let read_back = read(Arc::clone(&store), exact_key.clone()).await;
    assert_eq!(read_back, exact_bytes);
    assert_eq!(stable_hash(&read_back), stable_hash(&exact_bytes));

    let collision = write(
        Arc::clone(&store),
        exact_key.clone(),
        ObjectWriteCondition::IfAbsent,
        exact_bytes.clone(),
    )
    .await
    .unwrap_err();
    assert_eq!(collision.kind(), ObjectStoreErrorKind::AlreadyExists);

    let replacement = Bytes::from_static(b"fixed-minio-generic-replacement-v1");
    let replaced = write(
        Arc::clone(&store),
        exact_key.clone(),
        ObjectWriteCondition::IfMatch(
            created
                .metadata
                .entity_tag
                .clone()
                .expect("MinIO Put must return an entity tag"),
        ),
        replacement.clone(),
    )
    .await
    .unwrap();
    assert_eq!(replaced.disposition, ObjectWriteDisposition::Replaced);
    assert_eq!(read(Arc::clone(&store), exact_key).await, replacement);

    for index in 0..5_u8 {
        write(
            Arc::clone(&store),
            ObjectKey::parse(format!("objects/conformance/page/{index}.bin")).unwrap(),
            ObjectWriteCondition::IfAbsent,
            Bytes::from(vec![index; usize::from(index) + 1]),
        )
        .await
        .unwrap();
    }
    let pages = scan_all(
        Arc::clone(&store),
        ScanSpace::Objects,
        Some("objects/conformance/page/".to_string()),
        2,
    )
    .await;
    assert_eq!(pages.len(), 5);
    assert!(
        pages
            .iter()
            .all(|entry| entry.kind() == ScanEntryKind::Object)
    );

    let multipart_key = ObjectKey::parse("objects/conformance/multipart.bin").unwrap();
    let first = deterministic_bytes(MULTIPART_PART_BYTES, 0x5a);
    let second = deterministic_bytes(257 * 1024, 0xa5);
    let expected_size = first.len() + second.len();
    let upload = blocking(Arc::clone(&store), {
        let multipart_key = multipart_key.clone();
        move |store| {
            store.create_multipart_blocking(
                ObjectWriteSpec::new(multipart_key, ObjectWriteCondition::IfAbsent)
                    .with_expected_size(expected_size as u64),
            )
        }
    })
    .await
    .unwrap();
    let first_part = upload_part(Arc::clone(&store), upload.clone(), 1, first.clone()).await;
    let second_part = upload_part(Arc::clone(&store), upload.clone(), 2, second.clone()).await;
    let completed = blocking(Arc::clone(&store), {
        let upload = upload.clone();
        move |store| {
            store.complete_multipart_blocking(
                &upload,
                vec![completed_part(first_part), completed_part(second_part)],
            )
        }
    })
    .await
    .unwrap();
    assert_eq!(completed.metadata.size_bytes, expected_size as u64);
    let multipart_bytes = read(Arc::clone(&store), multipart_key).await;
    assert_eq!(multipart_bytes.len(), expected_size);
    assert_eq!(stable_hash(&multipart_bytes), {
        let mut expected = first.to_vec();
        expected.extend_from_slice(&second);
        stable_hash(&expected)
    });

    let aborted_key = ObjectKey::parse("objects/conformance/aborted.bin").unwrap();
    let aborted = blocking(Arc::clone(&store), {
        let aborted_key = aborted_key.clone();
        move |store| {
            store.create_multipart_blocking(ObjectWriteSpec::new(
                aborted_key,
                ObjectWriteCondition::IfAbsent,
            ))
        }
    })
    .await
    .unwrap();
    let _ = upload_part(
        Arc::clone(&store),
        aborted.clone(),
        1,
        deterministic_bytes(MULTIPART_PART_BYTES, 0x33),
    )
    .await;
    blocking(Arc::clone(&store), move |store| {
        store.abort_multipart_blocking(aborted)
    })
    .await
    .unwrap();
    let missing = blocking(Arc::clone(&store), move |store| {
        store.head_blocking(&aborted_key)
    })
    .await
    .unwrap_err();
    assert_eq!(missing.kind(), ObjectStoreErrorKind::NotFound);

    let owned = blocking(Arc::clone(&store), |store| {
        store.create_multipart_blocking(ObjectWriteSpec::new(
            ObjectKey::parse("objects/conformance/orphan.bin").unwrap(),
            ObjectWriteCondition::IfAbsent,
        ))
    })
    .await
    .unwrap();
    let foreign = blocking(Arc::clone(&store), |store| {
        store.create_multipart_blocking(ObjectWriteSpec::new(
            ObjectKey::parse("foreign/pending.bin").unwrap(),
            ObjectWriteCondition::IfAbsent,
        ))
    })
    .await
    .unwrap();
    let multipart_entries = scan_all(
        Arc::clone(&store),
        ScanSpace::Multipart,
        Some("objects/".to_string()),
        2,
    )
    .await;
    let observed_owned = multipart_entries
        .iter()
        .find_map(|entry| entry.multipart_upload().cloned())
        .expect("managed multipart upload must be returned as an opaque handle");
    assert_eq!(observed_owned.key(), owned.key());
    assert!(
        multipart_entries
            .iter()
            .any(|entry| entry.kind() == ScanEntryKind::Unknown)
    );
    blocking(Arc::clone(&store), move |store| {
        store.abort_multipart_blocking(observed_owned)
    })
    .await
    .unwrap();
    blocking(store, move |store| store.abort_multipart_blocking(foreign))
        .await
        .unwrap();
}

async fn upload_part(
    store: Arc<ObjectStore>,
    upload: MultipartUpload,
    part_number: u16,
    bytes: Bytes,
) -> cyder_object_store::UploadedPart {
    blocking(store, move |store| {
        store.upload_part_blocking(&upload, part_number, bytes.as_ref())
    })
    .await
    .unwrap()
}

fn completed_part(part: cyder_object_store::UploadedPart) -> CompletedPart {
    CompletedPart {
        part_number: part.part_number,
        size_bytes: part.size_bytes,
        entity_tag: part.entity_tag,
    }
}

fn deterministic_bytes(size: usize, seed: u8) -> Bytes {
    Bytes::from(
        (0..size)
            .map(|index| {
                seed.wrapping_add(index as u8)
                    .rotate_left((index % 8) as u32)
            })
            .collect::<Vec<_>>(),
    )
}

fn stable_hash(bytes: impl AsRef<[u8]>) -> u64 {
    bytes
        .as_ref()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

async fn run_with_cleanup(prefix: String) {
    let fixture = FixedMinioFixture::create(tokio::runtime::Handle::current(), prefix).await;
    let outcome = tokio::spawn(conformance_case(fixture.clone())).await;
    fixture.cleanup().await;
    if let Err(error) = outcome {
        if error.is_panic() {
            std::panic::resume_unwind(error.into_panic());
        }
        panic!("fixed MinIO conformance task was cancelled");
    }
}

#[test]
#[ignore = "requires the fixed loopback-only MinIO conformance container"]
fn s3_fixed_minio_object_store_conformance() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        run_with_cleanup(String::new()).await;
        run_with_cleanup("stage2/nested".to_string()).await;
    });
}
