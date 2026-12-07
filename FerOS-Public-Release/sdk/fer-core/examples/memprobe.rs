use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
struct Count;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { let n = LIVE.fetch_add(l.size(), Relaxed) + l.size(); PEAK.fetch_max(n, Relaxed); System.alloc(l) }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { LIVE.fetch_sub(l.size(), Relaxed); System.dealloc(p, l) }
}
#[global_allocator] static A: Count = Count;
fn main() {
    let base = LIVE.load(Relaxed);
    let f = fer_core::gfx::Fonts::new();
    println!("Fonts::new: vivo {} KiB, pico {} KiB", (LIVE.load(Relaxed) - base) / 1024, PEAK.load(Relaxed) / 1024);
    drop(f);
    let mut s = fer_core::shell::Shell::new(1024, 768);
    println!("Shell::new: vivo {} KiB, pico {} KiB", LIVE.load(Relaxed) / 1024, PEAK.load(Relaxed) / 1024);
    s.set_unix_time(1_793_795_415);
    s.render();
    println!("apos 1o quadro: vivo {} KiB, pico {} KiB", LIVE.load(Relaxed) / 1024, PEAK.load(Relaxed) / 1024);
}
