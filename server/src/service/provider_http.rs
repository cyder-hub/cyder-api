use std::fmt;

use reqwest::Url;

pub(crate) const VERTEX_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
pub(crate) const ANTHROPIC_VERSION_HEADER: &str = "anthropic-version";
pub(crate) const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProviderHttpUrlError {
    InvalidUrl,
    UnsupportedScheme,
    MissingHost,
    QueryNotAllowed,
    FragmentNotAllowed,
    GeminiEncodedPathSeparatorNotAllowed,
    GeminiModelIdRequired,
    GeminiModelIdWhitespaceNotAllowed,
    GeminiModelIdInvalid,
    ProxyPathNotAllowed,
    UnsupportedVertexTokenUri,
}

impl fmt::Display for ProviderHttpUrlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidUrl => "must be a valid absolute URL",
            Self::UnsupportedScheme => "must use the http or https scheme",
            Self::MissingHost => "must include a host",
            Self::QueryNotAllowed => "must not contain a query string",
            Self::FragmentNotAllowed => "must not contain a fragment",
            Self::GeminiEncodedPathSeparatorNotAllowed => {
                "Gemini model ID must not contain encoded path separators"
            }
            Self::GeminiModelIdRequired => "Gemini model ID must not be empty",
            Self::GeminiModelIdWhitespaceNotAllowed => {
                "Gemini model ID must not contain leading or trailing whitespace"
            }
            Self::GeminiModelIdInvalid => "Gemini model ID must be one terminal path segment",
            Self::ProxyPathNotAllowed => "must not contain a non-root path",
            Self::UnsupportedVertexTokenUri => {
                "must exactly match https://oauth2.googleapis.com/token"
            }
        })
    }
}

fn parse_http_url(value: &str) -> Result<Url, ProviderHttpUrlError> {
    let url = Url::parse(value).map_err(|_| ProviderHttpUrlError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProviderHttpUrlError::UnsupportedScheme);
    }
    if url.host_str().is_none() {
        return Err(ProviderHttpUrlError::MissingHost);
    }
    Ok(url)
}

fn contains_encoded_path_separator(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("%2f") || lower.contains("%5c")
}

pub(crate) fn validate_gemini_model_id(model_id: &str) -> Result<(), ProviderHttpUrlError> {
    if model_id.is_empty() {
        return Err(ProviderHttpUrlError::GeminiModelIdRequired);
    }
    if model_id.trim() != model_id {
        return Err(ProviderHttpUrlError::GeminiModelIdWhitespaceNotAllowed);
    }
    if model_id.starts_with("models/")
        || model_id.chars().any(|character| {
            character.is_control() || matches!(character, '/' | '\\' | ':' | '?' | '#')
        })
    {
        return Err(ProviderHttpUrlError::GeminiModelIdInvalid);
    }
    if contains_encoded_path_separator(model_id) {
        return Err(ProviderHttpUrlError::GeminiEncodedPathSeparatorNotAllowed);
    }
    Ok(())
}

pub(crate) fn parse_proxy_url(value: &str) -> Result<Url, ProviderHttpUrlError> {
    let url = parse_http_url(value)?;
    if !matches!(url.path(), "" | "/") {
        return Err(ProviderHttpUrlError::ProxyPathNotAllowed);
    }
    if url.query().is_some() {
        return Err(ProviderHttpUrlError::QueryNotAllowed);
    }
    if url.fragment().is_some() {
        return Err(ProviderHttpUrlError::FragmentNotAllowed);
    }
    Ok(url)
}

pub(crate) fn validate_vertex_token_uri(value: &str) -> Result<(), ProviderHttpUrlError> {
    if value != VERTEX_TOKEN_URI {
        return Err(ProviderHttpUrlError::UnsupportedVertexTokenUri);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_model_id_is_one_safe_terminal_segment() {
        for valid in ["gemini-2.5-pro", "publishers-google_model.v1", "模型"] {
            assert_eq!(validate_gemini_model_id(valid), Ok(()));
        }
        for (invalid, error) in [
            ("", ProviderHttpUrlError::GeminiModelIdRequired),
            (
                " gemini",
                ProviderHttpUrlError::GeminiModelIdWhitespaceNotAllowed,
            ),
            ("models/gemini", ProviderHttpUrlError::GeminiModelIdInvalid),
            ("gemini/test", ProviderHttpUrlError::GeminiModelIdInvalid),
            (
                "gemini%2ftest",
                ProviderHttpUrlError::GeminiEncodedPathSeparatorNotAllowed,
            ),
        ] {
            assert_eq!(validate_gemini_model_id(invalid), Err(error));
        }
    }

    #[test]
    fn proxy_url_is_an_http_origin_without_path_query_or_fragment() {
        assert_eq!(
            parse_proxy_url("https://proxy.example.com:8443")
                .expect("origin should be accepted")
                .as_str(),
            "https://proxy.example.com:8443/"
        );
        assert_eq!(
            parse_proxy_url("ftp://proxy.example.com"),
            Err(ProviderHttpUrlError::UnsupportedScheme)
        );
        assert_eq!(
            parse_proxy_url("https://proxy.example.com/tunnel"),
            Err(ProviderHttpUrlError::ProxyPathNotAllowed)
        );
        assert_eq!(
            parse_proxy_url("https://proxy.example.com?tenant=one"),
            Err(ProviderHttpUrlError::QueryNotAllowed)
        );
        assert_eq!(
            parse_proxy_url("https://proxy.example.com#fragment"),
            Err(ProviderHttpUrlError::FragmentNotAllowed)
        );
    }

    #[test]
    fn vertex_token_uri_is_fixed() {
        assert_eq!(validate_vertex_token_uri(VERTEX_TOKEN_URI), Ok(()));
        assert_eq!(
            validate_vertex_token_uri("https://oauth2.googleapis.com/token?tenant=one"),
            Err(ProviderHttpUrlError::UnsupportedVertexTokenUri)
        );
    }
}
