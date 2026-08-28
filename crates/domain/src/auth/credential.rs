/// The single manager identity persisted and encoded by the gateway.
pub const MANAGER_ID: i64 = 0;
pub const MANAGER_SUBJECT: &str = "admin";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedManagerTotpState {
    Disabled,
    Enabled,
}
