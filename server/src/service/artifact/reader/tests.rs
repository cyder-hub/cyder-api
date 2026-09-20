use super::*;

#[test]
fn artifact_read_stream_debug_does_not_expose_content() {
    let (_tx, rx) = tokio::sync::mpsc::channel(1);
    let (_done_tx, done_rx) = tokio::sync::oneshot::channel();
    let stream = ArtifactReadStream {
        receiver: rx,
        completion: done_rx,
        content_length: 17,
        encoding: ArtifactReadEncoding::Identity,
        content_type: ArtifactContentTypeV4::Json,
        source_content_encoding: ArtifactContentEncodingV4::Identity,
    };
    let debug = format!("{stream:?}");
    assert!(debug.contains("content_length: 17"));
}
