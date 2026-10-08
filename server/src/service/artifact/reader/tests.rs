use super::*;

#[test]
fn artifact_read_stream_debug_does_not_expose_content() {
    let (_tx, rx) = tokio::sync::mpsc::channel(1);
    let (_done_tx, done_rx) = tokio::sync::oneshot::channel();
    let stream = ArtifactReadStream {
        receiver: rx,
        completion: done_rx,
        verified: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        content_length: 17,
        encoding: ArtifactReadEncoding::Identity,
        content_type: ArtifactContentTypeV4::Json,
        source_content_encoding: ArtifactContentEncodingV4::Identity,
    };
    let debug = format!("{stream:?}");
    assert!(debug.contains("content_length: 17"));
}

#[tokio::test]
async fn verified_gzip_reader_withholds_tail_and_detects_same_size_corruption() {
    let data = vec![0x61; ARTIFACT_READ_CHUNK_BYTES + 13];
    for valid in [true, false] {
        let expected = lower_digest(Sha256::digest(&data));
        let mut actual = data.clone();
        if !valid {
            actual[ARTIFACT_READ_CHUNK_BYTES + 12] ^= 1;
        }
        let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let size = actual.len() as u64;
        let work = tokio::task::spawn_blocking(move || {
            stream_gzip_object(std::io::Cursor::new(actual), size, &expected, tx)
        });
        let prefix = rx.recv().await.unwrap().unwrap();
        assert_eq!(prefix.len(), ARTIFACT_READ_CHUNK_BYTES);
        assert!(
            rx.recv().await.is_none(),
            "final bytes must stay withheld until verification/writeback"
        );
        let outcome = work.await.unwrap();
        match (valid, outcome) {
            (true, BlockingReadOutcome::Verified(Some(tail))) => {
                assert_eq!(tail.as_ref(), &[0x61; 13])
            }
            (false, BlockingReadOutcome::Corrupt) => (),
            (_, outcome) => panic!("unexpected verified reader outcome: {outcome:?}"),
        }
    }
}

#[tokio::test]
async fn bounded_gzip_reader_observes_closed_consumer_without_finishing_delivery() {
    let data = vec![0x62; ARTIFACT_READ_CHUNK_BYTES * 20];
    let expected = lower_digest(Sha256::digest(&data));
    let size = data.len() as u64;
    let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
    let work = tokio::task::spawn_blocking(move || {
        stream_gzip_object(std::io::Cursor::new(data), size, &expected, tx)
    });
    assert_eq!(
        rx.recv().await.unwrap().unwrap().len(),
        ARTIFACT_READ_CHUNK_BYTES
    );
    drop(rx);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(5), work)
            .await
            .unwrap()
            .unwrap(),
        BlockingReadOutcome::Cancelled
    );
}

#[tokio::test]
async fn identity_reader_preserves_decode_bound_and_hash_before_releasing_tail() {
    use std::io::Write;
    let original = b"private-identity-fixture-bytes";
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(original).unwrap();
    let compressed = gzip.finish().unwrap();
    for exact in [true, false] {
        let object_hash = lower_digest(Sha256::digest(&compressed));
        let content_hash = lower_digest(Sha256::digest(original));
        let data = compressed.clone();
        let size = data.len() as u64;
        let decoded_size = original.len() as u64 - u64::from(!exact);
        let (tx, mut rx) = mpsc::channel(READ_CHANNEL_CAPACITY);
        let work = tokio::task::spawn_blocking(move || {
            stream_identity_object(
                std::io::Cursor::new(data),
                size,
                decoded_size,
                &object_hash,
                &content_hash,
                tx,
            )
        });
        assert!(
            rx.recv().await.is_none(),
            "one-chunk bodies remain withheld"
        );
        match (exact, work.await.unwrap()) {
            (true, BlockingReadOutcome::Verified(Some(tail))) => {
                assert_eq!(tail.as_ref(), original)
            }
            (false, BlockingReadOutcome::Corrupt) => (),
            (_, outcome) => panic!("unexpected identity reader outcome: {outcome:?}"),
        }
    }
}
