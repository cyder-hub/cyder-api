use std::sync::{Arc, OnceLock};

use cyder_domain::id::IdGenerator;

static PROCESS_ID_GENERATOR: OnceLock<Arc<IdGenerator>> = OnceLock::new();

pub fn install_process_id_generator(generator: Arc<IdGenerator>) -> Result<(), Arc<IdGenerator>> {
    PROCESS_ID_GENERATOR.set(generator)
}

pub(crate) fn process_id_generator() -> &'static Arc<IdGenerator> {
    #[cfg(not(test))]
    {
        PROCESS_ID_GENERATOR
            .get()
            .expect("the composition root must install the process ID generator")
    }
    #[cfg(test)]
    {
        PROCESS_ID_GENERATOR.get_or_init(|| Arc::new(IdGenerator::new(0)))
    }
}

pub(crate) fn generate_id() -> i64 {
    process_id_generator().generate_id()
}
