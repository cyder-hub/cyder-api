//! Conservative expansion bounds derived from the existing source contract.
//! These count rows, not SQL calls or bytes; historical text is measured at
//! runtime and must not be rejected using an invented label byte limit.

use cyder_domain::usage::v2::{MAX_QUANTITIES_PER_COMPONENT, MAX_USAGE_COMPONENTS};

/// Two bucket widths; REQUEST total/physical/Logical plus at most eight
/// selectors per component, each with total/physical/Logical contributions.
pub const MAX_OPERATIONS_PREPARED_ROWS: usize = 2 * (3 + 24 * MAX_USAGE_COMPONENTS);

/// Compact REQUEST totals plus COMPONENT selector totals and physical groups.
/// The empty selector is shared; each component adds at most seven selectors
/// and participates in at most eight selector/group pairs.
pub const MAX_OPERATIONS_STORAGE_ROWS: usize =
    2 + 2 * (1 + 7 * MAX_USAGE_COMPONENTS + 8 * MAX_USAGE_COMPONENTS);

/// Each compact key has one key/request/usage row and at most C*Q quantity
/// rows. VALUATION and COST each have one coverage plus at most C currency
/// rows, counted twice to include withdrawal and replacement. REQUEST alone
/// adds two wallet rows per width per withdrawal/replacement. Three quality
/// metrics each add one summary and at most one histogram bucket per width.
pub const MAX_OPERATIONS_METRIC_ROWS: usize = MAX_OPERATIONS_STORAGE_ROWS
    * (3 + MAX_USAGE_COMPONENTS * MAX_QUANTITIES_PER_COMPONENT + 4 * (1 + MAX_USAGE_COMPONENTS))
    + 8
    + 12;

/// Existing minute/day REQUEST scopes: global plus Provider/model per leaf.
/// USAGE and each of four MONEY kinds: at most three scopes per component.
/// Also six personal deltas, two lifetime deltas, six markers and money state.
pub const MAX_LEGACY_AND_PERSONAL_ROWS: usize =
    2 * (1 + 2 * MAX_USAGE_COMPONENTS) + 2 * 3 * MAX_USAGE_COMPONENTS * 5 + 6 + 2 + 6 + 1;

/// Includes the temporary prepared contributions as well as expanded writes.
/// This is a safe upper bound, not a claim that every bound is jointly tight.
pub const MAX_SINGLE_REQUEST_EXPANDED_ROWS: usize =
    MAX_OPERATIONS_PREPARED_ROWS + MAX_OPERATIONS_METRIC_ROWS + MAX_LEGACY_AND_PERSONAL_ROWS;

pub const MAX_BATCH_EXPANDED_ROWS: usize = if MAX_SINGLE_REQUEST_EXPANDED_ROWS > 4096 {
    MAX_SINGLE_REQUEST_EXPANDED_ROWS
} else {
    4096
};
