use axum::http::HeaderMap;
use cyder_domain::request_patch::UNSUPPORTED_OBSERVABILITY_HEADERS;

pub(super) fn remove_unsupported_observability_headers(headers: &mut HeaderMap) {
    for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
        headers.remove(header);
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn sanitizer_removes_all_observability_header_values_and_preserves_non_targets() {
        let mut headers = HeaderMap::new();
        for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
            headers.append(header, HeaderValue::from_static("first"));
            headers.append(header, HeaderValue::from_static("second"));
        }
        headers.insert("x-traceparent", HeaderValue::from_static("preserved"));
        headers.insert("baggage-item", HeaderValue::from_static("preserved"));
        headers.insert(
            "authorization",
            HeaderValue::from_static("Bearer provider-credential"),
        );
        headers.insert(
            "x-request-id",
            HeaderValue::from_static("canonical-request-id"),
        );

        remove_unsupported_observability_headers(&mut headers);

        for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
            assert!(!headers.contains_key(header), "{header}");
            assert_eq!(headers.get_all(header).iter().count(), 0, "{header}");
        }
        assert_eq!(headers.get("x-traceparent").unwrap(), "preserved");
        assert_eq!(headers.get("baggage-item").unwrap(), "preserved");
        assert_eq!(
            headers.get("authorization").unwrap(),
            "Bearer provider-credential"
        );
        assert_eq!(headers.get("x-request-id").unwrap(), "canonical-request-id");
    }
}
