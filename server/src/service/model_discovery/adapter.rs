use std::collections::{BTreeMap, BTreeSet};

use axum::http::{HeaderMap, HeaderValue};
use cyder_domain::{
    channel::{ChannelApiAuth, ChannelConfig, ChannelType},
    model::normalize_initial_upstream_name,
};
use reqwest::Url;
use serde::Serialize;
use serde_json::Value;

use crate::service::{
    channel_adapter::append_segments,
    provider_credential::{ProviderCredential, apply_channel_api_auth_header},
    provider_http::{ANTHROPIC_VERSION, ANTHROPIC_VERSION_HEADER},
};

pub(crate) const MAX_DIRECTORY_PAGES: usize = 50;
pub(crate) const MAX_DIRECTORY_ENTRIES: usize = 5_000;
pub(crate) const MAX_DIRECTORY_ID_BYTES: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DirectoryFailure {
    Unsupported,
    InvalidConfiguration,
    InvalidCredential,
    InvalidStructure,
    IdTooLong,
    InvalidCursor,
    RepeatedCursor,
    NoProgress,
    PageLimit,
    EntryLimit,
    Timeout,
    Transport,
    UpstreamHttp,
    InvalidJson,
    InvalidBody,
    RawBodyLimit,
    DecodedBodyLimit,
    TotalRawBodyLimit,
    TotalDecodedBodyLimit,
    ProjectionLimit,
    ContextChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectoryFormat {
    Openai,
    Anthropic,
    Gemini,
    Clinepass,
}

/// Opaque values are used only as query values on the original fixed URL.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DirectoryCursor {
    AnthropicAfter(String),
    GeminiPage(String),
}

#[derive(Clone, Debug)]
pub(crate) struct DirectoryTarget {
    url: Url,
    format: DirectoryFormat,
    auth: Option<ChannelApiAuth>,
    use_proxy: bool,
}

impl DirectoryTarget {
    pub(crate) fn resolve(config: &ChannelConfig) -> Result<Self, DirectoryFailure> {
        use ChannelType as C;
        let (format, auth, path): (_, _, &[&str]) = match config.channel_type() {
            C::VertexAi => return Err(DirectoryFailure::Unsupported),
            C::Anthropic | C::AnthropicCompatible => (
                DirectoryFormat::Anthropic,
                Some(ChannelApiAuth::AnthropicApiKey),
                &["models"],
            ),
            C::Gemini | C::GeminiCompatible => (
                DirectoryFormat::Gemini,
                Some(ChannelApiAuth::GeminiApiKey),
                &["models"],
            ),
            C::Clinepass => (
                DirectoryFormat::Clinepass,
                None,
                &["ai", "cline", "recommended-models"],
            ),
            C::Cliproxyapi | C::NewApi | C::OpencodeGo => (
                DirectoryFormat::Openai,
                Some(ChannelApiAuth::BearerApiKey),
                &["v1", "models"],
            ),
            C::CommandCode | C::OllamaCloud => (DirectoryFormat::Openai, None, &["models"]),
            C::Openai
            | C::OpenaiCompatible
            | C::ResponsesCompatible
            | C::Deepseek
            | C::Siliconflow
            | C::Openrouter
            | C::OpencodeZen
            | C::Xai => (
                DirectoryFormat::Openai,
                Some(ChannelApiAuth::BearerApiKey),
                &["models"],
            ),
        };
        let mut url = config
            .resolved_api_root()
            .map_err(|_| DirectoryFailure::InvalidConfiguration)?;
        append_segments(&mut url, path).map_err(|_| DirectoryFailure::InvalidConfiguration)?;
        Ok(Self {
            url,
            format,
            auth,
            use_proxy: config.use_proxy(),
        })
    }

    pub(crate) fn use_proxy(&self) -> bool {
        self.use_proxy
    }

    pub(crate) fn public_catalog(&self) -> bool {
        self.auth.is_none()
    }

    pub(crate) fn url(&self, cursor: Option<&DirectoryCursor>) -> Result<Url, DirectoryFailure> {
        let mut url = self.url.clone();
        if let Some(cursor) = cursor {
            match (self.format, cursor) {
                (DirectoryFormat::Anthropic, DirectoryCursor::AnthropicAfter(value)) => {
                    url.query_pairs_mut().append_pair("after_id", value);
                }
                (DirectoryFormat::Gemini, DirectoryCursor::GeminiPage(value)) => {
                    url.query_pairs_mut().append_pair("pageToken", value);
                }
                _ => return Err(DirectoryFailure::InvalidCursor),
            }
        }
        Ok(url)
    }

    pub(crate) fn authenticate(
        &self,
        headers: &mut HeaderMap,
        credential: Option<&ProviderCredential>,
    ) -> Result<(), DirectoryFailure> {
        headers.remove("authorization");
        headers.remove("x-api-key");
        headers.remove("x-goog-api-key");
        headers.remove(ANTHROPIC_VERSION_HEADER);
        if let Some(auth) = self.auth {
            apply_channel_api_auth_header(
                headers,
                auth,
                credential.ok_or(DirectoryFailure::InvalidCredential)?,
            )
            .map_err(|_| DirectoryFailure::InvalidCredential)?;
            if auth == ChannelApiAuth::AnthropicApiKey {
                headers.insert(
                    ANTHROPIC_VERSION_HEADER,
                    HeaderValue::from_static(ANTHROPIC_VERSION),
                );
            }
        }
        Ok(())
    }

