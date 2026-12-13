//! Fast-mode RandomX for mining: one 2 GiB dataset, built on all cores and shared by every miner thread.
//! The safe `randomx-rs` wrapper can only build a dataset on one thread, so this module calls the same
//! linked RandomX library directly. Blocks found here are verified in light mode before acceptance,
//! so a fault in this module can only waste work. It never affects consensus.
use randomx_rs::RandomXFlag;
use rime_core::hash::H48;
use std::ffi::{c_uint, c_ulong, c_void};
use std::sync::{Arc, Mutex};
use std::thread;

#[repr(C)]
struct RxCache([u8; 0]);
#[repr(C)]
struct RxDataset([u8; 0]);
#[repr(C)]
struct RxVm([u8; 0]);

unsafe extern "C" {
    fn randomx_alloc_cache(flags: c_uint) -> *mut RxCache;
    fn randomx_init_cache(cache: *mut RxCache, key: *const c_void, key_size: usize);
    fn randomx_release_cache(cache: *mut RxCache);
    fn randomx_alloc_dataset(flags: c_uint) -> *mut RxDataset;
    fn randomx_dataset_item_count() -> c_ulong;
    fn randomx_init_dataset(dataset: *mut RxDataset, cache: *mut RxCache, start: c_ulong, count: c_ulong);
    fn randomx_release_dataset(dataset: *mut RxDataset);
    fn randomx_create_vm(flags: c_uint, cache: *mut RxCache, dataset: *mut RxDataset) -> *mut RxVm;
    fn randomx_destroy_vm(vm: *mut RxVm);
    fn randomx_calculate_hash(vm: *mut RxVm, input: *const c_void, size: usize, output: *mut c_void);
}

fn flags() -> c_uint {
    RandomXFlag::get_recommended_flags().bits()
}

/// A fully initialized dataset.
struct Dataset(*mut RxDataset);

// SAFETY: the dataset is written only inside `Dataset::build`, before it is shared.
// Afterwards RandomX only reads it, and the library documents sharing one dataset across VMs on many threads.
unsafe impl Send for Dataset {}
unsafe impl Sync for Dataset {}

impl Dataset {
    fn build(key: &H48) -> Option<Dataset> {
        // SAFETY: every pointer is checked for null before use and released exactly once. Each thread
        // initializes a disjoint item range, and all ranges together cover every item before the dataset is returned.
        unsafe {
            let cache = randomx_alloc_cache(flags());
            if cache.is_null() {
                return None;
            }
            randomx_init_cache(cache, key.as_ptr().cast(), key.len());
            let ds = randomx_alloc_dataset(flags());
            if !ds.is_null() {
                let items = randomx_dataset_item_count();
                let n = thread::available_parallelism().map_or(1, |n| n.get()) as c_ulong;
                let (c, d) = (cache as usize, ds as usize); // Raw pointers are not `Send`.
                thread::scope(|s| {
                    for t in 0..n {
                        let (start, end) = (items * t / n, items * (t + 1) / n);
                        s.spawn(move || randomx_init_dataset(d as *mut RxDataset, c as *mut RxCache, start, end - start));
                    }
                });
            }
            randomx_release_cache(cache);
            (!ds.is_null()).then_some(Dataset(ds))
        }
    }
}

impl Drop for Dataset {
    fn drop(&mut self) {
        // SAFETY: every VM holds an `Arc` to this dataset, so none is left using it.
        unsafe { randomx_release_dataset(self.0) }
    }
}

/// A fast-mode VM. The second field keeps its dataset alive.
pub struct Vm(*mut RxVm, #[allow(dead_code)] Arc<Dataset>);

impl Vm {
    fn new(ds: &Arc<Dataset>) -> Option<Vm> {
        // SAFETY: the dataset is initialized and outlives the VM through the `Arc`.
        let vm = unsafe { randomx_create_vm(flags() | RandomXFlag::FLAG_FULL_MEM.bits(), std::ptr::null_mut(), ds.0) };
        (!vm.is_null()).then(|| Vm(vm, ds.clone()))
    }

    pub fn hash(&self, input: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        // SAFETY: the VM is valid, used by one thread at a time (`Vm` is not `Sync`), and `out` holds 32 bytes.
        unsafe { randomx_calculate_hash(self.0, input.as_ptr().cast(), input.len(), out.as_mut_ptr().cast()) };
        out
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // SAFETY: created by `randomx_create_vm` and destroyed once.
        unsafe { randomx_destroy_vm(self.0) }
    }
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Building(H48),
    Ready(H48, Arc<Dataset>),
}

/// Builds the dataset for the current key in the background and hands VMs to miner threads.
#[derive(Default, Clone)]
pub struct Datasets(Arc<Mutex<State>>);

impl Datasets {
    /// Returns a fast VM for `key` if its dataset is ready, and otherwise starts building it.
    pub fn vm(&self, key: &H48) -> Option<Vm> {
        let mut s = self.0.lock().expect("dataset lock");
        match &*s {
            State::Ready(k, d) if k == key => return Vm::new(d),
            State::Building(k) if k == key => return None,
            _ => {}
        }
        *s = State::Building(*key); // Drops the old dataset unless a VM still uses it.
        let (me, key) = (self.clone(), *key);
        thread::spawn(move || {
            let t = std::time::Instant::now();
            let built = Dataset::build(&key);
            let mut s = me.0.lock().expect("dataset lock");
            if matches!(&*s, State::Building(k) if *k == key) {
                *s = match built {
                    Some(d) => {
                        println!("fast mining ready (dataset built in {:.0} s)", t.elapsed().as_secs_f64());
                        State::Ready(key, Arc::new(d))
                    }
                    None => {
                        eprintln!("fast mining unavailable (not enough memory?), staying in light mode");
                        State::Idle
                    }
                };
            }
        });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fast path must produce the same hashes as the consensus light path.
    #[test]
    #[ignore = "allocates 2 GiB; run with --ignored"]
    fn fast_matches_light() {
        let key = [7u8; 48];
        let vm = Vm::new(&Arc::new(Dataset::build(&key).expect("dataset"))).expect("vm");
        let mut light = rime_chain::pow::Pow::default();
        for i in 0..4u8 {
            let header = [i; 268];
            assert_eq!(vm.hash(&header), light.hash(&key, &header).unwrap());
        }
    }
}
