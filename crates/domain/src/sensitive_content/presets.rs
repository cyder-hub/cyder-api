//! Known-format patterns adapted from Gitleaks, MIT, at
//! b58d3f102cf3a2c84cb7f923d05c25c9b1aed84b. See GITLEAKS-LICENSE.
//! ASCII credential classes replace Unicode shorthand; PEM labels are paired.
//! No entropy, credential validation, or caller-supplied regex is used.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub const CATALOG_VERSION: u32 = 1;
pub const DEFAULT_SUFFIX: &str = "_END";
pub const EXACT_DEFAULT_PREFIX: &str = "TEXT_HIDDEN_BY_CYDER_";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetId {
    PrivateKey,
    OpenaiApiKey,
    AnthropicApiKey,
    GoogleApiKey,
    GithubToken,
    GitlabToken,
    AwsAccessKeyId,
}

impl PresetId {
    pub const ALL: [Self; 7] = [
        Self::PrivateKey,
        Self::OpenaiApiKey,
        Self::AnthropicApiKey,
        Self::GoogleApiKey,
        Self::GithubToken,
        Self::GitlabToken,
        Self::AwsAccessKeyId,
    ];

    pub fn descriptor(self) -> &'static PresetDescriptor {
        &CATALOG[self as usize]
    }

    pub fn patterns(self) -> &'static [Regex] {
        &PATTERNS[self as usize]
    }
}

#[derive(Debug, Serialize)]
pub struct PresetDescriptor {
    pub rule_id: PresetId,
    pub description: &'static str,
    pub format: &'static str,
    pub default_prefix: &'static str,
    pub default_suffix: &'static str,
    pub example: &'static str,
}

pub fn preset_catalog() -> &'static [PresetDescriptor; 7] {
    &CATALOG
}

static CATALOG: [PresetDescriptor; 7] = [
    PresetDescriptor {
        rule_id: PresetId::PrivateKey,
        description: "Private key blocks",
        format: "PEM RSA/EC/DSA/PRIVATE KEY/ENCRYPTED PRIVATE KEY, OpenSSH, PGP PRIVATE KEY BLOCK",
        default_prefix: "PRIVATE_KEY_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "-----BEGIN PRIVATE KEY-----\nsynthetic example\n-----END PRIVATE KEY-----",
    },
    PresetDescriptor {
        rule_id: PresetId::OpenaiApiKey,
        description: "OpenAI API keys",
        format: "sk- traditional, proj, svcacct, admin",
        default_prefix: "OPENAI_API_KEY_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "sk-aaaaaaaaaaaaaaaaaaaaT3BlbkFJbbbbbbbbbbbbbbbbbbbb",
    },
    PresetDescriptor {
        rule_id: PresetId::AnthropicApiKey,
        description: "Anthropic API keys",
        format: "sk-ant-api03 with 93 ASCII credential characters and AA",
        default_prefix: "ANTHROPIC_API_KEY_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "sk-ant-api03-<93 ASCII credential characters>AA",
    },
    PresetDescriptor {
        rule_id: PresetId::GoogleApiKey,
        description: "Google API keys",
        format: "AIza with 35 ASCII credential characters",
        default_prefix: "GOOGLE_API_KEY_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "AIza<35 ASCII credential characters>",
    },
    PresetDescriptor {
        rule_id: PresetId::GithubToken,
        description: "GitHub tokens",
        format: "ghp_ with 36 alphanumeric characters; github_pat_ with 82 ASCII word characters",
        default_prefix: "GITHUB_TOKEN_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    },
    PresetDescriptor {
        rule_id: PresetId::GitlabToken,
        description: "GitLab tokens",
        format: "glpat- with 20 ASCII word/hyphen characters",
        default_prefix: "GITLAB_TOKEN_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "glpat-aaaaaaaaaaaaaaaaaaaa",
    },
    PresetDescriptor {
        rule_id: PresetId::AwsAccessKeyId,
        description: "AWS access key IDs",
        format: "A3T plus one uppercase/alphanumeric character, AKIA, ASIA, ABIA, ACCA; 16 characters from A-Z2-7; excludes Secret Access Key",
        default_prefix: "AWS_ACCESS_KEY_ID_HIDDEN_BY_CYDER_",
        default_suffix: DEFAULT_SUFFIX,
        example: "AKIAAAAAAAAAAAAAAAAA",
    },
];

static PATTERNS: LazyLock<Vec<Vec<Regex>>> = LazyLock::new(|| {
    let private = [
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "DSA PRIVATE KEY",
        "PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
        "PGP PRIVATE KEY BLOCK",
    ]
    .into_iter()
    .map(|label| {
        Regex::new(&format!(
            r"(?s)(-----BEGIN {label}-----(?:[^-]|-{{1,4}}[^-])*?-----END {label}-----)"
        ))
        .expect("static paired private-key pattern")
    })
    .collect();
    let token_patterns = [
        vec![
            r#"(?-u:\b)(sk-(?:proj|svcacct|admin)-(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})T3BlbkFJ(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})(?-u:\b)|sk-[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20})(?:[\x60'"\s;]|\\[nr]|$)"#,
        ],
        vec![r#"(?-u:\b)(sk-ant-api03-[A-Za-z0-9_-]{93}AA)(?:[\x60'"\s;]|\\[nr]|$)"#],
        vec![r#"(?-u:\b)(AIza[A-Za-z0-9_-]{35})(?:[\x60'"\s;]|\\[nr]|$)"#],
        vec![r"(ghp_[0-9A-Za-z]{36})", r"(github_pat_[A-Za-z0-9_]{82})"],
        vec![r"(glpat-[A-Za-z0-9_-]{20})"],
        vec![r"(?-u:\b)((?:A3T[A-Z0-9]|AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16})(?-u:\b)"],
    ];
    std::iter::once(private)
        .chain(token_patterns.into_iter().map(|patterns| {
            patterns
                .into_iter()
                .map(|pattern| Regex::new(pattern).expect("static credential pattern"))
                .collect()
        }))
        .collect()
});
