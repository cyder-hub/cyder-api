//! Artifact business-key and codec adapter for the generic Local object store.

#[cfg(test)]
pub(crate) use super::ArtifactStagingNonceV1;

mod key;
mod writer;

pub(crate) use key::*;
pub(crate) use writer::*;

#[cfg(test)]
pub(crate) fn test_object_store(
    temp: &tempfile::TempDir,
    root_path: std::path::PathBuf,
) -> std::sync::Arc<cyder_object_store::ObjectStore> {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use bytes::Bytes;
    use cyder_object_store::{
        LocalStoreOptions, LocalStoreOptionsInput, NamespaceMarker, ObjectStore,
    };

    fn ready<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("Local object-store startup unexpectedly yielded"),
        }
    }

    let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
        root: root_path,
        protected_roots: vec![
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
        ],
    })
    .unwrap();
    let store = ObjectStore::construct_local(options);
    let store = std::sync::Arc::new(ready(store).unwrap());
    let marker = NamespaceMarker::try_new(
        super::ARTIFACT_ROOT_MARKER_NAME,
        Bytes::from_static(super::ARTIFACT_ROOT_MARKER_CONTENT),
    )
    .unwrap();
    ready(store.startup(&marker)).unwrap();
    store
}
