//! Pure pagination over an already authorized, current Catalog directory view.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cyder_domain::enums::DownstreamProtocol;

use crate::proxy::request_query::ProxyQuery;

use super::projection::CatalogModelView;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaginationError {
    InvalidParameter(&'static str),
    InvalidCursor,
    StalePageToken,
}

impl PaginationError {
    pub(super) const fn public_message(&self) -> &'static str {
        match self {
            Self::InvalidParameter(_) => "The model list pagination parameter is invalid.",
            Self::InvalidCursor => {
                "The model list cursor is invalid for the current visible directory."
            }
            Self::StalePageToken => "The model list has changed. Fetch the first page again.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::proxy) enum AnthropicCursor {
    After(String),
    Before(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::proxy) enum ListOptions {
    Openai,
    Anthropic {
        limit: usize,
        cursor: Option<AnthropicCursor>,
    },
    Gemini {
        page_size: usize,
        page_token: Option<String>,
    },
}

fn one<'a>(query: &'a ProxyQuery, name: &'static str) -> Result<Option<&'a str>, PaginationError> {
    query
        .single(name)
        .map_err(|_| PaginationError::InvalidParameter(name))
}

fn positive_ascii_decimal(value: &str, name: &'static str) -> Result<u64, PaginationError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(PaginationError::InvalidParameter(name));
    }
    let parsed = value
        .parse::<u64>()
        .map_err(|_| PaginationError::InvalidParameter(name))?;
    if parsed == 0 {
        return Err(PaginationError::InvalidParameter(name));
    }
    Ok(parsed)
}

impl ListOptions {
    pub(super) fn parse(
        protocol: DownstreamProtocol,
        query: &ProxyQuery,
    ) -> Result<Self, PaginationError> {
        match protocol {
            DownstreamProtocol::Openai | DownstreamProtocol::Responses => Ok(Self::Openai),
            DownstreamProtocol::Anthropic => {
                let limit = match one(query, "limit")? {
                    Some(raw) => positive_ascii_decimal(raw, "limit")?,
                    None => 20,
                };
                if limit > 1000 {
                    return Err(PaginationError::InvalidParameter("limit"));
                }
                let after = one(query, "after_id")?;
                let before = one(query, "before_id")?;
                if after.is_some() && before.is_some() {
                    return Err(PaginationError::InvalidParameter("before_id/after_id"));
                }
                let cursor = match (after, before) {
                    (Some(""), _) => return Err(PaginationError::InvalidParameter("after_id")),
                    (_, Some("")) => return Err(PaginationError::InvalidParameter("before_id")),
                    (Some(id), None) => Some(AnthropicCursor::After(id.to_owned())),
                    (None, Some(id)) => Some(AnthropicCursor::Before(id.to_owned())),
                    (None, None) => None,
                    _ => unreachable!(),
                };
                Ok(Self::Anthropic {
                    limit: limit as usize,
                    cursor,
                })
            }
            DownstreamProtocol::Gemini => {
                let size = match one(query, "pageSize")? {
                    Some(raw) => positive_ascii_decimal(raw, "pageSize")?,
                    None => 50,
                };
                let page_token = one(query, "pageToken")?;
                if page_token == Some("") {
                    return Err(PaginationError::InvalidParameter("pageToken"));
                }
                Ok(Self::Gemini {
                    page_size: size.min(1000) as usize,
                    page_token: page_token.map(ToOwned::to_owned),
                })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ListPage {
    Openai {
        models: Vec<CatalogModelView>,
    },
    Anthropic {
        models: Vec<CatalogModelView>,
        has_more: bool,
        first_id: Option<String>,
        last_id: Option<String>,
    },
    Gemini {
        models: Vec<CatalogModelView>,
        next_page_token: Option<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GeminiPageCursor {
    v: u8,
    after_id: String,
    page_size: usize,
    view_hash: String,
}

fn decode_page_token(value: &str) -> Result<GeminiPageCursor, PaginationError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| PaginationError::InvalidCursor)?;
    if URL_SAFE_NO_PAD.encode(&bytes) != value {
        return Err(PaginationError::InvalidCursor);
    }
    let cursor: GeminiPageCursor =
        serde_json::from_slice(&bytes).map_err(|_| PaginationError::InvalidCursor)?;
    if cursor.v != 1
        || cursor.after_id.is_empty()
        || cursor.after_id.chars().any(char::is_control)
        || cursor.page_size == 0
        || cursor.page_size > 1000
        || cursor.view_hash.len() != 64
        || !cursor
            .view_hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(PaginationError::InvalidCursor);
    }
    Ok(cursor)
}

fn current_view_hash(api_key_id: i64, models: &[CatalogModelView]) -> String {
    let projected = models
        .iter()
        .map(CatalogModelView::gemini)
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&("gemini-models-v1", api_key_id, projected))
        .expect("fixed model projection must serialize");
    format!("{:x}", Sha256::digest(bytes))
}

/// The caller must pass the complete current filtered view and the authenticated
/// key ID. Each call sorts its own copy and rechecks a token against that view.
pub(super) fn paginate_models(
    models: &[CatalogModelView],
    options: ListOptions,
    api_key_id: i64,
) -> Result<ListPage, PaginationError> {
    let mut sorted = models.to_vec();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    match options {
        ListOptions::Openai => Ok(ListPage::Openai { models: sorted }),
        ListOptions::Anthropic { limit, cursor } => {
            if !(1..=1000).contains(&limit) {
                return Err(PaginationError::InvalidParameter("limit"));
            }
            let (start, end, has_more) = match cursor {
                None => {
                    let end = limit.min(sorted.len());
                    (0, end, end < sorted.len())
                }
                Some(AnthropicCursor::After(id)) => {
                    let anchor = sorted
                        .binary_search_by(|model| model.id.cmp(&id))
                        .map_err(|_| PaginationError::InvalidCursor)?;
                    let start = anchor + 1;
                    let end = start.saturating_add(limit).min(sorted.len());
                    (start, end, end < sorted.len())
                }
                Some(AnthropicCursor::Before(id)) => {
                    let end = sorted
                        .binary_search_by(|model| model.id.cmp(&id))
                        .map_err(|_| PaginationError::InvalidCursor)?;
                    let start = end.saturating_sub(limit);
                    (start, end, start > 0)
                }
            };
            let page = sorted[start..end].to_vec();
            Ok(ListPage::Anthropic {
                first_id: page.first().map(|model| model.id.clone()),
                last_id: page.last().map(|model| model.id.clone()),
                models: page,
                has_more,
            })
        }
        ListOptions::Gemini {
            page_size,
            page_token,
        } => {
            if !(1..=1000).contains(&page_size) {
                return Err(PaginationError::InvalidParameter("pageSize"));
            }
            let view_hash = current_view_hash(api_key_id, &sorted);
            let start = if let Some(token) = page_token {
                let cursor = decode_page_token(&token)?;
                if cursor.page_size != page_size || cursor.view_hash != view_hash {
                    return Err(PaginationError::StalePageToken);
                }
                sorted
                    .binary_search_by(|model| model.id.cmp(&cursor.after_id))
                    .map_err(|_| PaginationError::StalePageToken)?
                    + 1
            } else {
                0
            };
            let end = start.saturating_add(page_size).min(sorted.len());
            let page = sorted[start..end].to_vec();
            let next_page_token = if end < sorted.len() {
                let after_id = page
                    .last()
                    .expect("non-empty page before more models")
                    .id
                    .clone();
                let payload = GeminiPageCursor {
                    v: 1,
                    after_id,
                    page_size,
                    view_hash,
                };
                Some(URL_SAFE_NO_PAD.encode(
                    serde_json::to_vec(&payload).expect("fixed page cursor must serialize"),
                ))
            } else {
                None
            };
            Ok(ListPage::Gemini {
                models: page,
                next_page_token,
            })
        }
    }
}

#[cfg(test)]
mod tests;
