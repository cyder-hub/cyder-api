//! Bench-only allocator accounting; shared by the two development executables.
use serde_json::{Value, json};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

pub struct TrackingAllocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
fn allocated(bytes: usize) {
    ALLOCS.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(bytes, Ordering::Relaxed);
    let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(live, Ordering::Relaxed);
}
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            allocated(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            allocated(layout.size());
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, size) };
        if !new.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            allocated(size);
        }
        new
    }
}
pub fn measure(name: &str, input_bytes: usize, mut operation: impl FnMut()) -> Value {
    for _ in 0..2 {
        operation();
    }
    let samples = 9;
    let mut durations = Vec::with_capacity(samples);
    let mut allocations = 0;
    let mut allocated_bytes = 0;
    let mut peak = 0;
    for _ in 0..samples {
        let baseline = LIVE.load(Ordering::Relaxed);
        let count = ALLOCS.load(Ordering::Relaxed);
        let bytes = BYTES.load(Ordering::Relaxed);
        PEAK.store(baseline, Ordering::Relaxed);
        let start = Instant::now();
        operation();
        let elapsed = start.elapsed().as_nanos() as u64;
        // Warm static regexes before accounting; every request-local allocation
        // must have returned after its result/stream/map were dropped.
        assert_eq!(
            LIVE.load(Ordering::Relaxed),
            baseline,
            "{name}: retained request heap"
        );
        allocations += ALLOCS.load(Ordering::Relaxed) - count;
        allocated_bytes += BYTES.load(Ordering::Relaxed) - bytes;
        peak = peak.max(PEAK.load(Ordering::Relaxed).saturating_sub(baseline));
        durations.push(elapsed);
    }
    durations.sort_unstable();
    let p50 = durations[samples / 2];
    let p95 = durations[samples - 1];
    json!({"case":name,"input_bytes":input_bytes,"samples":samples,"p50_ns":p50,"p95_ns":p95,
        "throughput_mib_s":input_bytes as f64 / 1_048_576.0 / (p50 as f64 / 1e9),
        "allocations_per_request":allocations as f64/samples as f64,
        "allocated_bytes_per_request":allocated_bytes as f64/samples as f64,"peak_request_heap_bytes":peak,
        "retained_request_heap_bytes":0})
}
pub fn environment() -> Value {
    let rust = std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .unwrap();
    let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    json!({"cpu":cpu.lines().find_map(|line|line.strip_prefix("model name\t: ")).unwrap_or("unknown"),
        "parallelism":std::thread::available_parallelism().map(|n|n.get()).unwrap_or(1),
        "cpu_quota":std::fs::read_to_string("/sys/fs/cgroup/cpu.max").unwrap_or_default().trim(),
        "os":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "rust":String::from_utf8_lossy(&rust.stdout).trim(),"profile":"Cargo bench, opt-level=3; warmed policy; serial samples",
        "allocation_measure":"System allocator requested bytes, including realloc; peak live request bytes; excludes prebuilt input/policy; not RSS"})
}
