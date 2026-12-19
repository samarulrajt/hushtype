#![allow(dead_code, unused_imports)]
//! Prints whether the default output is playing, every 0.5 s for N seconds.
#[path = "../src/sysaudio.rs"]
mod sysaudio;
fn main() {
    let n: u32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(6);
    for i in 0..n * 2 {
        println!("{:4.1}s active={:?}", i as f32 / 2.0, sysaudio::output_active());
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
