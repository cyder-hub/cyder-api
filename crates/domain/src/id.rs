use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const ID_START_TIMESTAMP: u64 = 1_716_257_820_000;
const ID_WORKER_BIT: u32 = 5;
const ID_SEQUENCE_BIT: u32 = 6;
const ID_MAX_SEQUENCE: u64 = 1_u64 << ID_SEQUENCE_BIT;
pub const ID_MAX_WORKER_ID: u64 = (1_u64 << ID_WORKER_BIT) - 1;
const ID_WORKER_LEFT: u32 = ID_SEQUENCE_BIT;
const ID_TIMESTAMP_LEFT: u32 = ID_WORKER_LEFT + ID_WORKER_BIT;
const ID_SEQUENCE_MASK: u64 = ID_MAX_SEQUENCE - 1;

pub struct IdGenerator {
    worker_id: u64,
    sequence: Mutex<u64>,
    last_timestamp: Mutex<u64>,
}

impl IdGenerator {
    pub fn new(worker_id: u64) -> Self {
        assert!(
            worker_id <= ID_MAX_WORKER_ID,
            "id worker_id must be in 0..={ID_MAX_WORKER_ID}"
        );
        Self {
            worker_id,
            sequence: Mutex::new(0),
            last_timestamp: Mutex::new(0),
        }
    }

    pub fn generate_id(&self) -> i64 {
        let mut sequence = self.sequence.lock().unwrap();
        let mut last_timestamp = self.last_timestamp.lock().unwrap();
        self.generate_id_locked(
            Self::current_timestamp(),
            Self::wait_next_millis,
            &mut sequence,
            &mut last_timestamp,
        )
    }

    #[cfg(test)]
    fn generate_id_with_timestamp(
        &self,
        timestamp: u64,
        wait_next_millis: impl FnOnce(u64) -> u64,
    ) -> i64 {
        let mut sequence = self.sequence.lock().unwrap();
        let mut last_timestamp = self.last_timestamp.lock().unwrap();
        self.generate_id_locked(
            timestamp,
            wait_next_millis,
            &mut sequence,
            &mut last_timestamp,
        )
    }

    fn generate_id_locked(
        &self,
        mut timestamp: u64,
        wait_next_millis: impl FnOnce(u64) -> u64,
        sequence: &mut u64,
        last_timestamp: &mut u64,
    ) -> i64 {
        if timestamp < *last_timestamp {
            panic!("system clock moved backwards while generating an id");
        }

        if timestamp == *last_timestamp {
            if *sequence == ID_SEQUENCE_MASK {
                timestamp = wait_next_millis(*last_timestamp);
                *sequence = 0;
            } else {
                *sequence += 1;
            }
        } else {
            *sequence = 0;
        }

        *last_timestamp = timestamp;
        (timestamp << ID_TIMESTAMP_LEFT | self.worker_id << ID_WORKER_LEFT | *sequence) as i64
    }

    fn current_timestamp() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            - ID_START_TIMESTAMP
    }

    fn wait_next_millis(last_timestamp: u64) -> u64 {
        let mut timestamp = Self::current_timestamp();
        while timestamp <= last_timestamp {
            timestamp = Self::current_timestamp();
        }
        timestamp
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc, thread};

    use super::{
        ID_MAX_SEQUENCE, ID_MAX_WORKER_ID, ID_SEQUENCE_MASK, ID_TIMESTAMP_LEFT, ID_WORKER_LEFT,
        IdGenerator,
    };

    fn timestamp_part(id: i64) -> u64 {
        (id as u64) >> ID_TIMESTAMP_LEFT
    }

    fn worker_part(id: i64) -> u64 {
        ((id as u64) >> ID_WORKER_LEFT) & ID_MAX_WORKER_ID
    }

    fn sequence_part(id: i64) -> u64 {
        (id as u64) & ID_SEQUENCE_MASK
    }

    #[test]
    fn id_generator_preserves_time_worker_sequence_layout() {
        let generator = IdGenerator::new(7);
        let id =
            generator.generate_id_with_timestamp(42, |_| unreachable!("first id should not wait"));

        assert_eq!(timestamp_part(id), 42);
        assert_eq!(worker_part(id), 7);
        assert_eq!(sequence_part(id), 0);
    }

    #[test]
    fn id_generator_uses_all_sequence_values_before_waiting() {
        let generator = IdGenerator::new(1);
        let timestamp = 100;

        for expected_sequence in 0..ID_MAX_SEQUENCE {
            let id = generator.generate_id_with_timestamp(timestamp, |_| {
                unreachable!("sequence {expected_sequence} should fit in the current millisecond")
            });
            assert_eq!(timestamp_part(id), timestamp);
            assert_eq!(sequence_part(id), expected_sequence);
        }

        let rollover = generator.generate_id_with_timestamp(timestamp, |last_timestamp| {
            assert_eq!(last_timestamp, timestamp);
            last_timestamp + 1
        });

        assert_eq!(timestamp_part(rollover), timestamp + 1);
        assert_eq!(sequence_part(rollover), 0);
    }

    #[test]
    fn id_generator_rejects_out_of_range_worker_id() {
        let result = std::panic::catch_unwind(|| IdGenerator::new(ID_MAX_WORKER_ID + 1));
        assert!(result.is_err());
    }

    #[test]
    fn shared_generator_is_unique_under_concurrency() {
        let generator = Arc::new(IdGenerator::new(9));
        let workers = (0..8)
            .map(|_| {
                let generator = Arc::clone(&generator);
                thread::spawn(move || {
                    (0..1_000)
                        .map(|_| generator.generate_id())
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();

        let ids = workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("ID worker should not panic"))
            .collect::<Vec<_>>();
        let unique = ids.iter().copied().collect::<HashSet<_>>();

        assert_eq!(ids.len(), 8_000);
        assert_eq!(unique.len(), ids.len());
        assert!(ids.into_iter().all(|id| worker_part(id) == 9));
    }
}
