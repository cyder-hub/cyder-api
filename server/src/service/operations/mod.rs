//! Gateway operations composition. Configuration is separate from evaluation,
//! outbox commands and supervised network delivery added by subsequent tasks.
pub(crate) mod control;
pub(crate) mod delivery;
pub(crate) mod evaluation;
pub(crate) mod events;
pub(crate) mod management;
pub(crate) mod message;
pub(crate) mod retention;
pub(crate) mod settings;
pub(crate) mod smtp;
pub(crate) mod webhook;

pub(crate) use delivery::OperationsDeliveryService;
pub(crate) use evaluation::OperationsEvaluationService;
pub(crate) use events::OperationsEventsService;
pub(crate) use settings::OperationsSettingsService;
pub(crate) use smtp::SmtpTransport;
pub(crate) use webhook::WebhookTransport;

#[cfg(test)]
mod tests;
