//! Lossless query input for proxy authentication and local directory operations.
//! Validation runs before form decoding because the form decoder replaces bad
//! UTF-8 and leaves malformed percent escapes unchanged.

use std::{error::Error, fmt};

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct ProxyQuery {
    pairs: Vec<(String, String)>,
    byte_offsets: Vec<usize>,
}

impl fmt::Debug for ProxyQuery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProxyQuery")
            .field("parameter_count", &self.pairs.len())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProxyQueryErrorKind {
    InvalidPercentEncoding,
    InvalidUtf8,
    Nul,
    DuplicateParameter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProxyQueryError {
    pub kind: ProxyQueryErrorKind,
    /// Zero-based position of the affected non-empty parameter.
    pub parameter_index: usize,
    /// Byte offset in the original query, without revealing its contents.
    pub byte_offset: usize,
}

impl fmt::Display for ProxyQueryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let category = match self.kind {
            ProxyQueryErrorKind::InvalidPercentEncoding => "invalid percent encoding",
            ProxyQueryErrorKind::InvalidUtf8 => "invalid UTF-8",
            ProxyQueryErrorKind::Nul => "NUL is not allowed",
            ProxyQueryErrorKind::DuplicateParameter => "duplicate parameter",
        };
        write!(
            formatter,
            "{category} at query parameter {} (byte {})",
            self.parameter_index, self.byte_offset
        )
    }
}

impl Error for ProxyQueryError {}

impl ProxyQuery {
    pub(crate) fn parse(raw_query: &str) -> Result<Self, ProxyQueryError> {
        let mut pairs = Vec::new();
        let mut byte_offsets = Vec::new();
        let mut offset = 0;
        for segment in raw_query.split('&') {
            if !segment.is_empty() {
                let index = pairs.len();
                let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
                validate_component(key, index, offset)?;
                validate_component(
                    value,
                    index,
                    offset + key.len() + usize::from(key.len() < segment.len()),
                )?;
                let (decoded_key, decoded_value) = url::form_urlencoded::parse(segment.as_bytes())
                    .next()
                    .expect("non-empty form segment must decode to one pair");
                pairs.push((decoded_key.into_owned(), decoded_value.into_owned()));
                byte_offsets.push(offset);
            }
            offset += segment.len() + 1;
        }
        Ok(Self {
            pairs,
            byte_offsets,
        })
    }

    pub(crate) fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.pairs
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.pairs.iter().any(|(key, _)| key == name)
    }

    pub(crate) fn single(&self, name: &str) -> Result<Option<&str>, ProxyQueryError> {
        let mut found = None;
        for (index, (key, value)) in self.pairs.iter().enumerate() {
            if key == name {
                if found.is_some() {
                    return Err(ProxyQueryError {
                        kind: ProxyQueryErrorKind::DuplicateParameter,
                        parameter_index: index,
                        byte_offset: self.byte_offsets[index],
                    });
                }
                found = Some(value.as_str());
            }
        }
        Ok(found)
    }

    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    #[cfg(test)]
    pub(crate) fn byte_offset(&self, index: usize) -> Option<usize> {
        self.byte_offsets.get(index).copied()
    }
}

