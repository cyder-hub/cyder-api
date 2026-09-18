use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use super::ChannelType;

pub const CHANNEL_CONFIG_STRUCTURE_VERSION: u32 = 1;
pub const MAX_CHANNEL_CONFIG_JSON_BYTES: usize = 8_192;
pub const MAX_CHANNEL_BASE_URL_BYTES: usize = 4_096;

#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(deny_unknown_fields)]
pub struct KnownApiRootConfig {
    pub base_url_override: Option<String>,
    pub use_proxy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct CompatibleApiRootConfig {
    pub base_url: String,
    pub use_proxy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct VertexChannelConfig {
    pub project: String,
    pub location: String,
    pub use_proxy: bool,
}

/// Only channel-specific types can construct the persisted configuration.
/// No arbitrary JSON dictionary, path override, or per-API switch is accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(
    tag = "channel_type",
    content = "config",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum ChannelConfig {
    Openai(KnownApiRootConfig),
    Anthropic(KnownApiRootConfig),
    Gemini(KnownApiRootConfig),
    VertexAi(VertexChannelConfig),
    OpenaiCompatible(CompatibleApiRootConfig),
    ResponsesCompatible(CompatibleApiRootConfig),
    AnthropicCompatible(CompatibleApiRootConfig),
    GeminiCompatible(CompatibleApiRootConfig),
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ChannelConfigError {
    #[error("channel configuration structure version is unsupported")]
    UnsupportedVersion,
    #[error("channel configuration type does not match its Provider version")]
    TypeMismatch,
    #[error("channel configuration JSON exceeds its byte budget")]
    TooLarge,
    #[error("channel configuration has invalid or unknown fields")]
    InvalidFields,
    #[error("this channel requires an explicit API root")]
    RequiredBaseUrl,
    #[error("channel API root is invalid")]
    InvalidBaseUrl,
    #[error("Vertex requires valid project and location deployment fields")]
    InvalidVertexDeployment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClearedChannelField {
    BaseUrl,
    Project,
    Location,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelTypeSwitch {
    pub config: ChannelConfig,
    pub cleared_fields: Vec<ClearedChannelField>,
}

impl ChannelConfig {
    pub const fn channel_type(&self) -> ChannelType {
        match self {
            Self::Openai(_) => ChannelType::Openai,
            Self::Anthropic(_) => ChannelType::Anthropic,
            Self::Gemini(_) => ChannelType::Gemini,
            Self::VertexAi(_) => ChannelType::VertexAi,
            Self::OpenaiCompatible(_) => ChannelType::OpenaiCompatible,
            Self::ResponsesCompatible(_) => ChannelType::ResponsesCompatible,
            Self::AnthropicCompatible(_) => ChannelType::AnthropicCompatible,
            Self::GeminiCompatible(_) => ChannelType::GeminiCompatible,
        }
    }

    pub fn use_proxy(&self) -> bool {
        match self {
            Self::Openai(c) | Self::Anthropic(c) | Self::Gemini(c) => c.use_proxy,
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => c.use_proxy,
            Self::VertexAi(c) => c.use_proxy,
        }
    }

    pub fn explicit_base_url(&self) -> Option<&str> {
        match self {
            Self::Openai(c) | Self::Anthropic(c) | Self::Gemini(c) => {
                c.base_url_override.as_deref()
            }
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => Some(&c.base_url),
            Self::VertexAi(_) => None,
        }
    }

    pub fn validate(&self) -> Result<(), ChannelConfigError> {
        match self {
            Self::VertexAi(c) => c.validate()?,
            _ => {
                if let Some(root) = self.explicit_base_url() {
                    validate_channel_api_root(root)?;
                } else if self.channel_type().definition().default_base_url.is_none() {
                    return Err(ChannelConfigError::RequiredBaseUrl);
                }
            }
        }
        Ok(())
    }

    pub fn validate_version(
        &self,
        channel_type: ChannelType,
        structure_version: u32,
    ) -> Result<(), ChannelConfigError> {
        if structure_version != CHANNEL_CONFIG_STRUCTURE_VERSION {
            return Err(ChannelConfigError::UnsupportedVersion);
        }
        if self.channel_type() != channel_type {
            return Err(ChannelConfigError::TypeMismatch);
        }
        self.validate()?;
        self.to_json()?;
        Ok(())
    }

    /// DB JSON is the bounded inner configuration, never an externally supplied tag.
    pub fn from_json(
        channel_type: ChannelType,
        structure_version: u32,
        json: &str,
    ) -> Result<Self, ChannelConfigError> {
        if structure_version != CHANNEL_CONFIG_STRUCTURE_VERSION {
            return Err(ChannelConfigError::UnsupportedVersion);
        }
        if json.len() > MAX_CHANNEL_CONFIG_JSON_BYTES {
            return Err(ChannelConfigError::TooLarge);
        }
        fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, ChannelConfigError> {
            serde_json::from_str(json).map_err(|_| ChannelConfigError::InvalidFields)
        }
        let config = match channel_type {
            ChannelType::Openai => Self::Openai(parse(json)?),
            ChannelType::Anthropic => Self::Anthropic(parse(json)?),
            ChannelType::Gemini => Self::Gemini(parse(json)?),
            ChannelType::VertexAi => Self::VertexAi(parse(json)?),
            ChannelType::OpenaiCompatible => Self::OpenaiCompatible(parse(json)?),
            ChannelType::ResponsesCompatible => Self::ResponsesCompatible(parse(json)?),
            ChannelType::AnthropicCompatible => Self::AnthropicCompatible(parse(json)?),
            ChannelType::GeminiCompatible => Self::GeminiCompatible(parse(json)?),
        };
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Result<String, ChannelConfigError> {
        self.validate()?;
        let json = match self {
            Self::Openai(c) | Self::Anthropic(c) | Self::Gemini(c) => serde_json::to_string(c),
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => serde_json::to_string(c),
            Self::VertexAi(c) => serde_json::to_string(c),
        }
        .map_err(|_| ChannelConfigError::InvalidFields)?;
        if json.len() > MAX_CHANNEL_CONFIG_JSON_BYTES {
            return Err(ChannelConfigError::TooLarge);
        }
        Ok(json)
    }

    /// No default URL is persisted or carried into a different known channel.
    /// Vertex has fixed hosts and code-constructed deployment resource paths.
    pub fn resolved_api_root(&self) -> Result<Url, ChannelConfigError> {
        self.validate()?;
        if let Self::VertexAi(c) = self {
            let host = if c.location == "global" {
                "aiplatform.googleapis.com".to_owned()
            } else {
                format!("{}-aiplatform.googleapis.com", c.location)
            };
            return Url::parse(&format!(
                "https://{host}/v1/projects/{}/locations/{}/publishers/google",
                c.project, c.location,
            ))
            .map_err(|_| ChannelConfigError::InvalidVertexDeployment);
        }
        let root = self
            .explicit_base_url()
            .or(self.channel_type().definition().default_base_url)
            .ok_or(ChannelConfigError::RequiredBaseUrl)?;
        Url::parse(root).map_err(|_| ChannelConfigError::InvalidBaseUrl)
    }

    /// A pure proposal only. It neither mutates Provider/model/credentials nor
    /// touches Patch bytes, versions, suffixes or user-enabled state.
    pub fn plan_type_switch(
        &self,
        target: ChannelType,
        vertex_deployment: Option<VertexChannelConfig>,
    ) -> Result<ChannelTypeSwitch, ChannelConfigError> {
        self.validate()?;
        if self.channel_type() == target {
            return Ok(ChannelTypeSwitch {
                config: self.clone(),
                cleared_fields: Vec::new(),
            });
        }
        let mut cleared_fields = Vec::new();
        let use_proxy = self.use_proxy();
        let root = self.explicit_base_url().map(str::to_owned);
        let config = if target == ChannelType::VertexAi {
            if root.is_some() {
                cleared_fields.push(ClearedChannelField::BaseUrl);
            }
            let mut deployment =
                vertex_deployment.ok_or(ChannelConfigError::InvalidVertexDeployment)?;
            deployment.use_proxy = use_proxy;
            Self::VertexAi(deployment)
        } else {
            if matches!(self, Self::VertexAi(_)) {
                cleared_fields
                    .extend([ClearedChannelField::Project, ClearedChannelField::Location]);
            }
            let known = || KnownApiRootConfig {
                base_url_override: root.clone(),
                use_proxy,
            };
            let compatible = || {
                root.clone()
                    .map(|base_url| CompatibleApiRootConfig {
                        base_url,
                        use_proxy,
                    })
                    .ok_or(ChannelConfigError::RequiredBaseUrl)
            };
            match target {
                ChannelType::Openai => Self::Openai(known()),
                ChannelType::Anthropic => Self::Anthropic(known()),
                ChannelType::Gemini => Self::Gemini(known()),
                ChannelType::OpenaiCompatible => Self::OpenaiCompatible(compatible()?),
                ChannelType::ResponsesCompatible => Self::ResponsesCompatible(compatible()?),
                ChannelType::AnthropicCompatible => Self::AnthropicCompatible(compatible()?),
                ChannelType::GeminiCompatible => Self::GeminiCompatible(compatible()?),
                ChannelType::VertexAi => unreachable!("handled above"),
            }
        };
        config.validate()?;
        Ok(ChannelTypeSwitch {
            config,
            cleared_fields,
        })
    }

    /// Validates an operator-supplied target configuration and describes which
    /// type-specific fields from the current configuration cannot survive the
    /// switch. This is the Manager edit-preview boundary for targets whose
    /// required values (compatible roots or Vertex deployment coordinates)
    /// cannot be invented by the server.
    pub fn plan_type_switch_to(
        &self,
        proposed: ChannelConfig,
    ) -> Result<ChannelTypeSwitch, ChannelConfigError> {
        self.validate()?;
        proposed.validate()?;
        if self.channel_type() == proposed.channel_type() {
            return Ok(ChannelTypeSwitch {
                config: proposed,
                cleared_fields: Vec::new(),
            });
        }
        let mut cleared_fields = Vec::new();
        if self.explicit_base_url().is_some() && proposed.explicit_base_url().is_none() {
            cleared_fields.push(ClearedChannelField::BaseUrl);
        }
        if matches!(self, Self::VertexAi(_)) && !matches!(proposed, Self::VertexAi(_)) {
            cleared_fields.extend([ClearedChannelField::Project, ClearedChannelField::Location]);
        }
        Ok(ChannelTypeSwitch {
            config: proposed,
            cleared_fields,
        })
    }
}

impl VertexChannelConfig {
    pub fn validate(&self) -> Result<(), ChannelConfigError> {
        // Safe bounded resource segments; location also participates in DNS.
        fn segment(s: &str) -> bool {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        }
        if !segment(&self.project) || !segment(&self.location) || self.location.len() > 63 {
            return Err(ChannelConfigError::InvalidVertexDeployment);
        }
        Ok(())
    }
}

pub fn validate_channel_api_root(value: &str) -> Result<(), ChannelConfigError> {
    if value.is_empty() {
        return Err(ChannelConfigError::RequiredBaseUrl);
    }
    if value.len() > MAX_CHANNEL_BASE_URL_BYTES
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || value.contains('\\')
    {
        return Err(ChannelConfigError::InvalidBaseUrl);
    }
    let url = Url::parse(value).map_err(|_| ChannelConfigError::InvalidBaseUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ChannelConfigError::InvalidBaseUrl);
    }
    // Inspect original segments BEFORE Url normalizes dot paths. Reject encoded
    // separators/dot traversal, including nested encoding, rather than guessing a root.
    let authority_and_path = value
        .split_once("://")
        .ok_or(ChannelConfigError::InvalidBaseUrl)?
        .1;
    let authority = authority_and_path.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(ChannelConfigError::InvalidBaseUrl);
    }
    let path = authority_and_path
        .find('/')
        .map(|i| &authority_and_path[i..])
        .unwrap_or("");
    for segment in path.split('/') {
        let mut decoded = Vec::new();
        let mut bytes = segment.as_bytes().iter().copied();
        while let Some(byte) = bytes.next() {
            if byte == b'%' {
                let high = bytes.next().and_then(|b| (b as char).to_digit(16));
                let low = bytes.next().and_then(|b| (b as char).to_digit(16));
                let (Some(high), Some(low)) = (high, low) else {
                    return Err(ChannelConfigError::InvalidBaseUrl);
                };
                decoded.push((high * 16 + low) as u8);
            } else {
                decoded.push(byte);
            }
        }
        if decoded == b"."
            || decoded == b".."
            || decoded
                .iter()
                .any(|b| matches!(b, b'/' | b'\\' | b'%' | b'?' | b'#') || b.is_ascii_control())
        {
            return Err(ChannelConfigError::InvalidBaseUrl);
        }
    }
    Ok(())
}
