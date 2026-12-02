//! Fixed product budgets; callers also enforce their existing transport limits.

pub const MAX_EXACT_RULES: usize = 100;
pub const MAX_EXACT_TEXT_BYTES: usize = 256;
pub const MAX_TARGET_BYTES: usize = 256;
pub const MAX_AFFIX_BYTES: usize = 128;
pub const MAX_CANDIDATES: usize = 65_536;
pub const MAX_MAPPINGS: usize = 4_096;
pub const MAX_MAPPING_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 64;
pub const MAX_STREAM_UNITS: usize = 1_024;
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 1024 * 1024;
pub const MAX_CACHED_USERS: usize = 256;
pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_CPU_JOBS: usize = 4;
pub const MAX_PREVIEW_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_PREVIEW_OUTPUT_BYTES: usize = 1024 * 1024;
pub const POLICY_HTTP_BODY_BYTES: usize = 1024 * 1024;
pub const PREVIEW_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_SUMMARY_BYTES: usize = 64 * 1024;
pub const MAX_SUMMARY_RULES: usize = MAX_EXACT_RULES + 7;