fn validate_component(
    component: &str,
    parameter_index: usize,
    base_offset: usize,
) -> Result<(), ProxyQueryError> {
    let raw = component.as_bytes();
    let mut decoded = Vec::with_capacity(raw.len());
    let mut position = 0;
    while position < raw.len() {
        if raw[position] == b'%' {
            let Some(first) = raw.get(position + 1).and_then(|byte| hex_digit(*byte)) else {
                return Err(ProxyQueryError {
                    kind: ProxyQueryErrorKind::InvalidPercentEncoding,
                    parameter_index,
                    byte_offset: base_offset + position,
                });
            };
            let Some(second) = raw.get(position + 2).and_then(|byte| hex_digit(*byte)) else {
                return Err(ProxyQueryError {
                    kind: ProxyQueryErrorKind::InvalidPercentEncoding,
                    parameter_index,
                    byte_offset: base_offset + position,
                });
            };
            decoded.push(first * 16 + second);
            position += 3;
        } else {
            decoded.push(if raw[position] == b'+' {
                b' '
            } else {
                raw[position]
            });
            position += 1;
        }
    }
    let decoded = std::str::from_utf8(&decoded).map_err(|_| ProxyQueryError {
        kind: ProxyQueryErrorKind::InvalidUtf8,
        parameter_index,
        byte_offset: base_offset,
    })?;
    if decoded.contains('\0') {
        return Err(ProxyQueryError {
            kind: ProxyQueryErrorKind::Nul,
            parameter_index,
            byte_offset: base_offset,
        });
    }
    Ok(())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downstream_api_query_preserves_repeats_order_and_raw_positions() {
        let query = ProxyQuery::parse("&key=a&&key=a&key=b&%6Bey=%61&Key=upper&flag&").unwrap();
        assert_eq!(
            query.values("key").collect::<Vec<_>>(),
            ["a", "a", "b", "a"]
        );
        assert_eq!(query.byte_offset(0), Some(1));
        assert_eq!(query.byte_offset(1), Some(8));
        assert_eq!(query.byte_offset(2), Some(14));
        assert_eq!(query.single("Key").unwrap(), Some("upper"));
        assert_eq!(query.single("flag").unwrap(), Some(""));
        assert!(query.contains("key"));
        assert!(!query.contains("KEY"));
        assert_eq!(query.iter().count(), 6);
        assert_eq!(ProxyQuery::parse("").unwrap().iter().count(), 0);
        assert_eq!(ProxyQuery::parse("&&").unwrap().iter().count(), 0);
    }

    #[test]
    fn downstream_api_query_uses_form_plus_and_strict_utf8() {
        let query =
            ProxyQuery::parse("name=hello+world&literal=%2B&utf8=%E4%B8%AD%E6%96%87").unwrap();
        assert_eq!(query.single("name").unwrap(), Some("hello world"));
        assert_eq!(query.single("literal").unwrap(), Some("+"));
        assert_eq!(query.single("utf8").unwrap(), Some("中文"));
        for raw in ["key=%FF", "key=%C3%28", "%FF=value"] {
            assert_eq!(
                ProxyQuery::parse(raw).unwrap_err().kind,
                ProxyQueryErrorKind::InvalidUtf8,
                "{raw}"
            );
        }
    }

    #[test]
    fn downstream_api_query_rejects_bad_escapes_and_nul_without_echoing_values() {
        for raw in ["key=%", "key=%A", "key=%GG", "key=%0X", "%Q0=value"] {
            assert_eq!(
                ProxyQuery::parse(raw).unwrap_err().kind,
                ProxyQueryErrorKind::InvalidPercentEncoding,
                "{raw}"
            );
        }
        for raw in ["key=%00", "%00=value", "key=\0"] {
            assert_eq!(
                ProxyQuery::parse(raw).unwrap_err().kind,
                ProxyQueryErrorKind::Nul,
                "{raw:?}"
            );
        }
        let query = ProxyQuery::parse("key=secret-value").unwrap();
        assert!(!format!("{query:?}").contains("secret-value"));
        let error = ProxyQuery::parse("key=secret-value&key=secret-value")
            .unwrap()
            .single("key")
            .unwrap_err();
        assert_eq!(error.kind, ProxyQueryErrorKind::DuplicateParameter);
        assert_eq!(error.parameter_index, 1);
        assert!(!format!("{error:?} {error}").contains("secret-value"));
    }

    #[test]
    fn downstream_api_query_reports_duplicate_pagination_fields_after_decoding() {
        for raw in [
            "limit=1&%6Cimit=2",
            "after_id=a&after_id=b",
            "before_id=a&before_id=b",
            "pageSize=1&pageSize=2",
            "pageToken=a&pageToken=b",
        ] {
            let query = ProxyQuery::parse(raw).unwrap();
            let name = query.iter().next().unwrap().0;
            assert_eq!(
                query.single(name).unwrap_err().kind,
                ProxyQueryErrorKind::DuplicateParameter,
                "{raw}"
            );
        }
    }
}