    pub(crate) fn parse(&self, value: &Value) -> Result<DirectoryPage, DirectoryFailure> {
        let object = value
            .as_object()
            .ok_or(DirectoryFailure::InvalidStructure)?;
        let (array_key, id_key) = match self.format {
            DirectoryFormat::Openai | DirectoryFormat::Anthropic => ("data", "id"),
            DirectoryFormat::Gemini => ("models", "name"),
            DirectoryFormat::Clinepass => ("clinePass", "id"),
        };
        // Protobuf JSON can omit repeated fields in an empty Gemini response.
        let empty = Vec::new();
        let entries = match object.get(array_key) {
            Some(value) => value.as_array().ok_or(DirectoryFailure::InvalidStructure)?,
            None if self.format == DirectoryFormat::Gemini && !object.contains_key("error") => {
                &empty
            }
            None => return Err(DirectoryFailure::InvalidStructure),
        };
        let mut models = Vec::with_capacity(entries.len().min(MAX_DIRECTORY_ENTRIES));
        for entry in entries {
            if !entry.is_object() {
                return Err(DirectoryFailure::InvalidStructure);
            }
            let Some(raw) = entry.get(id_key).and_then(Value::as_str) else {
                models.push(DirectoryEntry {
                    id: None,
                    issue: Some(DirectoryEntryIssue::MissingId),
                });
                continue;
            };
            if raw.len() > MAX_DIRECTORY_ID_BYTES {
                return Err(DirectoryFailure::IdTooLong);
            }
            let id = if self.format == DirectoryFormat::Gemini {
                raw.strip_prefix("models/").unwrap_or(raw)
            } else {
                raw
            };
            // Import uses the exact ID for both initial names. Do not trim or
            // silently repair illegal names returned by an upstream directory.
            let issue = normalize_initial_upstream_name(id, Some(id))
                .err()
                .map(|_| DirectoryEntryIssue::InvalidName);
            models.push(DirectoryEntry {
                id: Some(id.to_owned()),
                issue,
            });
        }
        let next = match self.format {
            DirectoryFormat::Anthropic => match object.get("has_more").and_then(Value::as_bool) {
                Some(false) => None,
                Some(true) => Some(DirectoryCursor::AnthropicAfter(read_cursor(
                    object.get("last_id"),
                )?)),
                None => return Err(DirectoryFailure::InvalidStructure),
            },
            DirectoryFormat::Gemini => match object.get("nextPageToken") {
                None => None,
                Some(Value::String(token)) if token.is_empty() => None,
                Some(value) => Some(DirectoryCursor::GeminiPage(read_cursor(Some(value))?)),
            },
            DirectoryFormat::Openai | DirectoryFormat::Clinepass => None,
        };
        if next.is_some() && entries.is_empty() {
            return Err(DirectoryFailure::NoProgress);
        }
        Ok(DirectoryPage { models, next })
    }
}

fn read_cursor(value: Option<&Value>) -> Result<String, DirectoryFailure> {
    let cursor = value
        .and_then(Value::as_str)
        .filter(|value| {
            !value.is_empty()
                && value.len() <= MAX_DIRECTORY_ID_BYTES
                && !value.chars().any(char::is_control)
        })
        .ok_or(DirectoryFailure::InvalidCursor)?;
    Ok(cursor.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DirectoryEntryIssue {
    MissingId,
    InvalidName,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DirectoryEntry {
    pub id: Option<String>,
    pub issue: Option<DirectoryEntryIssue>,
}

#[derive(Clone, Debug)]
pub(crate) struct DirectoryPage {
    pub models: Vec<DirectoryEntry>,
    pub next: Option<DirectoryCursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DirectoryCompleteness {
    Complete,
    Incomplete,
}

#[derive(Default)]
pub(crate) struct DirectoryAccumulator {
    entries: BTreeMap<String, DirectoryEntry>,
    cursors: BTreeSet<DirectoryCursor>,
    pub pages: usize,
    pub missing_ids: usize,
    pub duplicates: usize,
    complete: bool,
}

impl DirectoryAccumulator {
    pub(crate) fn accept(
        &mut self,
        page: DirectoryPage,
    ) -> Result<Option<DirectoryCursor>, DirectoryFailure> {
        if self.complete || self.pages >= MAX_DIRECTORY_PAGES {
            return Err(DirectoryFailure::PageLimit);
        }
        self.pages += 1;
        let before = self.entries.len();
        for entry in page.models {
            if let Some(id) = &entry.id {
                if self.entries.contains_key(id) {
                    self.duplicates += 1;
                } else {
                    if self.entries.len() >= MAX_DIRECTORY_ENTRIES {
                        return Err(DirectoryFailure::EntryLimit);
                    }
                    self.entries.insert(id.clone(), entry);
                }
            } else {
                self.missing_ids += 1;
            }
        }
        if let Some(cursor) = &page.next {
            if !self.cursors.insert(cursor.clone()) {
                return Err(DirectoryFailure::RepeatedCursor);
            }
            if self.entries.len() == before {
                return Err(DirectoryFailure::NoProgress);
            }
            if self.pages == MAX_DIRECTORY_PAGES {
                return Err(DirectoryFailure::PageLimit);
            }
        } else {
            self.complete = true;
        }
        Ok(page.next)
    }

    pub(crate) fn completeness(&self) -> DirectoryCompleteness {
        if self.complete {
            DirectoryCompleteness::Complete
        } else {
            DirectoryCompleteness::Incomplete
        }
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &DirectoryEntry> {
        self.entries.values()
    }
}
