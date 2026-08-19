use url::{Position, Url, form_urlencoded};

use super::types::{NormalizedText, UrlSnapshot};

pub(crate) const ERROR_SUMMARY_MAX_BYTES: usize = 2048;
pub(crate) const URL_MAX_BYTES: usize = 4096;

const REDACTED_QUERY_VALUE: &str = "[REDACTED]";
const RELATIVE_URL_ORIGIN: &str = "http://request.invalid";

pub(crate) fn normalize_error_summary(value: &str) -> NormalizedText {
    let mut normalized = String::with_capacity(value.len());
    let mut inside_control_run = false;

    for character in value.chars() {
        if character.is_control() {
            if !inside_control_run {
                normalized.push(' ');
            }
            inside_control_run = true;
        } else {
            normalized.push(character);
            inside_control_run = false;
        }
    }

    truncate_text(normalized.trim(), ERROR_SUMMARY_MAX_BYTES)
}

/// Normalizes an absolute HTTP(S) URL or a downstream path/query URL.
///
/// Invalid input returns `None`; callers must never fall back to storing the
/// original string because it may still contain userinfo or credentials.
pub(crate) fn normalize_url(value: &str) -> Option<UrlSnapshot> {
    let (mut parsed, relative) = match Url::parse(value) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") && parsed.host().is_some() => {
            (parsed, false)
        }
        Ok(_) => return None,
        Err(_) if value.starts_with('/') => {
            let parsed = Url::parse(&format!("{RELATIVE_URL_ORIGIN}{value}")).ok()?;
            (parsed, true)
        }
        Err(_) => return None,
    };

    parsed.set_fragment(None);
    if !relative {
        parsed.set_username("").ok()?;
        parsed.set_password(None).ok()?;
    }

    if parsed.query().is_some() {
        let pairs = parsed
            .query_pairs()
            .map(|(name, value)| {
                let value = if is_credential_query_name(&name) {
                    REDACTED_QUERY_VALUE.to_string()
                } else {
                    value.into_owned()
                };
                (name.into_owned(), value)
            })
            .collect::<Vec<_>>();
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        serializer.extend_pairs(pairs);
        parsed.set_query(Some(&serializer.finish()));
    }

    let normalized = if relative {
        parsed[Position::BeforePath..].to_string()
    } else {
        parsed.to_string()
    };

    Some(UrlSnapshot::from_normalized(truncate_text(
        &normalized,
        URL_MAX_BYTES,
    )))
}

fn is_credential_query_name(name: &str) -> bool {
    ["key", "api_key", "access_token", "token"]
        .into_iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
}

fn truncate_text(value: &str, max_bytes: usize) -> NormalizedText {
    let original_bytes = value.len();
    if original_bytes <= max_bytes {
        return NormalizedText::new(value.to_string(), false, original_bytes);
    }

    let mut boundary = max_bytes;
    while !value.is_char_boundary(boundary) {
        boundary -= 1;
    }
    NormalizedText::new(value[..boundary].to_string(), true, original_bytes)
}

#[cfg(test)]
mod tests {
    use super::{ERROR_SUMMARY_MAX_BYTES, URL_MAX_BYTES, normalize_error_summary, normalize_url};

    #[test]
    fn error_summary_collapses_control_runs_trims_and_preserves_unicode() {
        let normalized = normalize_error_summary("\n\t  public\u{0085}\u{009f}错误 \r\n");

        assert_eq!(normalized.value(), "public 错误");
        assert!(!normalized.truncated());
        assert_eq!(normalized.original_bytes(), "public 错误".len());
    }

    #[test]
    fn error_summary_truncates_at_a_utf8_boundary() {
        let value = format!("{}界", "x".repeat(ERROR_SUMMARY_MAX_BYTES - 1));
        let normalized = normalize_error_summary(&value);

        assert!(normalized.truncated());
        assert_eq!(normalized.value().len(), ERROR_SUMMARY_MAX_BYTES - 1);
        assert_eq!(normalized.original_bytes(), value.len());
        assert!(
            normalized
                .value()
                .is_char_boundary(normalized.value().len())
        );
    }

    #[test]
    fn url_removes_userinfo_fragment_and_redacts_every_exact_credential_parameter() {
        let normalized = normalize_url(
            "https://alice:secret@example.com/v1/run?Key=one&key=two&api%5Fkey=three&access_token=four&TOKEN=five&monkey=six#secret",
        )
        .expect("valid URL should normalize");
        let parsed = url::Url::parse(normalized.value()).expect("normalized URL should parse");
        let pairs = parsed.query_pairs().collect::<Vec<_>>();

        assert_eq!(parsed.username(), "");
        assert_eq!(parsed.password(), None);
        assert_eq!(parsed.fragment(), None);
        assert_eq!((&*pairs[0].0, &*pairs[0].1), ("Key", "[REDACTED]"));
        assert_eq!((&*pairs[1].0, &*pairs[1].1), ("key", "[REDACTED]"));
        assert_eq!((&*pairs[2].0, &*pairs[2].1), ("api_key", "[REDACTED]"));
        assert_eq!((&*pairs[3].0, &*pairs[3].1), ("access_token", "[REDACTED]"));
        assert_eq!((&*pairs[4].0, &*pairs[4].1), ("TOKEN", "[REDACTED]"));
        assert_eq!((&*pairs[5].0, &*pairs[5].1), ("monkey", "six"));
    }

    #[test]
    fn downstream_path_and_query_are_normalized_without_a_synthetic_origin() {
        let normalized = normalize_url("/ai/openai/v1/models?api_key=secret&view=full")
            .expect("relative downstream URL should normalize");

        assert!(normalized.value().starts_with("/ai/openai/v1/models?"));
        assert!(!normalized.value().contains("request.invalid"));
        assert!(!normalized.value().contains("secret"));
    }

    #[test]
    fn invalid_or_non_http_urls_never_return_the_original_value() {
        assert!(normalize_url("not a URL?token=secret").is_none());
        assert!(normalize_url("file:///tmp/data?key=secret").is_none());
    }

    #[test]
    fn url_truncation_uses_the_redacted_representation_and_utf8_boundary() {
        let value = format!(
            "https://example.com/{}界?token={}",
            "x".repeat(URL_MAX_BYTES),
            "secret".repeat(32)
        );
        let normalized = normalize_url(&value).expect("valid URL should normalize");

        assert!(normalized.truncated());
        assert!(normalized.value().len() <= URL_MAX_BYTES);
        assert!(normalized.original_bytes() > URL_MAX_BYTES);
        assert!(!normalized.value().contains("secret"));
        assert!(
            normalized
                .value()
                .is_char_boundary(normalized.value().len())
        );
    }
}
