//! Output-rate intervals from retained primary Token quantities.
use crate::enums::ActualResponseMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputSpeed {
    pub tokens: u64,
    pub interval_ms: u64,
    pub approximate: bool,
}

/// Individual failed/cancelled calls may use their valid saved output count.
pub fn output_speed(
    mode: ActualResponseMode,
    output: Option<u64>,
    total_ms: u64,
    sent_ms: Option<u64>,
    first_token_ms: Option<u64>,
) -> Option<OutputSpeed> {
    let (n, s) = (output?, sent_ms?);
    if n == 0
        || s >= total_ms
        || first_token_ms.is_some_and(|t| t < s || t > total_ms)
        || mode == ActualResponseMode::NotFormed
        || mode == ActualResponseMode::NonStreaming && first_token_ms.is_some()
    {
        return None;
    }
    if mode == ActualResponseMode::Streaming
        && n > 1
        && let Some(t) = first_token_ms.filter(|t| *t < total_ms)
    {
        return Some(OutputSpeed {
            tokens: n - 1,
            interval_ms: total_ms - t,
            approximate: false,
        });
    }
    Some(OutputSpeed {
        tokens: n,
        interval_ms: total_ms - s,
        approximate: true,
    })
}
