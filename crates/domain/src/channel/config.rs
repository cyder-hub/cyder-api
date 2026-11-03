use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use super::{
    ChannelType, GenerationApiPolicy, GenerationApiPolicyError, GenerationApiPolicySwitch,
    HISTORICAL_CHANNEL_RULES_V1, channel_rules_definition,
};

pub const CHANNEL_CONFIG_STRUCTURE_VERSION: u32 = 2;
pub const MAX_CHANNEL_CONFIG_JSON_BYTES: usize = 8_192;
pub const MAX_CHANNEL_BASE_URL_BYTES: usize = 4_096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct KnownApiRootConfig {
    pub base_url_override: Option<String>,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct CompatibleApiRootConfig {
    pub base_url: String,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct DeploymentRootConfig {
    pub base_url: String,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
}

/// OpenRouter's typed option set. `options` and the
/// flag inside it are normalized to `true` when absent; an explicit `false` is
/// preserved; null, a wrong type, an unknown sibling option and this option
/// carried by a different channel are all refused.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(deny_unknown_fields)]
pub struct OpenRouterOptions {
    #[serde(default = "default_true")]
    pub enforce_parameter_support: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for OpenRouterOptions {
    fn default() -> Self {
        Self {
            enforce_parameter_support: true,
        }
    }
}

impl OpenRouterOptions {
    pub fn validate(&self, channel_type: ChannelType) -> Result<(), ChannelConfigError> {
        if channel_type != ChannelType::Openrouter {
            return Err(ChannelConfigError::InvalidFields);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct OpenrouterChannelConfig {
    pub base_url_override: Option<String>,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
    #[serde(default)]
    pub options: OpenRouterOptions,
}

impl OpenrouterChannelConfig {
    pub fn for_channel() -> Self {
        Self {
            base_url_override: None,
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openrouter),
            options: OpenRouterOptions::default(),
        }
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(deny_unknown_fields)]
pub struct OpencodeGoOptions {
    #[serde(default, deserialize_with = "deserialize_fixed_session_id")]
    pub fixed_session_id: Option<String>,
}

pub fn validate_opencode_go_fixed_session_id(value: &str) -> Result<(), ChannelConfigError> {
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
        || http::HeaderValue::from_str(value).is_err()
    {
        return Err(ChannelConfigError::InvalidFixedSessionId);
    }
    Ok(())
}

fn deserialize_fixed_session_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    use serde::de::Error;
    let value = Option::<String>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) => {
            validate_opencode_go_fixed_session_id(&value).map_err(D::Error::custom)?;
            Ok(Some(value))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct OpencodeGoChannelConfig {
    pub base_url_override: Option<String>,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
    #[serde(default)]
    pub options: OpencodeGoOptions,
}

impl OpencodeGoChannelConfig {
    pub fn for_channel() -> Self {
        Self {
            base_url_override: None,
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(ChannelType::OpencodeGo),
            options: OpencodeGoOptions::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode)]
#[serde(deny_unknown_fields)]
pub struct VertexChannelConfig {
    pub project: String,
    pub location: String,
    pub use_proxy: bool,
    pub generation_api_policy: GenerationApiPolicy,
}

impl KnownApiRootConfig {
    pub fn for_channel(channel: ChannelType) -> Self {
        Self {
            base_url_override: None,
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        }
    }
}

impl Default for KnownApiRootConfig {
    fn default() -> Self {
        Self::for_channel(ChannelType::Openai)
    }
}

/// Only channel-specific types can construct the persisted configuration.
/// No arbitrary JSON dictionary or path override is accepted. The instance
/// generation policy controls only the code-owned generation API definitions.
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
    Deepseek(KnownApiRootConfig),
    Clinepass(KnownApiRootConfig),
    Cliproxyapi(DeploymentRootConfig),
    Siliconflow(KnownApiRootConfig),
    Openrouter(OpenrouterChannelConfig),
    OpencodeZen(KnownApiRootConfig),
    Xai(KnownApiRootConfig),
    NewApi(DeploymentRootConfig),
    OpencodeGo(OpencodeGoChannelConfig),
    CommandCode(KnownApiRootConfig),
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
    #[error("deployment root must not end in a protocol version path")]
    InvalidDeploymentRoot,
    #[error("Vertex requires valid project and location deployment fields")]
    InvalidVertexDeployment,
    #[error(
        "fixed session ID must be a valid 1–256 byte HTTP header value without control characters or surrounding whitespace"
    )]
    InvalidFixedSessionId,
    #[error(transparent)]
    InvalidGenerationApiPolicy(#[from] GenerationApiPolicyError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClearedChannelField {
    BaseUrl,
    Project,
    Location,
    FixedSessionId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelTypeSwitch {
    pub config: ChannelConfig,
    pub cleared_fields: Vec<ClearedChannelField>,
    pub generation_policy_switch: GenerationApiPolicySwitch,
}

/// The minimal, strongly typed channel request policy that Service freezes into
/// one plan and hands to Transform. Transform never reads the database or any
/// global configuration; the assessment keeps this value for post-Patch checks.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(deny_unknown_fields)]
pub struct ChannelRequestPolicy {
    /// `Some` only for the OpenRouter conversation APIs. `Some(true)` requires
    /// `provider.require_parameters: true` on the final request; `Some(false)`
    /// injects nothing and preserves the caller's value.
    pub enforce_parameter_support: Option<bool>,
    /// Whether the generic OpenAI-wire transform must force
    /// `stream_options.include_usage=true`. Platforms that report streaming
    /// usage without that request flag disable this explicitly.
    pub force_openai_stream_usage: bool,
}

impl Default for ChannelRequestPolicy {
    fn default() -> Self {
        Self {
            enforce_parameter_support: None,
            force_openai_stream_usage: true,
        }
    }
}

impl ChannelRequestPolicy {
    pub const fn requires_parameter_support(self) -> bool {
        matches!(self.enforce_parameter_support, Some(true))
    }

    /// The old generic OpenAI-wire usage rule forces `include_usage: true`.
    /// OpenRouter returns usage automatically, so that rule must not run for
    /// it; every other channel keeps the existing behaviour.
    pub const fn forces_openai_stream_usage(self) -> bool {
        self.force_openai_stream_usage
    }
}

impl ChannelConfig {
    /// Only an OpenRouter instance owns the parameter-support policy. Every
    /// other channel freezes the empty policy.
    pub fn request_policy(&self) -> ChannelRequestPolicy {
        match self {
            Self::Openrouter(config) => ChannelRequestPolicy {
                enforce_parameter_support: Some(config.options.enforce_parameter_support),
                force_openai_stream_usage: false,
            },
            _ => ChannelRequestPolicy::default(),
        }
    }

    pub fn generation_api_policy(&self) -> &GenerationApiPolicy {
        match self {
            Self::Openai(c)
            | Self::Anthropic(c)
            | Self::Gemini(c)
            | Self::Deepseek(c)
            | Self::Clinepass(c)
            | Self::Siliconflow(c)
            | Self::CommandCode(c)
            | Self::OpencodeZen(c) => &c.generation_api_policy,
            Self::Xai(c) => &c.generation_api_policy,
            Self::Openrouter(c) => &c.generation_api_policy,
            Self::OpencodeGo(c) => &c.generation_api_policy,
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => &c.generation_api_policy,
            Self::Cliproxyapi(c) | Self::NewApi(c) => &c.generation_api_policy,
            Self::VertexAi(c) => &c.generation_api_policy,
        }
    }

    fn replace_generation_api_policy(&mut self, policy: GenerationApiPolicy) {
        match self {
            Self::Openai(c)
            | Self::Anthropic(c)
            | Self::Gemini(c)
            | Self::Deepseek(c)
            | Self::Clinepass(c)
            | Self::Siliconflow(c)
            | Self::CommandCode(c)
            | Self::OpencodeZen(c) => c.generation_api_policy = policy,
            Self::Xai(c) => c.generation_api_policy = policy,
            Self::Openrouter(c) => c.generation_api_policy = policy,
            Self::OpencodeGo(c) => c.generation_api_policy = policy,
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => c.generation_api_policy = policy,
            Self::Cliproxyapi(c) | Self::NewApi(c) => c.generation_api_policy = policy,
            Self::VertexAi(c) => c.generation_api_policy = policy,
        }
    }

    pub fn set_generation_api_policy(
        &mut self,
        policy: GenerationApiPolicy,
    ) -> Result<(), ChannelConfigError> {
        policy.validate_for(self.channel_type())?;
        self.replace_generation_api_policy(policy);
        Ok(())
    }
    pub const fn channel_type(&self) -> ChannelType {
        match self {
            Self::Openai(_) => ChannelType::Openai,
            Self::Anthropic(_) => ChannelType::Anthropic,
            Self::Gemini(_) => ChannelType::Gemini,
            Self::Deepseek(_) => ChannelType::Deepseek,
            Self::Clinepass(_) => ChannelType::Clinepass,
            Self::Cliproxyapi(_) => ChannelType::Cliproxyapi,
            Self::Siliconflow(_) => ChannelType::Siliconflow,
            Self::Openrouter(_) => ChannelType::Openrouter,
            Self::OpencodeZen(_) => ChannelType::OpencodeZen,
            Self::Xai(_) => ChannelType::Xai,
            Self::NewApi(_) => ChannelType::NewApi,
            Self::OpencodeGo(_) => ChannelType::OpencodeGo,
            Self::CommandCode(_) => ChannelType::CommandCode,
            Self::VertexAi(_) => ChannelType::VertexAi,
            Self::OpenaiCompatible(_) => ChannelType::OpenaiCompatible,
            Self::ResponsesCompatible(_) => ChannelType::ResponsesCompatible,
            Self::AnthropicCompatible(_) => ChannelType::AnthropicCompatible,
            Self::GeminiCompatible(_) => ChannelType::GeminiCompatible,
        }
    }

    pub fn use_proxy(&self) -> bool {
        match self {
            Self::Openai(c)
            | Self::Anthropic(c)
            | Self::Gemini(c)
            | Self::Deepseek(c)
            | Self::Clinepass(c)
            | Self::Siliconflow(c)
            | Self::CommandCode(c)
            | Self::OpencodeZen(c) => c.use_proxy,
            Self::Xai(c) => c.use_proxy,
            Self::Openrouter(c) => c.use_proxy,
            Self::OpencodeGo(c) => c.use_proxy,
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => c.use_proxy,
            Self::Cliproxyapi(c) | Self::NewApi(c) => c.use_proxy,
            Self::VertexAi(c) => c.use_proxy,
        }
    }

    pub fn explicit_base_url(&self) -> Option<&str> {
        match self {
            Self::Openai(c)
            | Self::Anthropic(c)
            | Self::Gemini(c)
            | Self::Deepseek(c)
            | Self::Clinepass(c)
            | Self::Siliconflow(c)
            | Self::CommandCode(c)
            | Self::OpencodeZen(c) => c.base_url_override.as_deref(),
            Self::Xai(c) => c.base_url_override.as_deref(),
            Self::Openrouter(c) => c.base_url_override.as_deref(),
            Self::OpencodeGo(c) => c.base_url_override.as_deref(),
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => Some(&c.base_url),
            Self::Cliproxyapi(c) | Self::NewApi(c) => Some(&c.base_url),
            Self::VertexAi(_) => None,
        }
    }

    pub fn validate(&self) -> Result<(), ChannelConfigError> {
        self.generation_api_policy()
            .validate_for(self.channel_type())?;
        if let Self::Openrouter(config) = self {
            config.options.validate(self.channel_type())?;
        }
        if let Self::OpencodeGo(config) = self
            && let Some(value) = &config.options.fixed_session_id
        {
            validate_opencode_go_fixed_session_id(value)?;
        }
        self.validate_connection()
    }

    fn validate_connection(&self) -> Result<(), ChannelConfigError> {
        match self {
            Self::VertexAi(c) => c.validate()?,
            Self::Cliproxyapi(c) | Self::NewApi(c) => validate_deployment_root(&c.base_url)?,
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
        if !matches!(structure_version, 1 | CHANNEL_CONFIG_STRUCTURE_VERSION)
            || (structure_version == 1
                && matches!(
                    channel_type,
                    ChannelType::Xai
                        | ChannelType::NewApi
                        | ChannelType::OpencodeGo
                        | ChannelType::CommandCode
                ))
        {
            return Err(ChannelConfigError::UnsupportedVersion);
        }
        if self.channel_type() != channel_type {
            return Err(ChannelConfigError::TypeMismatch);
        }
        if structure_version == 1
            && self.generation_api_policy() != &frozen_v1_initial_policy(channel_type)?
        {
            return Err(ChannelConfigError::InvalidFields);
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
        if !matches!(structure_version, 1 | CHANNEL_CONFIG_STRUCTURE_VERSION)
            || (structure_version == 1
                && matches!(
                    channel_type,
                    ChannelType::Xai
                        | ChannelType::NewApi
                        | ChannelType::OpencodeGo
                        | ChannelType::CommandCode
                ))
        {
            return Err(ChannelConfigError::UnsupportedVersion);
        }
        if json.len() > MAX_CHANNEL_CONFIG_JSON_BYTES {
            return Err(ChannelConfigError::TooLarge);
        }
        fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, ChannelConfigError> {
            serde_json::from_str(json).map_err(|_| ChannelConfigError::InvalidFields)
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct KnownV1 {
            base_url_override: Option<String>,
            use_proxy: bool,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CompatibleV1 {
            base_url: String,
            use_proxy: bool,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct VertexV1 {
            project: String,
            location: String,
            use_proxy: bool,
        }
        let known = || -> Result<KnownApiRootConfig, ChannelConfigError> {
            if structure_version == 1 {
                let c: KnownV1 = parse(json)?;
                Ok(KnownApiRootConfig {
                    base_url_override: c.base_url_override,
                    use_proxy: c.use_proxy,
                    generation_api_policy: frozen_v1_initial_policy(channel_type)?,
                })
            } else {
                parse(json)
            }
        };
        let compatible = || -> Result<CompatibleApiRootConfig, ChannelConfigError> {
            if structure_version == 1 {
                let c: CompatibleV1 = parse(json)?;
                Ok(CompatibleApiRootConfig {
                    base_url: c.base_url,
                    use_proxy: c.use_proxy,
                    generation_api_policy: frozen_v1_initial_policy(channel_type)?,
                })
            } else {
                parse(json)
            }
        };
        let config = match channel_type {
            ChannelType::Openai => Self::Openai(known()?),
            ChannelType::Anthropic => Self::Anthropic(known()?),
            ChannelType::Gemini => Self::Gemini(known()?),
            ChannelType::Deepseek => Self::Deepseek(known()?),
            ChannelType::Clinepass => Self::Clinepass(known()?),
            ChannelType::Siliconflow => Self::Siliconflow(known()?),
            ChannelType::Cliproxyapi => {
                if structure_version == 1 {
                    return Err(ChannelConfigError::UnsupportedVersion);
                }
                Self::Cliproxyapi(parse(json)?)
            }
            ChannelType::Openrouter => {
                // The shape exists only for a new ChannelType, so Config V1
                // has no meaning for it and is refused instead of defaulted.
                if structure_version == 1 {
                    return Err(ChannelConfigError::UnsupportedVersion);
                }
                Self::Openrouter(parse(json)?)
            }
            ChannelType::OpencodeZen => {
                if structure_version == 1 {
                    return Err(ChannelConfigError::UnsupportedVersion);
                }
                Self::OpencodeZen(parse(json)?)
            }
            ChannelType::Xai => Self::Xai(parse(json)?),
            ChannelType::NewApi => Self::NewApi(parse(json)?),
            ChannelType::OpencodeGo => Self::OpencodeGo(parse(json)?),
            ChannelType::CommandCode => Self::CommandCode(parse(json)?),
            ChannelType::VertexAi => Self::VertexAi(if structure_version == 1 {
                let c: VertexV1 = parse(json)?;
                VertexChannelConfig {
                    project: c.project,
                    location: c.location,
                    use_proxy: c.use_proxy,
                    generation_api_policy: frozen_v1_initial_policy(channel_type)?,
                }
            } else {
                parse(json)?
            }),
            ChannelType::OpenaiCompatible => Self::OpenaiCompatible(compatible()?),
            ChannelType::ResponsesCompatible => Self::ResponsesCompatible(compatible()?),
            ChannelType::AnthropicCompatible => Self::AnthropicCompatible(compatible()?),
            ChannelType::GeminiCompatible => Self::GeminiCompatible(compatible()?),
        };
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Result<String, ChannelConfigError> {
        self.validate()?;
        let json = match self {
            Self::Openai(c)
            | Self::Anthropic(c)
            | Self::Gemini(c)
            | Self::Deepseek(c)
            | Self::Clinepass(c)
            | Self::Siliconflow(c)
            | Self::CommandCode(c)
            | Self::OpencodeZen(c) => serde_json::to_string(c),
            Self::Xai(c) => serde_json::to_string(c),
            Self::Openrouter(c) => serde_json::to_string(c),
            Self::OpencodeGo(c) => serde_json::to_string(c),
            Self::OpenaiCompatible(c)
            | Self::ResponsesCompatible(c)
            | Self::AnthropicCompatible(c)
            | Self::GeminiCompatible(c) => serde_json::to_string(c),
            Self::Cliproxyapi(c) | Self::NewApi(c) => serde_json::to_string(c),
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
        let generation_policy_switch = self
            .generation_api_policy()
            .plan_type_switch(self.channel_type(), target)?;
        if self.channel_type() == target {
            return Ok(ChannelTypeSwitch {
                config: self.clone(),
                cleared_fields: Vec::new(),
                generation_policy_switch,
            });
        }
        let mut cleared_fields = Vec::new();
        if matches!(self, Self::OpencodeGo(config) if config.options.fixed_session_id.is_some()) {
            cleared_fields.push(ClearedChannelField::FixedSessionId);
        }
        let use_proxy = self.use_proxy();
        let crosses_deployment_root = matches!(self, Self::Cliproxyapi(_) | Self::NewApi(_))
            != matches!(target, ChannelType::Cliproxyapi | ChannelType::NewApi);
        if crosses_deployment_root && self.explicit_base_url().is_some() {
            cleared_fields.push(ClearedChannelField::BaseUrl);
        }
        let root = (!crosses_deployment_root)
            .then(|| self.explicit_base_url().map(str::to_owned))
            .flatten();
        let mut config = if target == ChannelType::VertexAi {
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
                generation_api_policy: generation_policy_switch.policy.clone(),
            };
            // The typed option set is channel-owned, so a switch into
            // OpenRouter starts from the code default rather than carrying
            // another channel's options.
            let openrouter = || OpenrouterChannelConfig {
                base_url_override: root.clone(),
                use_proxy,
                generation_api_policy: generation_policy_switch.policy.clone(),
                options: OpenRouterOptions::default(),
            };
            let compatible = || {
                root.clone()
                    .map(|base_url| CompatibleApiRootConfig {
                        base_url,
                        use_proxy,
                        generation_api_policy: generation_policy_switch.policy.clone(),
                    })
                    .ok_or(ChannelConfigError::RequiredBaseUrl)
            };
            match target {
                ChannelType::Openai => Self::Openai(known()),
                ChannelType::Anthropic => Self::Anthropic(known()),
                ChannelType::Gemini => Self::Gemini(known()),
                ChannelType::Deepseek => Self::Deepseek(known()),
                ChannelType::Clinepass => Self::Clinepass(known()),
                ChannelType::Siliconflow => Self::Siliconflow(known()),
                ChannelType::Openrouter => Self::Openrouter(openrouter()),
                ChannelType::OpencodeZen => Self::OpencodeZen(known()),
                ChannelType::Xai => Self::Xai(known()),
                ChannelType::CommandCode => Self::CommandCode(known()),
                ChannelType::OpencodeGo => Self::OpencodeGo(OpencodeGoChannelConfig {
                    base_url_override: root.clone(),
                    use_proxy,
                    generation_api_policy: generation_policy_switch.policy.clone(),
                    options: OpencodeGoOptions::default(),
                }),
                ChannelType::Cliproxyapi | ChannelType::NewApi => {
                    let deployment = root
                        .clone()
                        .map(|base_url| DeploymentRootConfig {
                            base_url,
                            use_proxy,
                            generation_api_policy: generation_policy_switch.policy.clone(),
                        })
                        .ok_or(ChannelConfigError::RequiredBaseUrl)?;
                    if target == ChannelType::NewApi {
                        Self::NewApi(deployment)
                    } else {
                        Self::Cliproxyapi(deployment)
                    }
                }
                ChannelType::OpenaiCompatible => Self::OpenaiCompatible(compatible()?),
                ChannelType::ResponsesCompatible => Self::ResponsesCompatible(compatible()?),
                ChannelType::AnthropicCompatible => Self::AnthropicCompatible(compatible()?),
                ChannelType::GeminiCompatible => Self::GeminiCompatible(compatible()?),
                ChannelType::VertexAi => unreachable!("handled above"),
            }
        };
        config.replace_generation_api_policy(generation_policy_switch.policy.clone());
        config.validate_connection()?;
        Ok(ChannelTypeSwitch {
            config,
            cleared_fields,
            generation_policy_switch,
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
        proposed.validate_connection()?;
        let generation_policy_switch = self
            .generation_api_policy()
            .plan_type_switch(self.channel_type(), proposed.channel_type())?;
        let mut proposed = proposed;
        if self.channel_type() == proposed.channel_type() {
            proposed.validate()?;
            let generation_policy_switch = GenerationApiPolicySwitch {
                policy: proposed.generation_api_policy().clone(),
                cleared_apis: Vec::new(),
                default_reset: false,
                issues: Vec::new(),
            };
            return Ok(ChannelTypeSwitch {
                config: proposed,
                cleared_fields: Vec::new(),
                generation_policy_switch,
            });
        }
        proposed.replace_generation_api_policy(generation_policy_switch.policy.clone());
        let mut cleared_fields = Vec::new();
        if matches!(self, Self::OpencodeGo(config) if config.options.fixed_session_id.is_some()) {
            cleared_fields.push(ClearedChannelField::FixedSessionId);
        }
        let crosses_deployment_root = matches!(self, Self::Cliproxyapi(_) | Self::NewApi(_))
            != matches!(proposed, Self::Cliproxyapi(_) | Self::NewApi(_));
        if self.explicit_base_url().is_some()
            && (proposed.explicit_base_url().is_none() || crosses_deployment_root)
        {
            cleared_fields.push(ClearedChannelField::BaseUrl);
        }
        if matches!(self, Self::VertexAi(_)) && !matches!(proposed, Self::VertexAi(_)) {
            cleared_fields.extend([ClearedChannelField::Project, ClearedChannelField::Location]);
        }
        Ok(ChannelTypeSwitch {
            config: proposed,
            cleared_fields,
            generation_policy_switch,
        })
    }
}

/// Read-only V1 projection uses frozen old defaults, never a current definition
/// whose default or generation API list may change in a later rule version.
fn frozen_v1_initial_policy(
    channel: ChannelType,
) -> Result<GenerationApiPolicy, ChannelConfigError> {
    let rules = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V1)
        .map_err(|_| ChannelConfigError::UnsupportedVersion)?;
    Ok(GenerationApiPolicy::historical_initial(
        rules.initial_default_api(),
    ))
}

#[cfg(test)]
mod generation_policy_tests {
    use super::*;
    use crate::channel::ChannelApiId;

    #[test]
    fn v1_is_read_only_projection_and_current_serialization_requires_explicit_policy() {
        let old = r#"{"base_url_override":null,"use_proxy":false}"#;
        let mut config = ChannelConfig::from_json(ChannelType::Openai, 1, old).unwrap();
        assert_eq!(
            config.generation_api_policy(),
            &GenerationApiPolicy::initial(ChannelType::Openai)
        );
        assert!(ChannelConfig::from_json(ChannelType::Openai, 2, old).is_err());
        let current = config.to_json().unwrap();
        assert!(current.contains("generation_api_policy"));
        assert!(ChannelConfig::from_json(ChannelType::Openai, 1, &current).is_err());
        assert_eq!(
            ChannelConfig::from_json(ChannelType::Openai, 2, &current).unwrap(),
            config
        );
        config
            .set_generation_api_policy(
                GenerationApiPolicy::try_new(
                    ChannelType::Openai,
                    ChannelApiId::ChatCompletions,
                    [ChannelApiId::Responses],
                )
                .unwrap(),
            )
            .unwrap();
        assert!(config.validate_version(ChannelType::Openai, 1).is_err());
        assert!(config.validate_version(ChannelType::Openai, 2).is_ok());
        let invalid = r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"responses","disabled_apis":["responses"]}}"#;
        assert!(matches!(
            ChannelConfig::from_json(ChannelType::Openai, 2, invalid),
            Err(ChannelConfigError::InvalidGenerationApiPolicy(
                GenerationApiPolicyError::DefaultDisabled { .. }
            ))
        ));
    }

    #[test]
    fn type_switch_preview_retains_conflict_and_current_save_validation_rejects_it() {
        let mut config = ChannelConfig::Openai(KnownApiRootConfig::default());
        config
            .set_generation_api_policy(
                GenerationApiPolicy::try_new(
                    ChannelType::Openai,
                    ChannelApiId::ChatCompletions,
                    [ChannelApiId::Responses],
                )
                .unwrap(),
            )
            .unwrap();
        let proposal = ChannelConfig::ResponsesCompatible(CompatibleApiRootConfig {
            base_url: "https://synthetic.invalid/v1".into(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(ChannelType::ResponsesCompatible),
        });
        let preview = config.plan_type_switch_to(proposal).unwrap();
        assert!(preview.generation_policy_switch.default_reset);
        assert_eq!(preview.generation_policy_switch.issues.len(), 2);
        assert!(
            preview
                .config
                .generation_api_policy()
                .disabled_apis()
                .contains(&ChannelApiId::Responses)
        );
        assert!(preview.config.validate().is_err());
        assert!(preview.config.to_json().is_err());
        assert_eq!(
            config.generation_api_policy().default_api(),
            ChannelApiId::ChatCompletions
        );
    }

    #[test]
    fn same_channel_preview_uses_explicit_new_policy_without_resetting_it() {
        let old = ChannelConfig::Openai(KnownApiRootConfig::default());
        let mut proposed = old.clone();
        let policy = GenerationApiPolicy::try_new(
            ChannelType::Openai,
            ChannelApiId::ChatCompletions,
            [ChannelApiId::Responses],
        )
        .unwrap();
        proposed.set_generation_api_policy(policy.clone()).unwrap();
        let preview = old.plan_type_switch_to(proposed).unwrap();
        assert_eq!(preview.config.generation_api_policy(), &policy);
        assert_eq!(preview.generation_policy_switch.policy, policy);
        assert!(preview.generation_policy_switch.issues.is_empty());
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

pub fn validate_deployment_root(value: &str) -> Result<(), ChannelConfigError> {
    validate_channel_api_root(value)?;
    let url = Url::parse(value).map_err(|_| ChannelConfigError::InvalidBaseUrl)?;
    if url
        .path_segments()
        .and_then(|segments| segments.filter(|segment| !segment.is_empty()).next_back())
        .is_some_and(|segment| {
            segment.eq_ignore_ascii_case("v1") || segment.eq_ignore_ascii_case("v1beta")
        })
    {
        return Err(ChannelConfigError::InvalidDeploymentRoot);
    }
    Ok(())
}
