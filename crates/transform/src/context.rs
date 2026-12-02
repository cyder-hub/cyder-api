use std::sync::Arc;

use cyder_domain::id::IdGenerator;

/// Shared process services required by protocol transformation.
///
/// The application composition root must construct this value with its
/// process-owned ID generator. Transformation code must not create a fallback
/// or process-global generator.
#[derive(Clone)]
pub struct TransformContext {
    id_generator: Arc<IdGenerator>,
}

impl TransformContext {
    pub fn new(id_generator: Arc<IdGenerator>) -> Self {
        Self { id_generator }
    }

    pub fn shares_id_generator(&self, other: &Arc<IdGenerator>) -> bool {
        Arc::ptr_eq(&self.id_generator, other)
    }

    pub fn generate_id(&self) -> i64 {
        self.id_generator.generate_id()
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, thread};

    use super::*;

    #[test]
    fn context_uses_the_explicitly_injected_generator() {
        let generator = Arc::new(IdGenerator::new(17));
        let context = TransformContext::new(Arc::clone(&generator));

        assert!(context.shares_id_generator(&generator));
        assert_ne!(context.generate_id(), context.generate_id());
    }

    #[test]
    fn cloned_context_is_unique_under_concurrency() {
        let generator = Arc::new(IdGenerator::new(17));
        let context = TransformContext::new(Arc::clone(&generator));
        let workers = (0..8)
            .map(|_| {
                let context = context.clone();
                thread::spawn(move || (0..256).map(|_| context.generate_id()).collect::<Vec<_>>())
            })
            .collect::<Vec<_>>();

        let ids = workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("transform ID worker should not panic"))
            .collect::<Vec<_>>();
        let unique = ids.iter().copied().collect::<HashSet<_>>();

        assert_eq!(ids.len(), 2_048);
        assert_eq!(unique.len(), ids.len());
        assert!(context.shares_id_generator(&generator));
    }
}
