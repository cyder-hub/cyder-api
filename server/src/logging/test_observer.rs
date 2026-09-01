use std::sync::{Arc, Mutex};

use super::StructuredEventLevel;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObservedStructuredEvent {
    pub(crate) level: StructuredEventLevel,
    pub(crate) event: String,
    pub(crate) fields: Vec<(String, String)>,
}

impl ObservedStructuredEvent {
    pub(crate) fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find_map(|(candidate, value)| (candidate == key).then_some(value.as_str()))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TestEventObserver {
    events: Arc<Mutex<Vec<ObservedStructuredEvent>>>,
}

impl TestEventObserver {
    pub(crate) fn observe(
        &self,
        level: StructuredEventLevel,
        event: &str,
        fields: &[(String, String)],
    ) {
        self.events
            .lock()
            .expect("structured event observer lock")
            .push(ObservedStructuredEvent {
                level,
                event: event.to_string(),
                fields: fields
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            });
    }

    pub(crate) fn events(&self) -> Vec<ObservedStructuredEvent> {
        self.events
            .lock()
            .expect("structured event observer lock")
            .clone()
    }

    pub(crate) fn events_for(&self, event: &str) -> Vec<ObservedStructuredEvent> {
        self.events()
            .into_iter()
            .filter(|observed| observed.event == event)
            .collect()
    }
}
