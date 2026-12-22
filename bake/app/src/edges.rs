use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};

#[derive(Default)]
pub struct Edges {
    generation: AtomicU64,
    bits: AtomicU8,
}

impl Edges {
    pub fn reset(&self, generation: u64) {
        self.bits.store(0, Ordering::Relaxed);
        self.generation.store(generation, Ordering::Relaxed);
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn set(&self, bits: u8) {
        self.bits.store(bits, Ordering::Relaxed);
    }

    #[cfg(target_os = "macos")]
    pub fn get(&self) -> u8 {
        self.bits.load(Ordering::Relaxed)
    }
}
