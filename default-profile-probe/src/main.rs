//! Lightweight cross-crate probe compiled under Cargo's default release
//! profile (`lto = false`, `codegen-units = 16`, `[profile.release-nolto]`).
//!
//! `bench-hashes` itself builds with `lto = "fat"`, which lets LLVM inline
//! across crate boundaries even when a public entry point in `blake3-servil`
//! lacks `#[inline]`. Real callers on Cargo's default release profile do not
//! have fat LTO; this probe measures `convenience::hash`, `throughput::hash_blocks`,
//! and `TreeHasher::new(Mode::Plain).hash` at 32 B and 64 B under default
//! release settings so cross-crate inlining regressions surface immediately.

use blake3_servil::Mode;
use blake3_servil::convenience;
use blake3_servil::throughput::{self, Block, TreeHasher};
use std::hint::black_box;

const WARM_ITERS: usize = 5_000;
const MEASURE_ITERS: usize = 100_000;

fn make_block(len: usize) -> Block {
    let mut bytes = [0u8; 64];
    for (i, b) in bytes.iter_mut().take(len).enumerate() {
        *b = (i as u8).wrapping_mul(37).wrapping_add(13);
    }
    Block(bytes)
}

fn verify_digests(len: usize) {
    let block = make_block(len);
    let slice = &block.0[..len];
    let want = convenience::hash(slice);
    let got_tp = throughput::hash_blocks(Mode::Plain, std::slice::from_ref(&block), len);
    let got_tree = TreeHasher::new(Mode::Plain).hash(slice);
    assert_eq!(
        got_tp, want,
        "throughput::hash_blocks({len} B) matches convenience::hash"
    );
    assert_eq!(
        got_tree, want,
        "TreeHasher::hash({len} B) matches convenience::hash"
    );
}

fn measure_one(mut f: impl FnMut() -> [u8; 32]) -> (u64, u64) {
    let mut acc = 0u8;
    for _ in 0..WARM_ITERS {
        acc ^= black_box(f())[0];
    }
    black_box(acc);
    let c0 = clocks::Counts::read();
    let t0 = clocks::now();
    for _ in 0..MEASURE_ITERS {
        acc ^= black_box(f())[0];
    }
    let ns = clocks::since_ns(t0);
    let cyc = match (c0, clocks::Counts::read()) {
        (Some(a), Some(b)) => {
            let d = b.since(a);
            d.p.cycles + d.e.cycles
        }
        _ => 0,
    };
    black_box(acc);
    let iters = MEASURE_ITERS as u128;
    let ns_per_1000 = ((u128::from(ns) * 1000) / iters) as u64;
    let cyc_per_1000 = ((u128::from(cyc) * 1000) / iters) as u64;
    (ns_per_1000, cyc_per_1000)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--check") {
        assert!(args.len() == 1, "usage: default-profile-probe [--check]");
        return;
    }
    assert!(args.is_empty(), "usage: default-profile-probe [--check]");

    blake3_servil::initialize();
    for len in [32usize, 64] {
        verify_digests(len);
        let block = make_block(len);
        let slice = &block.0[..len];
        let (c_ns, c_cyc) = measure_one(|| *convenience::hash(black_box(slice)).as_bytes());
        let (t_ns, t_cyc) = measure_one(|| {
            *throughput::hash_blocks(Mode::Plain, black_box(std::slice::from_ref(&block)), len)
                .as_bytes()
        });
        let (h_ns, h_cyc) = measure_one(|| {
            *TreeHasher::new(Mode::Plain)
                .hash(black_box(slice))
                .as_bytes()
        });
        println!("convenience\t{len} B\t{c_ns}\t{c_cyc}");
        println!("throughput\t{len} B\t{t_ns}\t{t_cyc}");
        println!("tree_hasher\t{len} B\t{h_ns}\t{h_cyc}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_digests_match_across_apis() {
        blake3_servil::initialize();
        verify_digests(32);
        verify_digests(64);
    }
}
