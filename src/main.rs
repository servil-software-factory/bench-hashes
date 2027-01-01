mod prior;
mod regress;
mod samples;
use regress::*;
use samples::*;
mod incremental;
mod pipeline;
mod receive;

use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::io::{IsTerminal, Write as _};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_arch = "wasm32")]
compile_error!("bench-hashes currently supports native targets only");

/*
 * Every (contender, size) cell collects complete cycles of contender
 * orders, with samples of about TARGET_SAMPLE_NS each. The two
 * knobs trade off differently:
 *
 * - Fewer rounds thin the evidence behind each median and its speeds: a
 *   second speed held by a few samples goes unseen.
 * - Shorter samples keep the sample count. Any disturbance (an interrupt, a
 *   clock step) is a larger share of a short sample, so it shows as a slow
 *   sample rather than averaging away inside one.
 *
 * So the runtime budget goes to rounds first. 1 ms is long enough that the
 * clock's own resolution (tens of nanoseconds) is under 0.01% of a sample.
 *
 * Sampled visits cycle through the participating contenders' orders and
 * rotate the point that starts a round. Default sample counts are complete
 * Williams cycles. Explicit --rounds samples every round; a multiple of
 * each measured use case's order count balances those orders too.
 */
const FULL_ROUNDS: usize = 96;
/// A quick run (`--quick`): seconds, not minutes, for a first look while
/// developing; a full run, the default, confirms. Its axes stop below
/// QUICK_BYTES and QUICK_MESSAGES.
const QUICK_ROUNDS: usize = 24;
const QUICK_BYTES: usize = 1 << 20;
const QUICK_MESSAGES: usize = 10_000;
const CALIBRATION_PROBE_NS: u128 = 250_000;
/// Measured: 0.5 ms samples ran a full --all in 62 s instead of 80 s but
/// read 1.6% slower across the board (each sample's fixed cost, the duo
/// release and the clock reads, weighs twice as much), so 1 ms stays.
const TARGET_SAMPLE_NS: u128 = 1_000_000;

/*
 * Every cell samples in a share of the rounds, spread over the run at an
 * offset of its own, so drift and other programs' load reach every cell
 * alike: the use case's visits (UseCase::visits).
 * Every participating contender at a point samples the same visits.
 * Thinning long contenders separately aliased their orders and compared
 * different moments.
 *
 * Measured on the VM (September 26, 2026), full default runs old / new /
 * new / old / old / new, cell medians' |log ratio| between runs, solo:
 * - 12 samples instead of 24, doubled while a cell's 95% interval was
 *   wider than 2%: 25 s instead of 47; new against new 1.6%, old against
 *   old 3.5% (median cell). A median varies between runs about as much at
 *   12 samples as at 24 (0.53% against 0.37%; the worst tenth 2.7%
 *   against 2.8%, set by how long a run spends in each state).
 * - Then no doubling: 18.8 s instead of 25; 1.36% against 1.94% (the
 *   worst tenth 7.1% against 5.7%); more cells marked poorly determined.
 *   On the VM the doubling measured the machine's spread of samples, a
 *   tenth to a third of them 10-14% slow, more than a median's
 *   uncertainty, and a 4% threshold saved 1.5 s of the 6.
 */
/*
 * The gap: how long the program does something else before each call of
 * a synchronous use case (FROZEN.md: a program that hashes now and then).
 * Two kinds, each measured (Zooko, September 30, 2026; clocks::Gap):
 * after other work, a fixed other program (about 1 MiB of distinct code),
 * a walk of GAP_WORK_BYTES, then integer work to 1 ms, as on a machine
 * busy with other programs; after idling, a 1 ms sleep, as a server
 * waiting for its next request. Longer than a pool keeps its workers
 * polling (BLAKE3-Servil's, 200 μs), so each call meets them asleep.
 */
const GAP_NS: u64 = 1_000_000;
/// The data the other work reads, per measuring thread: larger than the
/// target Mac's caches, as other programs' data fill them. A complete
/// sweep is required even when it outlasts GAP_NS.
const GAP_WORK_BYTES: usize = 128 * 1024 * 1024;
/*
 * How much call time a synchronous cell's sample sums: one call when it
 * lasts this long or more, else as many calls as fill it, each after its
 * own gap and timed alone, after one untimed call
 * (clocks::measure_after_gaps_prepared; the crate's "Resolution" says why
 * a sum of single readings is exact on average). Each call costs a gap of
 * GAP_NS, so this sets the run time of the small cells.
 */
const GAP_SAMPLE_NS: u128 = 2_000;
/// Calls timed after the gap to size a synchronous cell's sample.
const CALIBRATION_GAPS: u64 = 4;
/*
 * Visits a cell takes in a run, by how the cell calls (each visit one solo
 * sample and, where the use case is measured shared, two shared samples
 * beside it), and by what the run is for. A run that measures speed (the
 * map, the report) and a run inside a check for performance regressions
 * (`regress`, which BLAKE3-Servil's perf_regress drives) spend their time
 * differently, and the two counts sit side by side so that a change to
 * one is made looking at the other (Zooko, October 19, 2026: the two had
 * drifted into one constant, tuned for the wrong one).
 *
 * Tuned from eight pairs of A/A runs on an i7-12700K (identical code,
 * fresh link layouts; the data branch of devonjonte/bench-hashes,
 * 2026-10-19/stat41/aa; bench-hashes-validation/bench-design/
 * tune-samples.py): a cell's spread between runs, by samples taken,
 * against its spread at 24 samples. Cells after a gap keep narrowing to
 * 24 (at 12, 1.29x the spread at 24; at 6, 1.75x); nonstop solo cells stop
 * narrowing at 6 (1.04x); nonstop shared cells at 12 samples (1.29x),
 * which 6 visits give.
 */
struct Visits {
    /// Visits of a cell that calls after a gap (after other work, after a pause).
    gap: usize,
    /// Visits of a cell that calls nonstop.
    nonstop: usize,
}

/// To measure speed: the map and the report, for a reader comparing
/// contenders' levels, who takes them as good to about 10%. Between two
/// runs the cells agree to 1-3% at the median and within 10% at the 90th
/// percentile (i7-12700K, eight contenders, about 4 minutes). More visits
/// buy agreement this reader does not need.
const TO_MEASURE_SPEED: Visits = Visits {
    gap: 12,
    nonstop: 2,
};

/// To check for performance regressions: `regress`'s runs, for a reader
/// who must see a change of a few percent between two builds (tuned for
/// 3%, the margin until November 18, 2026) and be spared false alarms.
/// The cells after a gap, where the noise is, take every sample that still
/// narrows them. On the planted slowdowns kept beside the A/A runs, 24 gap
/// visits caught the rare slow mode 88 times of 138 against 52 at 12,
/// false alarms 0. At 12, `bench-hashes check` (4 pairs) halved a pair's
/// time but caught a hash() plant in 3 of 10 cells after other work and 4
/// of 9 after a pause (October 20; the data branch, 2026-10-20/
/// check-validation).
const TO_CHECK_FOR_REGRESSIONS: Visits = Visits {
    gap: 24,
    nonstop: 2,
};

/*
 * A nonstop cell's visit (FROZEN.md, "Changes for 0.19": continuous means
 * continuous): the cell's own load, untimed, for `warm_ns` (one batch at
 * least), then `samples` samples back to back, each sized as calibration
 * sized it; solo, then the same for the two shared copies, each copy its
 * own train from one release. Each sample then meets the machine as the
 * cell's own continuous load leaves it, where the 1 ms samples of a visit
 * each (6 visits a cell, to 0.18) met it as the contender before left it:
 * a GPU's clock (30-40 ms of load to settle, M4 Max), a core's clock,
 * thread placement. The settling curves (`--train 0,N`, read by the
 * study's tools/settle.py, in the tree until 0.21) on the M4 Max, the
 * Linux VM and the EPYC 9255 set the values.
 */
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Train {
    warm_ns: u64,
    samples: usize,
}
const NONSTOP_TRAIN: Train = Train {
    warm_ns: 100_000_000,
    samples: 6,
};

/// Points on the one-message axis, and on each many-messages axis.
const INPUT_COUNT: usize = 30;
const BATCH_COUNT: usize = 24;
/// Points on the continuous axes: message lengths, and messages per batch.
const CONTINUOUS_MESSAGE_COUNT: usize = 17;
const CONTINUOUS_BATCH_COUNT: usize = 7;
/// Points on the axis of batches of 4 KiB messages (FROZEN.md).
const LONG_BATCH_COUNT: usize = 4;
/// The length of each message in a ManyLongMessages batch: four chunks,
/// within the 2 to 15 chunks hash_many hashes across messages.
const LONG_MESSAGE_LEN: usize = 4096;
/// Many messages at once is measured at one point (FROZEN.md).
const INTERLEAVED_COUNT: usize = 1;
/// Many messages at once a turn after a gap, at two schedules (TURNS).
const TURN_COUNT: usize = 2;
/// Collections: git's objects, the files of Nix store paths (FROZEN.md), and a
/// realistic partial-tail collection where every size class has `len % 64 != 0`.
const COLLECTION_COUNT: usize = 3;
/// Continuous keyed messages: short (`64 B`), medium (`4 KiB`), and multi-piece
/// (`1 MiB`) through per-message keyed mode (`Pipeline::message_with`).
const CONTINUOUS_KEYED_COUNT: usize = 3;
/// Continuous lent messages: short (`64 B`), medium (`4 KiB`), and multi-piece
/// (`1 MiB`) lent directly into `Pipeline::lent` with zero room copy (bench-hashes #303).
const CONTINUOUS_LENT_COUNT: usize = 3;
/// Two fixed 32-byte keys alternated across consecutive messages so adjacent
/// messages never share a key.
const PER_MESSAGE_KEYS: [[u8; 32]; 2] = [[0x5au8; 32], [0xa5u8; 32]];
const POINT_COUNT: usize = 4 * (INPUT_COUNT + BATCH_COUNT)
    + 2 * CONTINUOUS_MESSAGE_COUNT
    + CONTINUOUS_KEYED_COUNT
    + CONTINUOUS_LENT_COUNT
    + INTERLEAVED_COUNT
    + 2 * COLLECTION_COUNT
    + 2 * CONTINUOUS_BATCH_COUNT
    + LONG_BATCH_COUNT
    + MERKLE_COUNT
    + 4 * TURN_COUNT
    + 3
    + 6; // Three short incremental sizes, after other work and nonstop.
/// A long message reaches a contender in pieces of this many bytes (a
/// typical read buffer), the last one shorter.
const PIECE_LEN: usize = 64 * 1024;

/*
 * Many messages at once (UseCase::Interleaved; Zooko, October 3, 2026): a
 * server receiving many messages from its connections at once, each in
 * pieces, interleaved. `open` messages are open at once and piece k goes
 * to open message k mod `open`; piece k's length is `pieces[k mod len]`,
 * cut at its message's end, and the n-th message opened has length
 * `messages[n mod len]`. When a message ends, its hash is used and the
 * next opens in its place. The pieces: mostly one TCP segment's payload
 * (1448 B), with a page-sized read (4 KiB) and a TLS record (16 KiB); the
 * messages: many short, a few long. The pieces arrive in turns of 64,
 * as one wait of a server's event loop delivers them, each read into its
 * own buffer; a contender with calls for many messages at once (the
 * servil fork's throughput::update_each and finalize_each) makes one of each per
 * turn, every other one update per piece and one finish per message. The
 * schedule carries over from sample to sample, so samples see the steady
 * state. A sample's unit of work is `chunk` bytes of pieces.
 *
 * The turn cells (UseCase::InterleavedTurn and its gaps) take two of these
 * schedules: INTERLEAVED's, and SMALL_ARRIVALS' (John Servil, November 8,
 * 2026): 1,024 messages of 1 KiB, each arriving in 256-byte pieces, a turn
 * one piece of every message, so a call (four turns) refills the receive
 * buffer, updates every message four times, and finishes and resets all
 * 1,024, the shape grouped first-chunk compression serves.
 */
/*
 * A collection of messages of different lengths (UseCase::Collection; Zooko,
 * October 3, 2026): a program naming each item of a collection by its
 * hash, as a content-addressed store, git, Bazel, or Nix does, each item
 * hashed once, one after another, all in memory. Each collection is a
 * table of (count, length): the items of one octave of size at one length,
 * one and a half times the octave's lower bound (off chunk boundaries),
 * their counts in the octave's share of 2048 items. The shares come from
 * real collections (October 3, 2026): git/git's 422,404 objects at
 * c46c1e3 (blobs, trees, commits, tags), and the 192,213 files under 1 MiB
 * in 1000 store paths of nixos-25.05 (every 205th of its 205,358, at
 * nixpkgs ac62194; the files of 1 MiB and more, 1% of the files and 74% of
 * the bytes, are the one-message cells' sizes). The items follow one
 * another in the order a stride gives (item j takes the class of position
 * j x 389 mod 2048), so the sizes mix.
 */
const COLLECTIONS: [(&str, &[(usize, usize)]); COLLECTION_COUNT] = [
    (
        "git objects",
        &[
            (1, 24),
            (13, 48),
            (12, 96),
            (42, 192),
            (182, 384),
            (237, 768),
            (135, 1536),
            (141, 3072),
            (173, 6144),
            (447, 12288),
            (321, 24576),
            (231, 49152),
            (84, 98304),
            (22, 196608),
            (4, 393216),
            (3, 786432),
        ],
    ),
    (
        "Nix files",
        &[
            (6, 1),
            (1, 6),
            (1, 12),
            (4, 24),
            (11, 48),
            (44, 96),
            (139, 192),
            (133, 384),
            (439, 768),
            (428, 1536),
            (264, 3072),
            (179, 6144),
            (130, 12288),
            (96, 24576),
            (70, 49152),
            (46, 98304),
            (31, 196608),
            (17, 393216),
            (9, 786432),
        ],
    ),
    // Same 2,048-item octave histogram as "git objects", but with realistic
    // non-multiple-of-64 lengths in every octave (the `1.5 * 2^k` midpoints
    // above make ~97% of items exact multiples of 64 B, missing partial-block
    // tails and trailing-byte padding).
    (
        "mixed files (partial tails)",
        &[
            (1, 29),
            (13, 53),
            (12, 100),
            (42, 211),
            (182, 419),
            (237, 809),
            (135, 1571),
            (141, 3109),
            (173, 6199),
            (447, 12347),
            (321, 24631),
            (231, 49207),
            (84, 98377),
            (22, 196687),
            (4, 393271),
            (3, 786491),
        ],
    ),
];

/// A collection's messages as (offset, length) in one buffer, in the
/// stride's order, each starting its own whole blocks (UseCase::in_blocks).
fn collection_items(classes: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let lengths: Vec<usize> = classes
        .iter()
        .flat_map(|&(n, len)| std::iter::repeat_n(len, n))
        .collect();
    let count = lengths.len();
    assert!(
        count % 389 != 0 && count.is_power_of_two(),
        "a stride sharing no factor with the count takes every item once"
    );
    let mut offset = 0;
    (0..count)
        .map(|j| {
            let len = lengths[j * 389 % count];
            let at = offset;
            offset += len.next_multiple_of(BLOCK_LEN);
            (at, len)
        })
        .collect()
}

/// A collection's buffer: each message in its own whole blocks.
const fn collection_layout_bytes(classes: &[(usize, usize)]) -> usize {
    let mut total = 0;
    let mut i = 0;
    while i < classes.len() {
        total += classes[i].0 * classes[i].1.next_multiple_of(BLOCK_LEN);
        i += 1;
    }
    total
}

const fn collection_bytes(classes: &[(usize, usize)]) -> usize {
    let mut total = 0;
    let mut i = 0;
    while i < classes.len() {
        total += classes[i].0 * classes[i].1;
        i += 1;
    }
    total
}

const fn collection_count(classes: &[(usize, usize)]) -> usize {
    let mut total = 0;
    let mut i = 0;
    while i < classes.len() {
        total += classes[i].0;
        i += 1;
    }
    total
}

struct InterleavedSpec {
    /// The point's label (the turn cells' label, after "turn ").
    label: &'static str,
    open: usize,
    pieces: &'static [usize],
    messages: &'static [usize],
    chunk: usize,
    /// One call's pieces after a gap (InterleavedTurn): turns of up to
    /// `turn_pieces` pieces, this many bytes (a turn of 64 of INTERLEAVED's
    /// averages about 306 KB).
    turn: usize,
    /// The pieces that arrive together, as one wait of a server's event
    /// loop delivers them (epoll or io_uring), at most one of each open
    /// message.
    turn_pieces: usize,
}

const INTERLEAVED: InterleavedSpec = InterleavedSpec {
    label: "256",
    open: 256,
    pieces: &[1448, 1448, 4096, 1448, 16 * 1024],
    messages: &[
        64,
        1000,
        4470,
        16 * 1024,
        100_000,
        1024 * 1024,
        16 * 1024 * 1024,
    ],
    chunk: 1024 * 1024,
    turn: 256 * 1024,
    turn_pieces: 64,
};

/// Many short messages in small arrivals (John Servil, November 8, 2026;
/// bench-hashes #156): a call is one whole cycle of the 1,024 messages.
const SMALL_ARRIVALS: InterleavedSpec = InterleavedSpec {
    label: "1024 x 1 KiB",
    open: 1024,
    pieces: &[256],
    messages: &[1024],
    chunk: 1024 * 1024,
    turn: 1024 * 1024,
    turn_pieces: 1024,
};

/// The schedules of the turn cells, in their points' order.
const TURNS: [&InterleavedSpec; TURN_COUNT] = [&INTERLEAVED, &SMALL_ARRIVALS];

/// The schedule of an interleaved or turn point: the one its label names.
fn interleaved_spec(point: &Point) -> &'static InterleavedSpec {
    TURNS
        .into_iter()
        .find(|spec| spec.label == point.label)
        .unwrap_or_else(|| panic!("no interleaved schedule is named {}", point.label))
}
/*
 * A Merkle tree (UseCase::MerkleTree; Zooko, October 19, 2026): the
 * commitment a zero-knowledge prover makes to a Reed-Solomon codeword
 * (WHIR's, for one: BLAKE3-Servil's docs/whir-merkle-trees.md): the program
 * writes the codeword's leaves into its buffer, then hashes them, a
 * digest each, and each layer of parents, two children's digests side by
 * side, to the root, keeping every layer for the openings. Leaves of 256
 * bytes, as WHIR's tree of that note; the leaf counts powers of two.
 */
struct MerkleSpec {
    leaf_len: usize,
}
const MERKLE: MerkleSpec = MerkleSpec { leaf_len: 256 };
/// The points with 256-byte leaves, then those with 32- or 16-byte
/// leaves (a digest or half a digest), their leaf length in the label.
const MERKLE_COUNT: usize = 8;

/// Every message in the batches is one BLAKE3 block of 64 bytes, the size
/// of a Merkle tree's inner node (two 32-byte children).
const MESSAGE_LEN: usize = 64;

const BENCH_VERSION: &str = env!("CARGO_PKG_VERSION");
const GIT_SOURCE: &str = env!("BENCH_GIT_SOURCE");
const GIT_COMMIT: &str = env!("BENCH_GIT_COMMIT");
const GIT_CLEAN_STATUS: &str = env!("BENCH_GIT_CLEAN_STATUS");

const RUSTC_VERSION: &str = env!("BENCH_RUSTC_VERSION");
const BUILD_TARGET: &str = env!("BENCH_BUILD_TARGET");
const TARGET_FEATURES: &str = env!("BENCH_TARGET_FEATURES");
const LOCK_FINGERPRINT: &str = env!("BENCH_LOCK_FINGERPRINT");
const C_COMPILER: &str = env!("BENCH_C_COMPILER");
const RUSTFLAGS: &str = env!("BENCH_RUSTFLAGS");

const BLAKE3_SOURCE_INFO: &str = env!("BLAKE3_SOURCE_INFO");
const SHA2_SOURCE_INFO: &str = env!("SHA2_SOURCE_INFO");
const RING_SOURCE_INFO: &str = env!("RING_SOURCE_INFO");
const SHA1_CHECKED_SOURCE_INFO: &str = env!("SHA1_CHECKED_SOURCE_INFO");
const SHA3_SOURCE_INFO: &str = env!("SHA3_SOURCE_INFO");
const VERIFIED_GARBAGE_SOURCE_INFO: &str = env!("VERIFIED_GARBAGE_SOURCE_INFO");
const COMMONWARE_BLAKE3_SOURCE_INFO: &str = env!("COMMONWARE_BLAKE3_SOURCE_INFO");
const COMMONWARE_SHA2_SOURCE_INFO: &str = env!("COMMONWARE_SHA2_SOURCE_INFO");
const COMMONWARE_KECCAK_SOURCE_INFO: &str = env!("COMMONWARE_KECCAK_SOURCE_INFO");
const BLAKE3_SERVIL_SOURCE_INFO: &str = env!("BLAKE3_SERVIL_SOURCE_INFO");

/// Lazily initialized default topology-aware `commonware-parallel` Rayon strategy
/// shared across all `blake3-commonware-mt` timed calls.
fn commonware_rayon() -> &'static commonware_parallel::Rayon {
    static STRATEGY: std::sync::OnceLock<commonware_parallel::Rayon> = std::sync::OnceLock::new();
    STRATEGY.get_or_init(|| {
        let threads = std::thread::available_parallelism().unwrap_or(std::num::NonZeroUsize::MIN);
        commonware_parallel::Rayon::new(commonware_parallel::rayon::ThreadPoolBuilder::new(threads))
            .expect("commonware-parallel Rayon thread pool must initialize")
    })
}
/// BLAKE3-Servil's build version: its release, or "+dev" for newer, then
/// what names this build's code; the library's own from BLAKE3 #328 on,
/// else build.rs's (servil_build_version).
#[cfg(servil_build_version)]
const BLAKE3_SERVIL_VERSION: &str = blake3_servil::BUILD_VERSION;
#[cfg(not(servil_build_version))]
const BLAKE3_SERVIL_VERSION: &str = env!("BLAKE3_SERVIL_VERSION_BEFORE_328");
/// The instrument's provenance: the clocks crate that timed the run (build.rs).
const CLOCKS_SOURCE_INFO: &str = env!("CLOCKS_SOURCE_INFO");

/*
 * 32 B and every power of two from 64 B to 128 MiB, plus 3 KiB, 3 MiB,
 * and non-power-of-two partial-chunk sizes. 32 B exercises the single-block
 * partial-block padding path; between 64 B and 1 KiB BLAKE3 is inside one
 * chunk; from 2 KiB to 16 KiB its SIMD
 * paths fill up (4-way NEON at 4 KiB, a sixteen-lane SME2 group at 16
 * KiB); above that the bulk rate settles. 3 KiB is where BLAKE3-Servil's integer
 * + NEON hybrid kernels first overtake hardware SHA-256: one chunk on the
 * integer ALUs beside a NEON pair costs the same as the pair alone. SHA-1DC
 * and SHA-256 are block-serial and have only the per-message overhead to
 * show.
 *
 * The sizes past 1 MiB are there to show the plateau: a contender whose
 * 32, 64, and 128 MiB medians agree has levelled out. They matter most
 * for the multithreaded contenders, whose per-call overhead (a pool
 * hand-off, a subtree merge) takes longest to amortise: at 8 MiB the
 * fork's multithreaded rate was still climbing. Everything from 8 MiB up
 * is past the last-level cache on every machine this benchmark targets,
 * so the plateau is the memory-resident one. 3 MiB is to the plateau what
 * 3 KiB is to the SIMD ramp: a tree that is no power of two, whose left
 * subtree is 2 MiB and right 1 MiB, so a splitter that cuts at subtree
 * boundaries hands its threads unequal work there. 16 MiB was measured
 * and dropped: interpolated from 8 and 32 MiB, every contender's median
 * fell within the difference between two runs, on both machines.
 *
 * Many messages at once is measured at one point, 256 messages open
 * (INTERLEAVED). It replaced one long message in pieces (Zooko, October 3,
 * 2026): with no thread lingering between updates, a piece lent to an
 * incremental call hashes as one message of its length does, which the
 * one-message cells show.
 *
 * The continuous messages axis takes a length every factor of four from
 * 64 B to 64 MiB: a program hashing messages of that length one after
 * another as fast as it can (files, records, network objects), each read
 * into a buffer of the program's (a copy) in pieces of up to PIECE_LEN;
 * a sample covers many of them, timed end to end. Every factor of two
 * would add cells for shapes the one-message axis already shows. The
 * continuous batches axis counts 64-byte messages per batch, every
 * factor of four from 16 to 65536 (4 MiB a batch).
 *
 * The many-messages axis counts 64-byte messages per batch, from one to
 * 262144 (16 MiB of input). Powers of two from 1 to 16 show a SIMD batch
 * filling up (the blake3 crate's hash_many takes four blocks at a time on
 * NEON, sixteen with AVX-512); 3, 6, 12, 24, and 48 leave a group
 * partly filled or leave a remainder past sixteen-message groups; from
 * 64 up the per-batch overhead amortises, and the batches past 16384 show
 * the multithreaded batch calls levelling out.
 */
const POINTS: [Point; POINT_COUNT] = [
    Point::one("32 B", 32),
    Point::one("64 B", 64),
    Point::one("100 B", 100),
    Point::one("128 B", 128),
    Point::one("256 B", 256),
    Point::one("512 B", 512),
    Point::one("1 KiB", 1024),
    Point::one("1536 B", 1536),
    Point::one("2 KiB", 2 * 1024),
    Point::one("2304 B", 2304),
    Point::one("3 KiB", 3 * 1024),
    Point::one("3839 B", 3839),
    Point::one("4 KiB", 4 * 1024),
    Point::one("4470 B", 4470),
    Point::one("7935 B", 7935),
    Point::one("8 KiB", 8 * 1024),
    Point::one("16 KiB", 16 * 1024),
    Point::one("32 KiB", 32 * 1024),
    Point::one("64 KiB", 64 * 1024),
    Point::one("128 KiB", 128 * 1024),
    Point::one("256 KiB", 256 * 1024),
    Point::one("512 KiB", 512 * 1024),
    Point::one("1 MiB", 1024 * 1024),
    Point::one("2 MiB", 2 * 1024 * 1024),
    Point::one("3 MiB", 3 * 1024 * 1024),
    Point::one("4 MiB", 4 * 1024 * 1024),
    Point::one("8 MiB", 8 * 1024 * 1024),
    Point::one("32 MiB", 32 * 1024 * 1024),
    Point::one("64 MiB", 64 * 1024 * 1024),
    Point::one("128 MiB", 128 * 1024 * 1024),
    Point::many("1", 1),
    Point::many("2", 2),
    Point::many("3", 3),
    Point::many("4", 4),
    Point::many("6", 6),
    Point::many("8", 8),
    Point::many("12", 12),
    Point::many("16", 16),
    Point::many("24", 24),
    Point::many("32", 32),
    Point::many("48", 48),
    Point::many("64", 64),
    Point::many("128", 128),
    Point::many("256", 256),
    Point::many("512", 512),
    Point::many("1024", 1024),
    Point::many("2048", 2048),
    Point::many("4096", 4096),
    Point::many("8192", 8192),
    Point::many("16384", 16384),
    Point::many("32768", 32768),
    Point::many("65536", 65536),
    Point::many("131072", 131072),
    Point::many("262144", 262144),
    // Batches of 4 KiB messages (Zooko, October 24): hash_many's path for
    // messages of 2 to 15 chunks, across the messages at every step of
    // their tree, which no other cell reaches.
    Point::many_long("4", 4),
    Point::many_long("16", 16),
    Point::many_long("64", 64),
    Point::many_long("256", 256),
    Point::one("32 B", 32).idle(),
    Point::one("64 B", 64).idle(),
    Point::one("100 B", 100).idle(),
    Point::one("128 B", 128).idle(),
    Point::one("256 B", 256).idle(),
    Point::one("512 B", 512).idle(),
    Point::one("1 KiB", 1024).idle(),
    Point::one("1536 B", 1536).idle(),
    Point::one("2 KiB", 2 * 1024).idle(),
    Point::one("2304 B", 2304).idle(),
    Point::one("3 KiB", 3 * 1024).idle(),
    Point::one("3839 B", 3839).idle(),
    Point::one("4 KiB", 4 * 1024).idle(),
    Point::one("4470 B", 4470).idle(),
    Point::one("7935 B", 7935).idle(),
    Point::one("8 KiB", 8 * 1024).idle(),
    Point::one("16 KiB", 16 * 1024).idle(),
    Point::one("32 KiB", 32 * 1024).idle(),
    Point::one("64 KiB", 64 * 1024).idle(),
    Point::one("128 KiB", 128 * 1024).idle(),
    Point::one("256 KiB", 256 * 1024).idle(),
    Point::one("512 KiB", 512 * 1024).idle(),
    Point::one("1 MiB", 1024 * 1024).idle(),
    Point::one("2 MiB", 2 * 1024 * 1024).idle(),
    Point::one("3 MiB", 3 * 1024 * 1024).idle(),
    Point::one("4 MiB", 4 * 1024 * 1024).idle(),
    Point::one("8 MiB", 8 * 1024 * 1024).idle(),
    Point::one("32 MiB", 32 * 1024 * 1024).idle(),
    Point::one("64 MiB", 64 * 1024 * 1024).idle(),
    Point::one("128 MiB", 128 * 1024 * 1024).idle(),
    Point::many("1", 1).idle(),
    Point::many("2", 2).idle(),
    Point::many("3", 3).idle(),
    Point::many("4", 4).idle(),
    Point::many("6", 6).idle(),
    Point::many("8", 8).idle(),
    Point::many("12", 12).idle(),
    Point::many("16", 16).idle(),
    Point::many("24", 24).idle(),
    Point::many("32", 32).idle(),
    Point::many("48", 48).idle(),
    Point::many("64", 64).idle(),
    Point::many("128", 128).idle(),
    Point::many("256", 256).idle(),
    Point::many("512", 512).idle(),
    Point::many("1024", 1024).idle(),
    Point::many("2048", 2048).idle(),
    Point::many("4096", 4096).idle(),
    Point::many("8192", 8192).idle(),
    Point::many("16384", 16384).idle(),
    Point::many("32768", 32768).idle(),
    Point::many("65536", 65536).idle(),
    Point::many("131072", 131072).idle(),
    Point::many("262144", 262144).idle(),
    Point::one("32 B", 32).brief_idle(),
    Point::one("64 B", 64).brief_idle(),
    Point::one("100 B", 100).brief_idle(),
    Point::one("128 B", 128).brief_idle(),
    Point::one("256 B", 256).brief_idle(),
    Point::one("512 B", 512).brief_idle(),
    Point::one("1 KiB", 1024).brief_idle(),
    Point::one("1536 B", 1536).brief_idle(),
    Point::one("2 KiB", 2 * 1024).brief_idle(),
    Point::one("2304 B", 2304).brief_idle(),
    Point::one("3 KiB", 3 * 1024).brief_idle(),
    Point::one("3839 B", 3839).brief_idle(),
    Point::one("4 KiB", 4 * 1024).brief_idle(),
    Point::one("4470 B", 4470).brief_idle(),
    Point::one("7935 B", 7935).brief_idle(),
    Point::one("8 KiB", 8 * 1024).brief_idle(),
    Point::one("16 KiB", 16 * 1024).brief_idle(),
    Point::one("32 KiB", 32 * 1024).brief_idle(),
    Point::one("64 KiB", 64 * 1024).brief_idle(),
    Point::one("128 KiB", 128 * 1024).brief_idle(),
    Point::one("256 KiB", 256 * 1024).brief_idle(),
    Point::one("512 KiB", 512 * 1024).brief_idle(),
    Point::one("1 MiB", 1024 * 1024).brief_idle(),
    Point::one("2 MiB", 2 * 1024 * 1024).brief_idle(),
    Point::one("3 MiB", 3 * 1024 * 1024).brief_idle(),
    Point::one("4 MiB", 4 * 1024 * 1024).brief_idle(),
    Point::one("8 MiB", 8 * 1024 * 1024).brief_idle(),
    Point::one("32 MiB", 32 * 1024 * 1024).brief_idle(),
    Point::one("64 MiB", 64 * 1024 * 1024).brief_idle(),
    Point::one("128 MiB", 128 * 1024 * 1024).brief_idle(),
    Point::many("1", 1).brief_idle(),
    Point::many("2", 2).brief_idle(),
    Point::many("3", 3).brief_idle(),
    Point::many("4", 4).brief_idle(),
    Point::many("6", 6).brief_idle(),
    Point::many("8", 8).brief_idle(),
    Point::many("12", 12).brief_idle(),
    Point::many("16", 16).brief_idle(),
    Point::many("24", 24).brief_idle(),
    Point::many("32", 32).brief_idle(),
    Point::many("48", 48).brief_idle(),
    Point::many("64", 64).brief_idle(),
    Point::many("128", 128).brief_idle(),
    Point::many("256", 256).brief_idle(),
    Point::many("512", 512).brief_idle(),
    Point::many("1024", 1024).brief_idle(),
    Point::many("2048", 2048).brief_idle(),
    Point::many("4096", 4096).brief_idle(),
    Point::many("8192", 8192).brief_idle(),
    Point::many("16384", 16384).brief_idle(),
    Point::many("32768", 32768).brief_idle(),
    Point::many("65536", 65536).brief_idle(),
    Point::many("131072", 131072).brief_idle(),
    Point::many("262144", 262144).brief_idle(),
    Point::one("32 B", 32).controlled_idle(),
    Point::one("64 B", 64).controlled_idle(),
    Point::one("100 B", 100).controlled_idle(),
    Point::one("128 B", 128).controlled_idle(),
    Point::one("256 B", 256).controlled_idle(),
    Point::one("512 B", 512).controlled_idle(),
    Point::one("1 KiB", 1024).controlled_idle(),
    Point::one("1536 B", 1536).controlled_idle(),
    Point::one("2 KiB", 2 * 1024).controlled_idle(),
    Point::one("2304 B", 2304).controlled_idle(),
    Point::one("3 KiB", 3 * 1024).controlled_idle(),
    Point::one("3839 B", 3839).controlled_idle(),
    Point::one("4 KiB", 4 * 1024).controlled_idle(),
    Point::one("4470 B", 4470).controlled_idle(),
    Point::one("7935 B", 7935).controlled_idle(),
    Point::one("8 KiB", 8 * 1024).controlled_idle(),
    Point::one("16 KiB", 16 * 1024).controlled_idle(),
    Point::one("32 KiB", 32 * 1024).controlled_idle(),
    Point::one("64 KiB", 64 * 1024).controlled_idle(),
    Point::one("128 KiB", 128 * 1024).controlled_idle(),
    Point::one("256 KiB", 256 * 1024).controlled_idle(),
    Point::one("512 KiB", 512 * 1024).controlled_idle(),
    Point::one("1 MiB", 1024 * 1024).controlled_idle(),
    Point::one("2 MiB", 2 * 1024 * 1024).controlled_idle(),
    Point::one("3 MiB", 3 * 1024 * 1024).controlled_idle(),
    Point::one("4 MiB", 4 * 1024 * 1024).controlled_idle(),
    Point::one("8 MiB", 8 * 1024 * 1024).controlled_idle(),
    Point::one("32 MiB", 32 * 1024 * 1024).controlled_idle(),
    Point::one("64 MiB", 64 * 1024 * 1024).controlled_idle(),
    Point::one("128 MiB", 128 * 1024 * 1024).controlled_idle(),
    Point::many("1", 1).controlled_idle(),
    Point::many("2", 2).controlled_idle(),
    Point::many("3", 3).controlled_idle(),
    Point::many("4", 4).controlled_idle(),
    Point::many("6", 6).controlled_idle(),
    Point::many("8", 8).controlled_idle(),
    Point::many("12", 12).controlled_idle(),
    Point::many("16", 16).controlled_idle(),
    Point::many("24", 24).controlled_idle(),
    Point::many("32", 32).controlled_idle(),
    Point::many("48", 48).controlled_idle(),
    Point::many("64", 64).controlled_idle(),
    Point::many("128", 128).controlled_idle(),
    Point::many("256", 256).controlled_idle(),
    Point::many("512", 512).controlled_idle(),
    Point::many("1024", 1024).controlled_idle(),
    Point::many("2048", 2048).controlled_idle(),
    Point::many("4096", 4096).controlled_idle(),
    Point::many("8192", 8192).controlled_idle(),
    Point::many("16384", 16384).controlled_idle(),
    Point::many("32768", 32768).controlled_idle(),
    Point::many("65536", 65536).controlled_idle(),
    Point::many("131072", 131072).controlled_idle(),
    Point::many("262144", 262144).controlled_idle(),
    // 32 B covers the single-block partial-block padding path; 1500 B (Ethernet
    // MTU, tail 28 B) and 3839 B (3 chunks + 767 B, tail 63 B) cover hot
    // partial-chunk + partial-block paths (Zooko, December 1, 2026).
    Point::continuous("32 B", 32),
    Point::continuous("64 B", 64),
    Point::continuous("100 B", 100),
    // 128 B and 512 B too: the stream's kernels for tasks of one member
    // length run at 64 B, 128 B, 256 B, 512 B and 1 KiB (Zooko, October 26;
    // BLAKE3 #183).
    Point::continuous("128 B", 128),
    Point::continuous("256 B", 256),
    Point::continuous("512 B", 512),
    Point::continuous("1 KiB", 1024),
    Point::continuous("1500 B", 1500),
    Point::continuous("3839 B", 3839),
    Point::continuous("4 KiB", 4 * 1024),
    Point::continuous("16 KiB", 16 * 1024),
    Point::continuous("64 KiB", 64 * 1024),
    Point::continuous("256 KiB", 256 * 1024),
    Point::continuous("1 MiB", 1024 * 1024),
    Point::continuous("4 MiB", 4 * 1024 * 1024),
    Point::continuous("16 MiB", 16 * 1024 * 1024),
    Point::continuous("64 MiB", 64 * 1024 * 1024),
    Point::continuous_batch("16", 16),
    Point::continuous_batch("64", 64),
    Point::continuous_batch("256", 256),
    Point::continuous_batch("1024", 1024),
    Point::continuous_batch("4096", 4096),
    Point::continuous_batch("16384", 16384),
    Point::continuous_batch("65536", 65536),
    Point::lent("32 B", 32),
    Point::lent("64 B", 64),
    Point::lent("100 B", 100),
    Point::lent("128 B", 128),
    Point::lent("256 B", 256),
    Point::lent("512 B", 512),
    Point::lent("1 KiB", 1024),
    Point::lent("1500 B", 1500),
    Point::lent("3839 B", 3839),
    Point::lent("4 KiB", 4 * 1024),
    Point::lent("16 KiB", 16 * 1024),
    Point::lent("64 KiB", 64 * 1024),
    Point::lent("256 KiB", 256 * 1024),
    Point::lent("1 MiB", 1024 * 1024),
    Point::lent("4 MiB", 4 * 1024 * 1024),
    Point::lent("16 MiB", 16 * 1024 * 1024),
    Point::lent("64 MiB", 64 * 1024 * 1024),
    Point::interleaved(INTERLEAVED.label, INTERLEAVED.chunk),
    Point::collection(0),
    Point::collection(1),
    Point::collection(2),
    Point::lent_batch("16", 16),
    Point::lent_batch("64", 64),
    Point::lent_batch("256", 256),
    Point::lent_batch("1024", 1024),
    Point::lent_batch("4096", 4096),
    Point::lent_batch("16384", 16384),
    Point::lent_batch("65536", 65536),
    Point::continuous_collection(0),
    Point::continuous_collection(1),
    Point::continuous_collection(2),
    Point::merkle("1024", 1 << 10),
    Point::merkle("4096", 1 << 12),
    Point::merkle("16384", 1 << 14),
    Point::merkle("65536", 1 << 16),
    Point::merkle("262144", 1 << 18),
    Point::merkle_leaves("65536 x 32 B", 1 << 16, 32),
    Point::merkle_leaves("1048576 x 32 B", 1 << 20, 32),
    Point::merkle_leaves("1048576 x 16 B", 1 << 20, 16),
    Point::interleaved_turn(TURNS[0]),
    Point::interleaved_turn(TURNS[1]),
    Point::interleaved_turn(TURNS[0]).idle(),
    Point::interleaved_turn(TURNS[1]).idle(),
    Point::interleaved_turn(TURNS[0]).brief_idle(),
    Point::interleaved_turn(TURNS[1]).brief_idle(),
    Point::interleaved_turn(TURNS[0]).controlled_idle(),
    Point::interleaved_turn(TURNS[1]).controlled_idle(),
    Point::receiving(0),
    Point::receiving(1),
    Point::receiving(2),
    Point {
        use_case: UseCase::IncrementalMessage,
        ..Point::one("64 B", 64)
    },
    Point {
        use_case: UseCase::IncrementalMessage,
        ..Point::one("1 KiB", 1024)
    },
    Point {
        use_case: UseCase::IncrementalMessage,
        ..Point::one("4 KiB", 4096)
    },
    Point {
        use_case: UseCase::LentIncrementalMessage,
        ..Point::one("64 B", 64)
    },
    Point {
        use_case: UseCase::LentIncrementalMessage,
        ..Point::one("1 KiB", 1024)
    },
    Point {
        use_case: UseCase::LentIncrementalMessage,
        ..Point::one("4 KiB", 4096)
    },
    Point::continuous_keyed("64 B", 64),
    Point::continuous_keyed("4 KiB", 4 * 1024),
    Point::continuous_keyed("1 MiB", 1024 * 1024),
    Point::continuous_lent("64 B", 64),
    Point::continuous_lent("4 KiB", 4 * 1024),
    Point::continuous_lent("1 MiB", 1024 * 1024),
];

/// results[contender_index][point_index], contenders in the roster's
/// order; None where the contender takes no part in the point's use case.
type Results = Vec<Vec<Option<Cell>>>;
/// Samples as measured, by contender and point.
type Samples = Vec<Vec<Vec<Measured>>>;
/// Every sample of a run: one solo sample per sample interval, and two
/// shared samples beside it, one per copy.
struct RunSamples {
    solo: Samples,
    /// The shared samples, by placement (Placement::index), then contender
    /// and point.
    shared: [Samples; PLACEMENTS],
    /// Each sample's start on the load windows' scale, by contender and
    /// point. Shared starts belong to the individual copies, after solo.
    solo_started_ns: Vec<Vec<Vec<u64>>>,
    shared_started_ns: [Vec<Vec<Vec<u64>>>; PLACEMENTS],
    /// Each solo sample's process CPU time (DuoCopy::cpu_ns), by contender
    /// and point. Shared samples have none: their two copies share the
    /// process, so its CPU time is both copies'.
    solo_cpu_ns: Vec<Vec<Vec<Option<u64>>>>,
    /// Each solo sample's CPU-package energy in nanojoules
    /// (DuoCopy::energy_nj), as solo_cpu_ns.
    solo_energy_nj: Vec<Vec<Vec<Option<u64>>>>,
    /// Each sample's calling-thread counts per core kind (clocks::Counts),
    /// solo and shared as their samples: which kind of core ran it, and
    /// at what clock. None where the platform counts none.
    solo_counts: Vec<Vec<Vec<Option<clocks::Counts>>>>,
    shared_counts: [Vec<Vec<Vec<Option<clocks::Counts>>>>; PLACEMENTS],
    /// The CPU each sample's thread ended on (DuoCopy::cpu), solo and
    /// shared as their samples.
    solo_cpu: Vec<Vec<Vec<Option<u32>>>>,
    shared_cpu: [Vec<Vec<Vec<Option<u32>>>>; PLACEMENTS],
}

/*
 * The use cases (FROZEN.md). Two synchronous calls, each made now and
 * then, after other work and, as their idle twins, after idling: one
 * message in one buffer; a batch of 64-byte messages (a Merkle tree's
 * inner nodes; a contender with a batch entry point hands it the batch,
 * see hash_batch, every other one loops its plain entry point over it).
 * Five nonstop ones, a program hashing one input after another as fast
 * as it can: messages and batches through buffers the program owns (the
 * queue), and messages, many messages at once in pieces, and batches
 * through buffers it lends to a synchronous call, each read into a buffer of the
 * program's first.
 */
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum UseCase {
    OneMessage,
    /// Batches of 64-byte messages.
    ManyMessages,
    /// Batches of LONG_MESSAGE_LEN-byte messages, after other work.
    ManyLongMessages,
    /// The same two calls, each after the program idled LONG_PAUSE_NS
    /// (the first two: each after other work; clocks::Gap).
    IdleOneMessage,
    IdleManyMessages,
    /// The same two calls, each after the program idled BRIEF_PAUSE_NS.
    BriefIdleOneMessage,
    BriefIdleManyMessages,
    /// The same two calls, each after the program idled LONG_PAUSE_NS with
    /// the core's deep idle states switched off (IdleControl), so the
    /// call meets the core awake and the cell measures the library alone;
    /// measured where the bench holds the switch (root).
    ControlledIdleOneMessage,
    ControlledIdleManyMessages,
    /// Messages of the point's length, one after another, each read into
    /// a buffer in pieces of up to PIECE_LEN, then hashed.
    ContinuousMessages,
    /// Messages of the point's length, one after another, each authenticated
    /// with its own alternating per-message key (`Mode::Keyed`), exercising
    /// `Pipeline::message_with` for BLAKE3-Servil mt.
    ContinuousKeyedMessages,
    /// Messages of the point's length, one after another, lent directly in
    /// place without copying into rooms, exercising grouped and multi-piece
    /// `Pipeline::lent` + `Lent::drop` for BLAKE3-Servil mt (bench-hashes #303).
    ContinuousLentMessages,
    /// Batches of the point's count of 64-byte messages, one after
    /// another, each read into a buffer, then hashed.
    ContinuousBatches,
    /// Continuous synchronous calls: the producer lends each buffer until
    /// the call returns, so producing and hashing take turns.
    LentMessages,
    /// Many messages open at once, each arriving in pieces, interleaved
    /// (INTERLEAVED): a server receiving many messages from its
    /// connections, each piece copied as a receive would, then fed to that
    /// message's incremental API.
    Interleaved,
    /// A collection's messages, each hashed once, one after another, in
    /// memory (COLLECTIONS).
    Collection,
    LentBatches,
    /// A collection's messages one after another, each read into the
    /// program's buffer, then hashed (COLLECTIONS): the collection
    /// pipelined, as a program reads a store's files and hashes them.
    ContinuousCollection,
    /// A Merkle tree built over leaves the program has just written into
    /// place (MERKLE): the leaves hashed in one batch, then each layer of
    /// parents (two children's digests) in one batch, to the root, every
    /// layer kept, as a prover commits to a Reed-Solomon codeword.
    MerkleTree,
    /// Many messages at once (Interleaved), a call of turns (TURNS: a
    /// schedule's `turn` bytes, `turn_pieces` a turn), each after other
    /// work, as a server handles a turn of uploads between its other tasks.
    InterleavedTurn,
    /// The same turns, each after idling, as a server waits on the network.
    IdleInterleavedTurn,
    /// The same turns, each after a brief idle.
    BriefIdleInterleavedTurn,
    /// The same turns, each after idling with the deep states off.
    ControlledIdleInterleavedTurn,
    /// One message in irregular fragments, with an independent arrival
    /// schedule. The complete receive and hash are timed together.
    ReceivingMessage,
    /// A fresh incremental hasher, one update and finalization, after other work.
    IncrementalMessage,
    /// The same lifetime under sustained synchronous calls, input copied once.
    LentIncrementalMessage,
}

/// The two pauses before a call "after idling" (Zooko, November 4, 2026;
/// bench-hashes #117): a brief one, where a core keeps its shallowest
/// idle state and its clock, and a long one, where every machine
/// measured has settled into its deep states (the i7-12700K's transition
/// is at 1 ms, the pause until 0.20; the Xeon's and the EPYC's deep
/// plateau begins before). Each is a real program's situation, and each
/// is a stable one. The bench sets its timer slack to 1 μs
/// (clocks::tight_timers), so a sleep of 20 μs lands at 23 μs on Linux
/// where the default slack landed it at 72; the pause's own length is
/// outside the interval.
const BRIEF_PAUSE_NS: u64 = 20_000;
const LONG_PAUSE_NS: u64 = 5_000_000;

/// Ways of producing work run in separate phases, preserving each one's
/// clock state. Receiving includes idle time within its measured operation.
const PATTERNS: [&str; 6] = [
    "nonstop",
    "busy",
    "brief",
    "idle",
    "controlled",
    "receiving",
];

impl UseCase {
    const ALL: [UseCase; 26] = [
        UseCase::OneMessage,
        UseCase::ManyMessages,
        UseCase::ManyLongMessages,
        UseCase::IdleOneMessage,
        UseCase::IdleManyMessages,
        UseCase::BriefIdleOneMessage,
        UseCase::BriefIdleManyMessages,
        UseCase::ControlledIdleOneMessage,
        UseCase::ControlledIdleManyMessages,
        UseCase::ContinuousMessages,
        UseCase::ContinuousBatches,
        UseCase::LentMessages,
        UseCase::Interleaved,
        UseCase::Collection,
        UseCase::LentBatches,
        UseCase::ContinuousCollection,
        UseCase::MerkleTree,
        UseCase::InterleavedTurn,
        UseCase::IdleInterleavedTurn,
        UseCase::BriefIdleInterleavedTurn,
        UseCase::ControlledIdleInterleavedTurn,
        UseCase::ReceivingMessage,
        UseCase::IncrementalMessage,
        UseCase::LentIncrementalMessage,
        UseCase::ContinuousKeyedMessages,
        UseCase::ContinuousLentMessages,
    ];

    /// Whether each call comes after a gap (the synchronous use cases:
    /// after other work, or after idling), or one follows another (the
    /// continuous ones).
    fn after_gap(self) -> bool {
        matches!(
            self.call(),
            Self::OneMessage
                | Self::ManyMessages
                | Self::ManyLongMessages
                | Self::InterleavedTurn
                | Self::IncrementalMessage
        )
    }

    /// How the program calls, as the graph's chips name it.
    fn pattern_key(self) -> &'static str {
        if self == Self::ReceivingMessage {
            "receiving"
        } else if self.controlled() {
            "controlled"
        } else if self.pause_ns() == Some(BRIEF_PAUSE_NS) {
            "brief"
        } else if self.idle() {
            "idle"
        } else if self.after_gap() {
            "busy"
        } else {
            "nonstop"
        }
    }

    /// Whether the call is made with the core's deep idle states off.
    fn controlled(self) -> bool {
        matches!(
            self,
            Self::ControlledIdleOneMessage
                | Self::ControlledIdleManyMessages
                | Self::ControlledIdleInterleavedTurn
        )
    }

    /// Whether the program idles before each call.
    fn idle(self) -> bool {
        self.pause_ns().is_some()
    }

    /// How long the program idles before each call, where it idles.
    fn pause_ns(self) -> Option<u64> {
        match self {
            Self::IdleOneMessage
            | Self::IdleManyMessages
            | Self::IdleInterleavedTurn
            | Self::ControlledIdleOneMessage
            | Self::ControlledIdleManyMessages
            | Self::ControlledIdleInterleavedTurn => Some(LONG_PAUSE_NS),
            Self::BriefIdleOneMessage
            | Self::BriefIdleManyMessages
            | Self::BriefIdleInterleavedTurn => Some(BRIEF_PAUSE_NS),
            _ => None,
        }
    }

    /// The use case whose call this one makes: an idle use case makes its
    /// twin's (the same call, after another gap), every other its own.
    fn call(self) -> UseCase {
        match self {
            Self::IdleOneMessage | Self::BriefIdleOneMessage | Self::ControlledIdleOneMessage => {
                Self::OneMessage
            }
            Self::IdleManyMessages
            | Self::BriefIdleManyMessages
            | Self::ControlledIdleManyMessages => Self::ManyMessages,
            Self::IdleInterleavedTurn
            | Self::BriefIdleInterleavedTurn
            | Self::ControlledIdleInterleavedTurn => Self::InterleavedTurn,
            other => other,
        }
    }

    /// Visits a cell of this use case takes in a run (TO_MEASURE_SPEED, or TO_CHECK_FOR_REGRESSIONS).
    fn visits(self, visits: &Visits) -> usize {
        if self.after_gap() {
            visits.gap
        } else {
            visits.nonstop
        }
    }

    /// Whether the cell's inputs are laid out in blocks, each message
    /// starting a 64-byte boundary with whole 64-byte blocks behind it, for
    /// every contender alike: the batches, and every cell where servil's
    /// call is a throughput call that takes blocks (Zooko, October 24:
    /// align the inputs of every cell that has a performance-call
    /// contender). The pieces cells and the interleaved ones feed servil's
    /// Hasher, which takes any slice.
    fn in_blocks(self) -> bool {
        self.batch()
            || matches!(
                self.call(),
                Self::OneMessage
                    | Self::IncrementalMessage
                    | Self::LentIncrementalMessage
                    | Self::LentMessages
                    | Self::ContinuousMessages
                    | Self::ContinuousKeyedMessages
                    | Self::ContinuousLentMessages
                    | Self::Collection
                    | Self::ContinuousCollection
            )
    }

    /// Whether a call hashes a batch of messages.
    fn batch(self) -> bool {
        matches!(
            self.call(),
            Self::ManyMessages
                | Self::ManyLongMessages
                | Self::ContinuousBatches
                | Self::LentBatches
        )
    }

    /// The contiguous run of POINTS on this use case's axis.
    fn points(self) -> std::ops::Range<usize> {
        let start = POINTS
            .iter()
            .position(|point| point.use_case == self)
            .expect("each use case has points");
        let end = POINTS
            .iter()
            .rposition(|point| point.use_case == self)
            .unwrap()
            + 1;
        assert!(
            POINTS[start..end]
                .iter()
                .all(|point| point.use_case == self),
            "a use case's points are contiguous"
        );
        start..end
    }

    fn heading(self) -> &'static str {
        match self {
            Self::OneMessage => "A message in one buffer, after other work",
            Self::IncrementalMessage => "A short message through a fresh incremental hasher, after other work",
            Self::LentIncrementalMessage => "Short messages through fresh incremental hashers, buffers lent",
            Self::ManyMessages => "A batch of 64-byte messages, after other work",
            Self::ManyLongMessages => "A batch of 4 KiB messages, after other work",
            Self::IdleOneMessage => "A message in one buffer, after idling 5 ms",
            Self::IdleManyMessages => "A batch of 64-byte messages, after idling 5 ms",
            Self::BriefIdleOneMessage => "A message in one buffer, after idling 20 μs",
            Self::BriefIdleManyMessages => "A batch of 64-byte messages, after idling 20 μs",
            Self::ControlledIdleOneMessage => {
                "A message in one buffer, after idling 5 ms, deep idle states off"
            }
            Self::ControlledIdleManyMessages => {
                "A batch of 64-byte messages, after idling 5 ms, deep idle states off"
            }
            Self::ContinuousMessages => "Messages one after another, buffers owned",
            Self::ContinuousKeyedMessages => {
                "Keyed messages one after another, alternating keys per message"
            }
            Self::ContinuousLentMessages => {
                "Messages one after another, lent directly in flight"
            }
            Self::ContinuousBatches => "Batches one after another, buffers owned",
            Self::LentMessages => "Messages one after another, buffers lent",
            Self::ReceivingMessage => "A message received in fragments, timed end to end",
            Self::Interleaved => "Many messages at once, each arriving in pieces, buffers lent",
            Self::InterleavedTurn => {
                "Many messages at once, a turn of their pieces after other work"
            }
            Self::IdleInterleavedTurn => {
                "Many messages at once, a turn of their pieces after idling 5 ms"
            }
            Self::BriefIdleInterleavedTurn => {
                "Many messages at once, a turn of their pieces after idling 20 μs"
            }
            Self::ControlledIdleInterleavedTurn => {
                "Many messages at once, a turn of their pieces after idling 5 ms, deep idle states off"
            }
            Self::Collection => "A collection's messages, each hashed once, in memory",
            Self::LentBatches => "Batches one after another, buffers lent",
            Self::ContinuousCollection => {
                "A collection's messages one after another, each read into a buffer, then hashed"
            }
            Self::MerkleTree => {
                "A Merkle tree over leaves just written into place, every layer kept"
            }
        }
    }

    /// The x column's header in the text report.
    fn column(self) -> &'static str {
        match self {
            Self::OneMessage
            | Self::IdleOneMessage
            | Self::BriefIdleOneMessage
            | Self::ControlledIdleOneMessage
            | Self::ContinuousMessages
            | Self::ContinuousKeyedMessages
            | Self::ContinuousLentMessages
            | Self::LentMessages
            | Self::IncrementalMessage
            | Self::LentIncrementalMessage => "size",
            Self::ReceivingMessage => "arrival spacing",
            Self::Interleaved
            | Self::InterleavedTurn
            | Self::IdleInterleavedTurn
            | Self::BriefIdleInterleavedTurn
            | Self::ControlledIdleInterleavedTurn => "messages open",
            Self::Collection | Self::ContinuousCollection => "collection",
            Self::MerkleTree => "leaves",
            Self::ManyMessages
            | Self::IdleManyMessages
            | Self::BriefIdleManyMessages
            | Self::ControlledIdleManyMessages
            | Self::ManyLongMessages
            | Self::ContinuousBatches
            | Self::LentBatches => "messages",
        }
    }

    /*
     * What a sample is divided by, and the units that follow. Messages:
     * bytes, so time is ns/B and rate GB/s. Batches: messages, so time is
     * ns per message and rate million messages per second. In both, rate
     * = rate_scale / time.
     */
    fn units(self, point: Point, iterations: usize) -> u64 {
        match self {
            Self::OneMessage
            | Self::IdleOneMessage
            | Self::BriefIdleOneMessage
            | Self::ControlledIdleOneMessage
            | Self::ContinuousMessages
            | Self::ContinuousKeyedMessages
            | Self::ContinuousLentMessages
            | Self::LentMessages
            | Self::ReceivingMessage
            | Self::IncrementalMessage
            | Self::LentIncrementalMessage
            | Self::Interleaved
            | Self::Collection
            | Self::ContinuousCollection
            | Self::MerkleTree
            | Self::InterleavedTurn
            | Self::IdleInterleavedTurn
            | Self::BriefIdleInterleavedTurn
            | Self::ControlledIdleInterleavedTurn => point.bytes as u64 * iterations as u64,
            Self::ManyMessages
            | Self::IdleManyMessages
            | Self::BriefIdleManyMessages
            | Self::ControlledIdleManyMessages
            | Self::ManyLongMessages
            | Self::ContinuousBatches
            | Self::LentBatches => point.messages as u64 * iterations as u64,
        }
    }

    /// The unit a sample is per, in the samples file.
    fn unit_key(self) -> &'static str {
        if self.batch() {
            "msg"
        } else {
            "B"
        }
    }

    fn time_unit(self) -> &'static str {
        if self.batch() {
            "ns/msg"
        } else {
            "ns/B"
        }
    }

    /// How the program calls, for a reader of the results.
    /// How the program calls, for the report's opening: the clause after
    /// the tables' names.
    fn pattern(self) -> String {
        if self == Self::ReceivingMessage {
            return receive::description();
        }
        let description = if self.controlled() {
            "the program hashes, sleeps 5 ms, and hashes again, with every idle state but the shallowest switched off (the bench runs as root), so the call meets the core awake and the cell measures the library alone; the second call, with the write of its input, is timed"
        } else if self.pause_ns() == Some(BRIEF_PAUSE_NS) {
            "the program hashes, sleeps 20 μs, and hashes again, as a server handles a request, waits a moment, and handles the next; the second call, with the write of its input, is timed"
        } else if self.idle() {
            "the program hashes, sleeps 5 ms, and hashes again, as a server handles a request, waits, and handles the next; the second call, with the write of its input, is timed"
        } else if self.after_gap() {
            "the program hashes, runs other code and reads 128 MiB of memory (at least 1 ms), and hashes again, as a program hashes between its other tasks; the second call, with the write of its input, is timed"
        } else {
            "the program hashes one input after another, as fast as it can, alone and with a second program doing the same at once"
        };
        description.to_owned()
    }

    /// The prefix that names this use case's points on the command line
    /// ("interleaved 256"), empty for the first two.
    fn label_prefix(self) -> &'static str {
        match self {
            Self::OneMessage | Self::ManyMessages => "",
            Self::ManyLongMessages => "4 KiB batch ",
            Self::IdleOneMessage | Self::IdleManyMessages => "idle ",
            Self::BriefIdleOneMessage | Self::BriefIdleManyMessages => "brief idle ",
            Self::ControlledIdleOneMessage | Self::ControlledIdleManyMessages => "controlled idle ",
            Self::ContinuousMessages => "continuous ",
            Self::ContinuousKeyedMessages => "continuous keyed ",
            Self::ContinuousLentMessages => "continuous lent ",
            Self::ContinuousBatches => "continuous batch ",
            Self::LentMessages => "lent ",
            Self::ReceivingMessage => "receive ",
            Self::IncrementalMessage => "incremental ",
            Self::LentIncrementalMessage => "lent incremental ",
            Self::Interleaved => "interleaved ",
            Self::InterleavedTurn => "turn ",
            Self::IdleInterleavedTurn => "idle turn ",
            Self::BriefIdleInterleavedTurn => "brief idle turn ",
            Self::ControlledIdleInterleavedTurn => "controlled idle turn ",
            Self::Collection => "collection ",
            Self::LentBatches => "lent batch ",
            Self::ContinuousCollection => "continuous collection ",
            Self::MerkleTree => "merkle ",
        }
    }
}

/// One x-axis point: a message length on the message axes, or a batch of
/// `messages` messages (`bytes` in all) on a batch axis.
#[derive(Clone, Copy)]
struct Point {
    label: &'static str,
    bytes: usize,
    messages: usize,
    use_case: UseCase,
}

impl Point {
    const fn one(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::OneMessage,
        }
    }

    /// The same point, its call made after idling LONG_PAUSE_NS.
    const fn idle(self) -> Self {
        let use_case = match self.use_case {
            UseCase::OneMessage => UseCase::IdleOneMessage,
            UseCase::ManyMessages => UseCase::IdleManyMessages,
            UseCase::InterleavedTurn => UseCase::IdleInterleavedTurn,
            _ => panic!("only the calls after other work have idle twins"),
        };
        Self { use_case, ..self }
    }

    /// The same point, its call made after idling BRIEF_PAUSE_NS.
    const fn brief_idle(self) -> Self {
        let use_case = match self.use_case {
            UseCase::OneMessage => UseCase::BriefIdleOneMessage,
            UseCase::ManyMessages => UseCase::BriefIdleManyMessages,
            UseCase::InterleavedTurn => UseCase::BriefIdleInterleavedTurn,
            _ => panic!("only the calls after other work have idle twins"),
        };
        Self { use_case, ..self }
    }

    /// The same point, its call made after idling LONG_PAUSE_NS with the
    /// deep idle states off.
    const fn controlled_idle(self) -> Self {
        let use_case = match self.use_case {
            UseCase::OneMessage => UseCase::ControlledIdleOneMessage,
            UseCase::ManyMessages => UseCase::ControlledIdleManyMessages,
            UseCase::InterleavedTurn => UseCase::ControlledIdleInterleavedTurn,
            _ => panic!("only the calls after other work have idle twins"),
        };
        Self { use_case, ..self }
    }

    const fn continuous(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::ContinuousMessages,
        }
    }

    const fn continuous_keyed(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::ContinuousKeyedMessages,
        }
    }

    const fn continuous_lent(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::ContinuousLentMessages,
        }
    }

    const fn receiving(index: usize) -> Self {
        Self {
            label: receive::CASES[index].0,
            bytes: receive::MESSAGE_LEN,
            messages: 1,
            use_case: UseCase::ReceivingMessage,
        }
    }

    const fn many(label: &'static str, messages: usize) -> Self {
        Self {
            label,
            bytes: messages * MESSAGE_LEN,
            messages,
            use_case: UseCase::ManyMessages,
        }
    }

    const fn continuous_batch(label: &'static str, messages: usize) -> Self {
        Self {
            label,
            bytes: messages * MESSAGE_LEN,
            messages,
            use_case: UseCase::ContinuousBatches,
        }
    }

    const fn many_long(label: &'static str, messages: usize) -> Self {
        Self {
            label,
            bytes: messages * LONG_MESSAGE_LEN,
            messages,
            use_case: UseCase::ManyLongMessages,
        }
    }

    /// Each message's length in a batch point: its bytes over its count.
    fn message_len(self) -> usize {
        assert!(
            self.use_case.batch(),
            "{:?} hashes messages of their own lengths",
            self.use_case
        );
        self.bytes / self.messages
    }

    const fn lent(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::LentMessages,
        }
    }

    const fn collection(index: usize) -> Self {
        let (label, classes) = COLLECTIONS[index];
        Self {
            label,
            bytes: collection_bytes(classes),
            messages: collection_count(classes),
            use_case: UseCase::Collection,
        }
    }

    const fn continuous_collection(index: usize) -> Self {
        let mut point = Self::collection(index);
        point.use_case = UseCase::ContinuousCollection;
        point
    }

    const fn interleaved(label: &'static str, bytes: usize) -> Self {
        Self {
            label,
            bytes,
            messages: 1,
            use_case: UseCase::Interleaved,
        }
    }

    /// The open messages of `spec`, a call of turns of their pieces.
    const fn interleaved_turn(spec: &InterleavedSpec) -> Self {
        Self {
            label: spec.label,
            bytes: spec.turn,
            messages: 1,
            use_case: UseCase::InterleavedTurn,
        }
    }

    /// A Merkle tree of `leaves` leaves of MERKLE.leaf_len bytes.
    const fn merkle(label: &'static str, leaves: usize) -> Self {
        Self::merkle_leaves(label, leaves, MERKLE.leaf_len)
    }

    /// A Merkle tree of `leaves` leaves of `leaf_len` bytes.
    const fn merkle_leaves(label: &'static str, leaves: usize, leaf_len: usize) -> Self {
        Self {
            label,
            bytes: leaves * leaf_len,
            messages: leaves,
            use_case: UseCase::MerkleTree,
        }
    }

    const fn lent_batch(label: &'static str, messages: usize) -> Self {
        Self {
            label,
            bytes: messages * MESSAGE_LEN,
            messages,
            use_case: UseCase::LentBatches,
        }
    }

    /// Whether a quick run measures this point: inputs below QUICK_BYTES,
    /// batches below QUICK_MESSAGES.
    fn quick(&self) -> bool {
        if self.use_case.batch() {
            self.messages < QUICK_MESSAGES
        } else {
            self.bytes < QUICK_BYTES
        }
    }
}

/*
 * A contender is one hash implementation under test: which crate (the
 * crates.io blake3, BLAKE3-Servil, sha2, ...) in which mode
 * (single-threaded or multithreaded). Adding a contender means a variant
 * here, an entry in ALL, a key, a name, a color, a provenance string, and
 * an arm in hash_batch; the harness handles selection, interleaving,
 * and reporting for any count.
 */
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Algorithm {
    Blake3,
    Sha256,
    Sha1Dc,
    /// BLAKE3-Servil's single-threaded hash; its kernels are chosen at
    /// run time (SME2 where the CPU has it, integer + NEON hybrids elsewhere).
    Blake3ServilSt,
    /// Apple's CommonCrypto SHA-256 through CC_SHA256_Init/Update/Final.
    Sha256CommonCrypto,
    /// ring's SHA-256: BoringSSL's assembly, with runtime CPU detection.
    Sha256Ring,
    /// crates.io blake3 through Hasher::update_rayon, the crate's own
    /// multithreading, on Rayon's global pool as Rayon sizes it.
    Blake3Rayon,
    /// BLAKE3-Servil's multithreaded calls and its queue: the caller's thread
    /// plus BLAKE3-Servil's own workers, which sleep between calls.
    Blake3ServilMt,
    /// RustCrypto's SHA3-256 (the sha3 crate), with the ARMv8 SHA-3
    /// instructions where the CPU has them (keccak's run-time detection).
    Sha3_256,
    /// pyca/verified-garbage's Lean-verified SHA-256 with run-time CPU dispatch.
    Sha256Vg,
    /// pyca/verified-garbage's Lean-verified SHA3-256 with run-time CPU dispatch.
    Sha3_256Vg,
    /// Commonware's commonware-simd single-threaded BLAKE3 (`hash`, `hash_pairs`, `hash_many`).
    Blake3CommonwareSt,
    /// Commonware's commonware-simd + commonware-parallel multithreaded BLAKE3 (`hash_across`, `hash_many`).
    Blake3CommonwareMt,
    /// Commonware's commonware-simd SHA-256 (`sha256::hash`, `sha256::hash_many`).
    Sha256Commonware,
    /// Commonware's commonware-simd SHA3-256 (`keccak::hash`, `keccak::hash_many`).
    Sha3_256Commonware,
}

impl Algorithm {
    const ALL: [Algorithm; 15] = [
        Algorithm::Blake3,
        Algorithm::Sha256,
        Algorithm::Sha1Dc,
        Algorithm::Blake3ServilSt,
        Algorithm::Sha256CommonCrypto,
        Algorithm::Sha256Ring,
        Algorithm::Blake3Rayon,
        Algorithm::Blake3ServilMt,
        Algorithm::Sha3_256,
        Algorithm::Sha256Vg,
        Algorithm::Sha3_256Vg,
        Algorithm::Blake3CommonwareSt,
        Algorithm::Blake3CommonwareMt,
        Algorithm::Sha256Commonware,
        Algorithm::Sha3_256Commonware,
    ];

    /// Command-line key, as in `--contenders blake3,sha256-cc`.
    fn key(self) -> &'static str {
        match self {
            Self::Blake3 => "blake3-official",
            Self::Sha256 => "sha256",
            Self::Sha1Dc => "sha1dc",
            Self::Blake3ServilSt => "blake3-servil-st",
            Self::Sha256CommonCrypto => "sha256-cc",
            Self::Sha256Ring => "sha256-ring",
            Self::Blake3Rayon => "blake3-official-mt",
            Self::Blake3ServilMt => "blake3-servil-mt",
            Self::Sha3_256 => "sha3-256",
            Self::Sha256Vg => "sha256-vg",
            Self::Sha3_256Vg => "sha3-256-vg",
            Self::Blake3CommonwareSt => "blake3-commonware-st",
            Self::Blake3CommonwareMt => "blake3-commonware-mt",
            Self::Sha256Commonware => "sha256-commonware",
            Self::Sha3_256Commonware => "sha3-256-commonware",
        }
    }

    /// The bytes of one digest: a Merkle tree's parent is two of them.
    fn digest_len(self) -> usize {
        if self == Self::Sha1Dc {
            20
        } else {
            32
        }
    }

    /// Whether this contender is measured in a use case. BLAKE3 mt stays
    /// out of the batch use cases: `update_rayon` exists for large inputs,
    /// and a 64-byte message is a call to it that no program would make.
    /// BLAKE3-Servil's multithreaded contender takes part through its batch
    /// entry point, `hash_many_multithreaded`, and its stream. BLAKE3
    /// servil st takes part in the continuous use cases as every hash
    /// without a stream does, on the program's thread: a program that keeps
    /// to one thread hashes its inputs so (FROZEN.md).
    fn takes_part(self, use_case: UseCase) -> bool {
        let use_case = use_case.call();
        match use_case {
            UseCase::ManyMessages
            | UseCase::ManyLongMessages
            | UseCase::IdleManyMessages
            | UseCase::BriefIdleManyMessages
            | UseCase::ControlledIdleManyMessages
            | UseCase::LentBatches => !matches!(self, Self::Blake3Rayon),
            UseCase::ContinuousBatches => !matches!(self, Self::Blake3Rayon),
            UseCase::ContinuousMessages
            | UseCase::ReceivingMessage
            | UseCase::IncrementalMessage
            | UseCase::LentIncrementalMessage => true,
            UseCase::ContinuousKeyedMessages => matches!(
                self,
                Self::Blake3
                    | Self::Blake3ServilSt
                    | Self::Blake3Rayon
                    | Self::Blake3ServilMt
                    | Self::Blake3CommonwareSt
            ),
            UseCase::ContinuousLentMessages => matches!(
                self,
                Self::Blake3
                    | Self::Blake3ServilSt
                    | Self::Blake3Rayon
                    | Self::Blake3ServilMt
                    | Self::Blake3CommonwareSt
                    | Self::Blake3CommonwareMt
            ),
            UseCase::OneMessage
            | UseCase::IdleOneMessage
            | UseCase::BriefIdleOneMessage
            | UseCase::ControlledIdleOneMessage
            | UseCase::LentMessages
            | UseCase::Interleaved
            | UseCase::Collection
            | UseCase::ContinuousCollection => true,
            /* A tree's layers are keyed batches: BLAKE3 official mt and Commonware mt have no keyed batch call. */
            UseCase::MerkleTree => !matches!(self, Self::Blake3Rayon | Self::Blake3CommonwareMt),
            UseCase::InterleavedTurn
            | UseCase::IdleInterleavedTurn
            | UseCase::BriefIdleInterleavedTurn
            | UseCase::ControlledIdleInterleavedTurn => true,
        }
    }

    /// Whether this contender can run in this build, or why not. A
    /// property of the target platform alone, so --list reads the same on
    /// every machine of one platform; machine capacity (CPU count, the
    /// CPU's instructions) shows up in the results, never here.
    fn availability(self) -> Result<(), String> {
        match self {
            Self::Blake3
            | Self::Sha256
            | Self::Sha1Dc
            | Self::Sha256Ring
            | Self::Blake3ServilSt
            | Self::Blake3Rayon
            | Self::Blake3ServilMt
            | Self::Sha3_256
            | Self::Sha256Vg
            | Self::Sha3_256Vg
            | Self::Blake3CommonwareSt
            | Self::Blake3CommonwareMt
            | Self::Sha256Commonware
            | Self::Sha3_256Commonware => Ok(()),
            Self::Sha256CommonCrypto => {
                if cfg!(target_vendor = "apple") {
                    Ok(())
                } else {
                    Err("CommonCrypto is Apple's system library; this build is not for an Apple platform".to_owned())
                }
            }
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Blake3 => "BLAKE3 official",
            Self::Sha256 => "SHA-256",
            Self::Sha1Dc => "SHA-1DC",
            Self::Blake3ServilSt => "BLAKE3-Servil st",
            Self::Sha256CommonCrypto => "SHA-256 CommonCrypto",
            Self::Sha256Ring => "SHA-256 ring",
            Self::Blake3Rayon => "BLAKE3 official mt",
            Self::Blake3ServilMt => "BLAKE3-Servil mt",
            Self::Sha3_256 => "SHA3-256",
            Self::Sha256Vg => "SHA-256 VG",
            Self::Sha3_256Vg => "SHA3-256 VG",
            Self::Blake3CommonwareSt => "BLAKE3 commonware st",
            Self::Blake3CommonwareMt => "BLAKE3 commonware mt",
            Self::Sha256Commonware => "SHA-256 commonware",
            Self::Sha3_256Commonware => "SHA3-256 commonware",
        }
    }

    /*
     * Contender colours stay off pure green and pure red, which the hover
     * panel reserves for "faster" and "slower". A multithreaded contender
     * wears a darker shade of its single-threaded sibling's hue.
     */
    /// The colour of the contender's library: a library's single- and
    /// multi-threaded forms share it, and `striped` tells them apart
    /// (Zooko, October 24: one family, two forms, at a glance).
    fn color(self) -> &'static str {
        match self {
            Self::Blake3 | Self::Blake3Rayon => "#3b82f6",
            Self::Sha256 => "#e07a45",
            Self::Sha1Dc => "#8a7a1e",
            Self::Blake3ServilSt | Self::Blake3ServilMt => "#7c3aed",
            Self::Sha256CommonCrypto => "#0e9aa7",
            Self::Sha256Ring => "#c2410c",
            Self::Sha3_256 => "#db2777",
            Self::Sha256Vg => "#b45309",
            Self::Sha3_256Vg => "#9d174d",
            Self::Blake3CommonwareSt | Self::Blake3CommonwareMt => "#0d9488",
            Self::Sha256Commonware => "#d97706",
            Self::Sha3_256Commonware => "#9333ea",
        }
    }

    /// Whether the contender is a library's multi-threaded form, drawn in
    /// its single-threaded form's colour with a pattern of its own, and
    /// the one kind the shared scenario measures (Scenario::measures).
    fn multithreaded(self) -> bool {
        matches!(
            self,
            Self::Blake3Rayon | Self::Blake3ServilMt | Self::Blake3CommonwareMt
        )
    }

    /// The Cargo.lock description of the crate that implements this contender.
    fn source(self) -> &'static str {
        match self {
            Self::Blake3 => BLAKE3_SOURCE_INFO,
            Self::Sha256 => SHA2_SOURCE_INFO,
            Self::Sha1Dc => SHA1_CHECKED_SOURCE_INFO,
            Self::Blake3ServilSt => BLAKE3_SERVIL_SOURCE_INFO,
            Self::Sha256CommonCrypto => "CommonCrypto CC_SHA256_Init/Update/Final from the running macOS (libSystem); version follows the OS",
            Self::Sha256Ring => RING_SOURCE_INFO,
            Self::Blake3Rayon => BLAKE3_SOURCE_INFO,
            Self::Blake3ServilMt => BLAKE3_SERVIL_SOURCE_INFO,
            Self::Sha3_256 => SHA3_SOURCE_INFO,
            Self::Sha256Vg | Self::Sha3_256Vg => VERIFIED_GARBAGE_SOURCE_INFO,
            Self::Blake3CommonwareSt | Self::Blake3CommonwareMt => COMMONWARE_BLAKE3_SOURCE_INFO,
            Self::Sha256Commonware => COMMONWARE_SHA2_SOURCE_INFO,
            Self::Sha3_256Commonware => COMMONWARE_KECCAK_SOURCE_INFO,
        }
    }

    /// The contender's mode: how many threads it may use and how, for the
    /// report header.
    fn mode(self) -> &'static str {
        match self {
            Self::Blake3 => "single-threaded; blake3::hash for one message, the crate's hidden batch function blake3::platform::Platform::hash_many::<N> for a batch, sixteen messages per call",
            Self::Sha256
            | Self::Sha1Dc
            | Self::Sha256CommonCrypto
            | Self::Sha256Ring
            | Self::Sha3_256
            | Self::Sha256Vg
            | Self::Sha3_256Vg => "single-threaded",
            Self::Blake3CommonwareSt => "single-threaded; commonware_cryptography_blake3::hash for one message, hash_pairs for 64-byte batches, hash_many for longer batches and collections",
            Self::Blake3CommonwareMt => "multithreaded; commonware_cryptography_blake3::Blake3::hash_across and hash_many on commonware_parallel::Rayon's default topology-aware adaptive pool",
            Self::Sha256Commonware => "single-threaded; commonware_cryptography_sha2::sha256::hash for one message, hash_many for batches and collections",
            Self::Sha3_256Commonware => "single-threaded; commonware_cryptography_keccak::hash for one message, hash_many for batches and collections",
            Self::Blake3ServilSt => "single-threaded; convenience::hash for one message after a gap and throughput::hash_blocks for one after another, throughput::hash_many for a batch, throughput::update_each per turn of pieces for many messages at once",
            Self::Blake3Rayon => "multithreaded; Hasher::update_rayon (per piece, for a stream) on Rayon's global pool, the crate's own multithreading as a program gets it by default: the tree splits recursively over the pool, and inputs under a few chunks stay on the caller's thread",
            Self::Blake3ServilMt => "multithreaded; throughput::hash_multithreaded for one message, throughput::hash_many_multithreaded for a batch; owned continuous loads, receiving, and a turn of many open messages' pieces through throughput::Pipeline, lent buffers through synchronous calls (many open messages' pieces through throughput::update_each): BLAKE3-Servil chooses when to wake its worker threads",
        }
    }
}

/*
 * Time, kept as measured until a reader sees it. A sample is `Measured`:
 * the nanoseconds the clock gave and the units (bytes, or messages) they
 * covered, both exact; the samples file stores them as they are. Every
 * statistic works on `PerUnit`, nanoseconds per unit in fixed point with
 * 64 fractional bits (Q64.64 in a u128): the one division, rounded once,
 * leaves an error of 2^-64 relative, about 20 digits below what a 1 ns
 * clock resolves, and after it sums, differences, and ratios are exact
 * integer arithmetic. Rounding to a unit a person reads happens only in
 * Fixed's display methods. Bounds: a sample below 2^40 ns (18 minutes;
 * the longest recorded, 1.6 s) keeps every value below 2^104, so a
 * product with a permille factor stays within u128.
 */
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Measured {
    ns: u64,
    units: u64,
}

impl Measured {
    fn new(ns: u64, units: u64) -> Self {
        assert!(
            ns > 0 && units > 0,
            "a sample covers some units in some time"
        );
        assert!(
            ns < 1 << 40,
            "a sample of {ns} ns exceeds 2^40 ns (18 minutes)"
        );
        Measured { ns, units }
    }
}

/*
 * A cell's figure: its mean, what a caller pays on average, the total time
 * of its retained samples over their total work (clocks::summary), kept
 * exactly as measured: Q64.64 is ample for arithmetic ([`Mean::fixed`]),
 * yet a half-way decimal can move one display tick if approximated first.
 */
#[derive(Clone, Copy)]
struct Mean {
    ns: u128,
    units: u128,
}

impl Mean {
    fn of(samples: &[Measured]) -> Self {
        let (ns, units) = clocks::summary::mean_totals(samples.iter().map(|m| (m.ns, m.units)));
        Self { ns, units }
    }

    fn fixed(self) -> PerUnit {
        Fixed(clocks::summary::mean([(
            u64::try_from(self.ns).expect("a cell's samples total under 2^64 ns"),
            u64::try_from(self.units).expect("a cell's units fit in u64"),
        )]))
    }

    /// The mean times `factor` (ns per `factor` units), rounded once for the
    /// reader ([`format_ns`]).
    fn format_ns(self, factor: u64) -> String {
        format_ns(
            self.ns
                .checked_mul(u128::from(factor))
                .expect("a scaled mean fits in u128"),
            self.units,
        )
    }
}

/// Nanoseconds `numerator / denominator` for a person: three decimals, and
/// more below 0.1 ns so that three significant digits show (six at most),
/// rounded half up once: "0.437", "0.0311", "121.362". The one display rule
/// for time per unit (the tables, compare, regress, leaves); b3sum's whole
/// runs, durations with their units, have their own (b3sum::time).
fn format_ns(numerator: u128, denominator: u128) -> String {
    assert!(denominator > 0, "a figure needs a denominator");
    let mut decimals = 3u32;
    while decimals < 6 && numerator * 10u128.pow(decimals - 2) < denominator {
        decimals += 1;
    }
    let scale = 10u128.pow(decimals);
    let rounded = numerator
        .checked_mul(scale)
        .and_then(|n| n.checked_add(denominator / 2))
        .expect("a rounded figure fits in u128")
        / denominator;
    format!(
        "{}.{:0width$}",
        rounded / scale,
        rounded % scale,
        width = decimals as usize
    )
}

/// A non-negative number in fixed point, 64 integer and 64 fractional bits
/// (Q64.64). Times are Fixed nanoseconds per unit (PerUnit), ratios of
/// times are plain Fixed; arithmetic on them is exact, and each method that
/// leaves Fixed for a person rounds once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Fixed(u128);

/// Nanoseconds per unit (see Measured).
type PerUnit = Fixed;

impl std::ops::Sub for Fixed {
    type Output = Fixed;
    fn sub(self, other: Fixed) -> Fixed {
        Fixed(
            self.0
                .checked_sub(other.0)
                .expect("a difference is never negative here"),
        )
    }
}

impl std::ops::Mul<u64> for Fixed {
    type Output = Fixed;
    fn mul(self, factor: u64) -> Fixed {
        Fixed(
            self.0
                .checked_mul(u128::from(factor))
                .expect("a scaled value fits in u128"),
        )
    }
}

impl Fixed {
    /// The value in nanoseconds for a person ([`format_ns`]).
    fn format_ns(self) -> String {
        format_ns(self.0, 1 << 64)
    }
}

/*
 * The two scenarios every run measures. Solo: one copy of the contender
 * on one thread, the machine otherwise idle. Shared: two independent
 * copies at once, each on its own thread over its own input, so two users
 * of the same code compete for every resource it uses, cores, memory, and
 * an SME unit alike; each copy's own time is a sample.
 */
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scenario {
    Solo,
    Shared(Placement),
}

/// Where the shared scenario's two copies run (Zooko, November 2, 2026;
/// bench-hashes #116): what two programs share decides what they cost
/// each other, and the scheduler chose it for every sample until 0.20
/// (an SMT pair read x1.5, two L3 domains x0.6 of one, Sam Shackleton).
/// Each placement is two physical cores, never one core's two hardware
/// threads: under one last-level cache, or under two (two L3 domains, or
/// two of Apple's clusters, which also means two SME units). A machine
/// with one cache measures the first alone (Topology::pair).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Placement {
    OneCache,
    TwoCaches,
    /// Where the machine offers no placement (macOS, whose threads take no
    /// affinity; one core): the operating system places the copies.
    Os,
}

impl Placement {
    const ALL: [Placement; PLACEMENTS] = [Placement::OneCache, Placement::TwoCaches, Placement::Os];

    fn index(self) -> usize {
        self as usize
    }
}

/// How many placements a shared layer may have (Placement).
const PLACEMENTS: usize = 3;

impl Scenario {
    const ALL: [Scenario; 4] = [
        Scenario::Solo,
        Scenario::Shared(Placement::OneCache),
        Scenario::Shared(Placement::TwoCaches),
        Scenario::Shared(Placement::Os),
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Solo => "solo",
            Self::Shared(Placement::OneCache) => "shared-one-cache",
            Self::Shared(Placement::TwoCaches) => "shared-two-caches",
            Self::Shared(Placement::Os) => "shared-os",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Self::Solo => "Solo",
            Self::Shared(Placement::OneCache) => "Shared, one cache",
            Self::Shared(Placement::TwoCaches) => "Shared, two caches",
            Self::Shared(Placement::Os) => "Shared, placed by the OS",
        }
    }

    /// What a reader of the results needs to know about the scenario.
    fn description(self) -> &'static str {
        match self {
            Self::Solo => "one copy of each contender, on one thread",
            Self::Shared(Placement::OneCache) => "the multithreaded contenders, two copies at once on two cores under one last-level cache, each hashing its own input on its own thread, inputs one after another; the time of each copy",
            Self::Shared(Placement::TwoCaches) => "the multithreaded contenders, two copies at once on two cores under two last-level caches, each hashing its own input on its own thread, inputs one after another; the time of each copy",
            Self::Shared(Placement::Os) => "the multithreaded contenders, two copies at once wherever the operating system runs them (it lets no program choose its CPUs here), each hashing its own input on its own thread, inputs one after another; the time of each copy",
        }
    }

    /// Whether this scenario measures `algorithm` at `use_case`. Two
    /// copies at once measure the multithreaded contenders alone, at the
    /// nonstop use cases alone (bench-hashes #108, November 2, 2026): a
    /// single-threaded hash cost the same beside a neighbour as alone on
    /// every machine measured (x1.00 at the median), apart from where the
    /// scheduler happened to place its two copies; a multithreaded one
    /// shows what its threads do beside a neighbour's, which nothing else
    /// measures (on an EPYC 9255 servil mt ran x0.59 beside one, its pool
    /// kept compact). After a gap, a copy whose twin had just run the same
    /// code met that code in a cache the gap left warm, and read faster
    /// than one program alone ("Shared after a gap"; Zooko, September 30).
    /// A placement the machine lacks measures nothing (Topology::cpus):
    /// where it offers none, the OS places the copies.
    fn measures(self, algorithm: Algorithm, use_case: UseCase) -> bool {
        match self {
            Self::Solo => true,
            Self::Shared(placement) => {
                algorithm.multithreaded()
                    && !use_case.after_gap()
                    && topology().cpus(placement).is_some()
            }
        }
    }
}

/// One (contender, point) cell: measured time per unit in each scenario
/// that measures its use case (Scenario::measures).
#[derive(Clone, Copy)]
struct Cell {
    solo: Mean,
    shared: [Option<Mean>; PLACEMENTS],
}

impl Cell {
    /// Requires `scenario` to measure the cell's use case.
    fn get(&self, scenario: Scenario) -> Mean {
        match scenario {
            Scenario::Solo => self.solo,
            Scenario::Shared(p) => self.shared[p.index()]
                .expect("a shared cell exists for the nonstop use cases alone"),
        }
    }
}

/*
 * The machine's cores and caches, for placing the shared scenario's two
 * copies (Placement). Linux: each CPU's core (topology/core_cpus_list)
 * and last-level cache (cache/index3/shared_cpu_list, or index2 where
 * there is no level 3), from sysfs. macOS: each performance cluster is a
 * cache (hw.perflevel0.cpusperl2 CPUs a cluster, in order); its CPUs
 * cannot be chosen (no affinity), so the pairs are None there and the
 * scheduler places the copies, which each sample's `cpu` records as
 * unknown. The pair for a placement: two CPUs on two different cores,
 * performance cores where the machine has both kinds, under one cache or
 * under two; None where the machine has no such pair.
 */
struct Topology {
    /// Each CPU's core, cache and memory node, by CPU number; empty where
    /// unknown.
    core: Vec<usize>,
    cache: Vec<usize>,
    node: Vec<usize>,
    /// The memory node this run keeps to (keep_to_one_memory_node): the
    /// node of the lowest CPU this process may run on.
    home: usize,
    /// Performance CPUs of the home node, where the machine has two kinds
    /// (Linux: the CPUs whose cpu_capacity is the largest); else every
    /// CPU of the home node.
    fast: Vec<usize>,
}

impl Topology {
    /// From the machine's tables: each CPU's core, cache and node, and
    /// the fast CPUs, for a process whose lowest allowed CPU is
    /// `lowest_allowed`. The fast CPUs kept are the home node's.
    fn from_tables_allowing(
        core: Vec<usize>,
        cache: Vec<usize>,
        node: Vec<usize>,
        fast: Vec<usize>,
        lowest_allowed: usize,
    ) -> Topology {
        let home = node.get(lowest_allowed).copied().unwrap_or(0);
        let fast = fast
            .into_iter()
            .filter(|&cpu| node.get(cpu).copied().unwrap_or(0) == home)
            .collect();
        Topology {
            core,
            cache,
            node,
            home,
            fast,
        }
    }

    /// The same for a process that may run on CPU 0 (tests).
    #[cfg(test)]
    fn from_tables(
        core: Vec<usize>,
        cache: Vec<usize>,
        node: Vec<usize>,
        fast: Vec<usize>,
    ) -> Topology {
        Topology::from_tables_allowing(core, cache, node, fast, 0)
    }

    fn read() -> Topology {
        let mut core = Vec::new();
        let mut cache = Vec::new();
        let mut node = Vec::new();
        let mut capacity = Vec::new();
        for n in 0.. {
            let dir = format!("/sys/devices/system/cpu/cpu{n}");
            let Ok(cores) = fs::read_to_string(format!("{dir}/topology/core_cpus_list")) else {
                break;
            };
            let caches = fs::read_to_string(format!("{dir}/cache/index3/shared_cpu_list"))
                .or_else(|_| fs::read_to_string(format!("{dir}/cache/index2/shared_cpu_list")))
                .unwrap_or_default();
            // A group's identity: its lowest CPU.
            let first = |list: &str| {
                list.split([',', '-'])
                    .next()
                    .and_then(|x| x.trim().parse().ok())
                    .unwrap_or(n)
            };
            core.push(first(&cores));
            cache.push(first(&caches));
            // The CPU's memory node: its `nodeN` entry (one on most machines).
            node.push(
                fs::read_dir(&dir)
                    .ok()
                    .and_then(|entries| {
                        entries.flatten().find_map(|e| {
                            e.file_name().to_str()?.strip_prefix("node")?.parse().ok()
                        })
                    })
                    .unwrap_or(0),
            );
            capacity.push(
                fs::read_to_string(format!("{dir}/cpu_capacity"))
                    .ok()
                    .and_then(|c| c.trim().parse::<u64>().ok())
                    .unwrap_or(1024),
            );
        }
        let top = capacity.iter().copied().max().unwrap_or(1024);
        let fast = (0..core.len()).filter(|&i| capacity[i] == top).collect();
        let allowed = allowed_cpu();
        let lowest_allowed = (0..core.len()).find(|&cpu| allowed(cpu)).unwrap_or(0);
        Topology::from_tables_allowing(core, cache, node, fast, lowest_allowed)
    }

    /// How many memory nodes hold the machine's CPUs (two sockets: two).
    fn nodes(&self) -> usize {
        self.node
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            .max(1)
    }

    /// The two CPUs for `placement`, or None where the machine has no such
    /// pair (or its CPUs cannot be chosen, and for Os).
    fn pair(&self, placement: Placement) -> Option<[usize; 2]> {
        if placement == Placement::Os {
            return None;
        }
        let a = *self.fast.first()?;
        self.fast
            .iter()
            .copied()
            .find(|&b| {
                self.core[b] != self.core[a]
                    && match placement {
                        Placement::OneCache => self.cache[b] == self.cache[a],
                        Placement::TwoCaches => self.cache[b] != self.cache[a],
                        Placement::Os => unreachable!("Os has no pair"),
                    }
            })
            .map(|b| [a, b])
    }

    /// Where a placement's two copies run: Some(Some(pair)), pinned there;
    /// Some(None), placed by the OS (the Os placement, measured exactly
    /// where the machine offers no pair at all, so no copy thread was ever
    /// pinned); None, not measured.
    fn cpus(&self, placement: Placement) -> Option<Option<[usize; 2]>> {
        match placement {
            Placement::Os => (self.pair(Placement::OneCache).is_none()
                && self.pair(Placement::TwoCaches).is_none())
            .then_some(None),
            _ => self.pair(placement).map(Some),
        }
    }

    /// The CPU pair `pair` of a comparison (regress) pins its measuring
    /// thread to (bench-hashes #69, John Servil's design): one CPU a core,
    /// the fast cores alone, of those `allowed`; pair i takes a core whose
    /// place among them has the parity of i (odd cores pay the busy gap's
    /// DRAM fills that even ones do not, so a change that helps one parity
    /// and hurts the other still shows in half the pairs), the pairs of a
    /// parity turning through the cache domains and their cores. None where
    /// the machine names no cores (no topology, or no thread affinity).
    fn measuring_cpu(&self, pair: usize, allowed: impl Fn(usize) -> bool) -> Option<usize> {
        // Each fast core once, by its lowest allowed CPU, in order.
        let mut cores: Vec<(usize, usize)> = Vec::new(); // (core, CPU)
        for &cpu in &self.fast {
            if allowed(cpu) && !cores.iter().any(|&(core, _)| core == self.core[cpu]) {
                cores.push((self.core[cpu], cpu));
            }
        }
        cores.sort();
        let parity = pair % 2;
        let mut candidates: Vec<(usize, usize)> = cores
            .iter()
            .enumerate()
            .filter(|&(place, _)| place % 2 == parity)
            .map(|(_, &(_, cpu))| (self.cache[cpu], cpu))
            .collect();
        if candidates.is_empty() {
            candidates = cores
                .iter()
                .map(|&(_, cpu)| (self.cache[cpu], cpu))
                .collect();
        }
        if candidates.is_empty() {
            return None;
        }
        // The cache domains in order, each with its cores in order; the
        // pairs of a parity take domain k % domains, and within it, its
        // core (k / domains) % its cores.
        let mut domains: Vec<usize> = candidates.iter().map(|&(cache, _)| cache).collect();
        domains.sort();
        domains.dedup();
        let k = pair / 2;
        let domain = domains[k % domains.len()];
        let in_domain: Vec<usize> = candidates
            .iter()
            .filter(|&&(cache, _)| cache == domain)
            .map(|&(_, cpu)| cpu)
            .collect();
        Some(in_domain[(k / domains.len()) % in_domain.len()])
    }

    /// The header's line: each placement's pair, or "none".
    fn describe(&self) -> String {
        let one = |p: Placement| {
            self.pair(p)
                .map_or("none".to_owned(), |[a, b]| format!("CPUs {a} and {b}"))
        };
        let nodes = if self.nodes() > 1 {
            format!(
                "; the run keeps to memory node {} of {}",
                self.home,
                self.nodes()
            )
        } else {
            String::new()
        };
        let os = if self.cpus(Placement::Os).is_some() {
            "; the OS places the copies"
        } else {
            ""
        };
        format!(
            "one cache: {}; two caches: {}{nodes}{os}",
            one(Placement::OneCache),
            one(Placement::TwoCaches)
        )
    }
}

/// Whether this process may run on `cpu` (its thread's affinity mask,
/// Linux; elsewhere every CPU).
fn allowed_cpu() -> impl Fn(usize) -> bool {
    #[cfg(target_os = "linux")]
    let mask = {
        unsafe extern "C" {
            fn sched_getaffinity(pid: i32, size: usize, set: *mut u64) -> i32;
        }
        let mut mask = [0u64; 16];
        // Sound: `mask` is a cpu_set_t of 1024 bits, the calling thread (0).
        assert_eq!(
            unsafe { sched_getaffinity(0, core::mem::size_of_val(&mask), mask.as_mut_ptr()) },
            0,
            "read this process's mask"
        );
        Some(mask)
    };
    #[cfg(not(target_os = "linux"))]
    let mask: Option<[u64; 16]> = None;
    move |cpu: usize| mask.map_or(true, |m| cpu < 1024 && m[cpu / 64] >> (cpu % 64) & 1 == 1)
}

fn topology() -> &'static Topology {
    TOPOLOGY.get_or_init(Topology::read)
}

static TOPOLOGY: std::sync::OnceLock<Topology> = std::sync::OnceLock::new();

/// A test's machine, set before anything reads the topology (each test
/// is a process of its own): a Mac's or a one-core machine's, on Linux.
#[cfg(test)]
fn set_topology_for_tests(t: Topology) {
    assert!(
        TOPOLOGY.set(t).is_ok(),
        "a test sets the topology before anything reads it"
    );
}

struct MachineMetadata {
    timestamp: String,
    cpu_type: String,
    cpu_count: usize,
    os_type: String,
    /// What the OS says about the CPU beyond its brand, so two machines
    /// that report the same brand (every Linux VM on Apple silicon says
    /// "aarch64") can be told apart: see cpu_identity.
    cpu_identity: String,
    /// How the OS lets a core sleep when a thread waits, which sets what a
    /// call after a pause costs: see idle_states.
    idle_states: String,
    /// The idle states the core entered in fact under each pause at the
    /// run's start (effective_idle_states), beside the configured ones.
    effective_idle_states: String,
    /// The cpuidle switch the controlled cells use (IdleControl::describe);
    /// a command without controlled cells says so.
    idle_control: String,
    /// Where the shared scenario's two copies ran, by placement
    /// (Topology::describe): "one cache: CPUs 0 and 2; two caches: none".
    placements: String,
    /// What the counts' own reads add to every counted sample, per kind of
    /// core (clocks::read_overhead).
    read_overhead: String,
    /// Other programs' load during the measuring phase, window by window
    /// (clocks::load), where the OS reports it (Linux, macOS; empty
    /// elsewhere); set once measuring ends.
    load: Vec<clocks::load::Window>,
    /// The power state when the run starts and when measuring ends (set
    /// then), where the OS reports one: see Power.
    power: [Option<Power>; 2],
}

/*
 * The contenders selected for this run, in column order, with the
 * interleaving orders that balance them.
 *
 * Contract: one contender or more (a check of one contender's change runs
 * it alone), each available on this machine, no
 * duplicates.
 */
struct Roster {
    algorithms: Vec<Algorithm>,
    /// The points measured, as ascending indices into POINTS: every point,
    /// or the subset --points / --cells names.
    points: Vec<usize>,
    /// Exact `(algorithm, point_index)` cells when `--cells` narrows a run;
    /// `None` measures every participating `(algorithm, point)` in
    /// `algorithms × points`.
    cells: Option<std::collections::BTreeSet<(Algorithm, usize)>>,
    /// Sample rounds.
    rounds: usize,
    /// The run's visits: TO_MEASURE_SPEED, or TO_CHECK_FOR_REGRESSIONS in a
    /// run `regress` starts (--for-regression-check); each cell samples in
    /// its visits of the rounds (cell_wants_sample).
    visits: &'static Visits,
    /// A nonstop cell's visit: its warm-up and its samples (NONSTOP_TRAIN,
    /// or --train's, for the settling and variance studies).
    train: Train,
    /// A nonstop cell's visits when --nonstop-visits sets them.
    nonstop_visits: Option<usize>,
    /// Multi-layout partition (`slot/total` from `--layout-slot`): when set,
    /// `after_gap` cells run only visits where `visit_idx % total == slot`, and
    /// nonstop cells shift their Williams starting order by `slot` so pooling
    /// all `0..total` layouts covers every cell across all layouts with the
    /// same total sample count.
    layout_slot: Option<(usize, usize)>,
    /// Where the run's sample sizes came from, for its samples file's
    /// `sample sizes` line.
    sample_sizes: String,
    /// The cpuidle switch the controlled cells need; without it the run
    /// measures none of them.
    idle_control: Option<IdleControl>,
}

impl Roster {
    /*
     * `points` restricts the run to those POINTS indices; without it a
     * full run measures every point and a quick run the points below
     * QUICK_BYTES and QUICK_MESSAGES. `rounds` fixes the round count
     * (positive), every cell sampled in each, else FULL_ROUNDS or
     * QUICK_ROUNDS with each cell sampled in its share of them.
     */
    fn new(
        algorithms: Vec<Algorithm>,
        quick: bool,
        points: Option<Vec<usize>>,
        rounds: Option<usize>,
        visits: &'static Visits,
        idle_control: Option<IdleControl>,
    ) -> Self {
        assert!(
            (1..=Algorithm::ALL.len()).contains(&algorithms.len()),
            "a run measures one contender or more, up to every one there is; {} were selected",
            algorithms.len()
        );
        for (index, algorithm) in algorithms.iter().enumerate() {
            assert!(
                !algorithms[..index].contains(algorithm),
                "{} was selected twice",
                algorithm.name()
            );
            if let Err(reason) = algorithm.availability() {
                panic!("{} cannot run here: {reason}", algorithm.name());
            }
        }
        // The controlled cells are measured where the bench holds the
        // switch, as the shared cells where the machine has a pair; named
        // by hand without it, they are a mistake to stop at.
        let points = points.unwrap_or_else(|| {
            (0..POINT_COUNT)
                .filter(|&index| !quick || POINTS[index].quick())
                .filter(|&index| idle_control.is_some() || !POINTS[index].use_case.controlled())
                .collect()
        });
        assert!(
            !points.is_empty() && points.windows(2).all(|w| w[0] < w[1]),
            "points ascend, without repeats"
        );
        if idle_control.is_none() {
            if let Some(&index) = points.iter().find(|&&i| POINTS[i].use_case.controlled()) {
                panic!(
                    "--points: {}{} needs the cpuidle switch (run as root; the idle control line says what is missing)",
                    POINTS[index].use_case.label_prefix(),
                    POINTS[index].label
                );
            }
        }
        let rounds = rounds.unwrap_or(if quick { QUICK_ROUNDS } else { FULL_ROUNDS });
        assert!(rounds > 0, "--rounds must be positive");
        Self {
            algorithms,
            points,
            cells: None,
            rounds,
            visits,
            train: NONSTOP_TRAIN,
            nonstop_visits: None,
            layout_slot: None,
            sample_sizes: "calibrated in this run".to_owned(),
            idle_control,
        }
    }

    /// Visits a cell of `use_case` takes in this run.
    fn visits_of(&self, use_case: UseCase) -> usize {
        match self.nonstop_visits {
            Some(n) if !use_case.after_gap() => n,
            _ => use_case.visits(self.visits),
        }
    }

    /// Whether this run measures POINTS[point_index].
    fn measures(&self, point_index: usize) -> bool {
        self.points.binary_search(&point_index).is_ok()
    }

    /// Whether this run measures `algorithm` at `POINTS[point_index]`.
    fn measures_cell(&self, algorithm: Algorithm, point_index: usize) -> bool {
        algorithm.takes_part(POINTS[point_index].use_case)
            && self.measures(point_index)
            && self
                .cells
                .as_ref()
                .is_none_or(|cells| cells.contains(&(algorithm, point_index)))
    }

    /// The point the progress line follows: the largest one-message
    /// point measured, else the largest point.
    fn progress_point(&self) -> usize {
        *self
            .points
            .iter()
            .rev()
            .find(|&&index| POINTS[index].use_case == UseCase::OneMessage)
            .unwrap_or_else(|| self.points.last().unwrap())
    }

    fn len(&self) -> usize {
        self.algorithms.len()
    }
}

/// Orders over the contenders actually measured at a point. Filtering a
/// larger design afterward can unbalance both positions and predecessors.
fn participating_orders_for(roster: &Roster, point_index: usize) -> Vec<Vec<usize>> {
    let participants: Vec<usize> = roster
        .algorithms
        .iter()
        .enumerate()
        .filter_map(|(index, &algorithm)| {
            roster
                .measures_cell(algorithm, point_index)
                .then_some(index)
        })
        .collect();
    match participants.len() {
        0 => Vec::new(),
        1 => vec![participants],
        n => williams_orders(n)
            .into_iter()
            .map(|order| order.into_iter().map(|rank| participants[rank]).collect())
            .collect(),
    }
}

/// Orders over the contenders actually called in a use case. Filtering a
/// larger design afterward can unbalance both positions and predecessors.
#[cfg(test)]
fn participating_orders(algorithms: &[Algorithm], use_case: UseCase) -> Vec<Vec<usize>> {
    let participants: Vec<usize> = algorithms
        .iter()
        .enumerate()
        .filter_map(|(index, algorithm)| algorithm.takes_part(use_case).then_some(index))
        .collect();
    match participants.len() {
        0 => Vec::new(),
        1 => vec![participants],
        n => williams_orders(n)
            .into_iter()
            .map(|order| order.into_iter().map(|rank| participants[rank]).collect())
            .collect(),
    }
}

/*
 * A Williams design on n contenders: n orders when n is even, 2n when odd.
 * Every contender takes every position equally often and every ordered
 * adjacency "Y right after X" occurs equally often.
 */
fn williams_orders(n: usize) -> Vec<Vec<usize>> {
    assert!(n >= 2, "a Williams design needs at least two contenders");
    let mut rows: Vec<Vec<usize>> = (0..n)
        .map(|start| {
            (0..n)
                .map(|k| {
                    let offset = if k % 2 == 1 { (k + 1) / 2 } else { n - k / 2 };
                    (start + offset) % n
                })
                .collect()
        })
        .collect();
    if n % 2 == 1 {
        let reversed: Vec<Vec<usize>> = rows
            .iter()
            .map(|row| row.iter().rev().copied().collect())
            .collect();
        rows.extend(reversed);
    }
    assert_orders_balanced(&rows, n);
    rows
}

/*
 * The default contenders: the fastest implementations of BLAKE3 and
 * SHA-256 on the machines this benchmark has measured. For BLAKE3 that is
 * BLAKE3-Servil, single-threaded and multithreaded. For SHA-256 neither
 * crate wins everywhere: sha2 is faster for one and two blocks (and so for
 * every batch of 64-byte messages), ring from 256 B up, so both run.
 */
const DEFAULT_CONTENDERS: [Algorithm; 4] = [
    Algorithm::Blake3ServilSt,
    Algorithm::Blake3ServilMt,
    Algorithm::Sha256,
    Algorithm::Sha256Ring,
];

/*
 * The contenders the graph shows when it opens; a click on a name shows
 * any other. Three lines, for a first view with little to untangle
 * (Zooko, September 25, 2026): the fastest BLAKE3 at every size (servil
 * mt matches servil below its threading threshold), SHA-256 ring (the
 * faster SHA-256 from 256 B up; sha2, faster below and in 64-byte
 * batches, is one click away), and the crates.io BLAKE3 most programs
 * use. A run with none of them opens with every contender shown.
 */
const SHOWN_AT_FIRST: [Algorithm; 3] = [
    Algorithm::Blake3ServilMt,
    Algorithm::Sha256Ring,
    Algorithm::Blake3,
];

/// How the user chose the contenders, for the report header.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    /// DEFAULT_CONTENDERS.
    Default,
    /// `--all`: every contender that can run here.
    All,
    /// `--contenders a,b,c`.
    Explicit,
}

const USAGE: &str = "\
bench-hashes: hash speed by input size and by messages per batch, alone
and, for the multithreaded contenders, as two programs at once

  bench-hashes                     BLAKE3-Servil st and mt
                                   and SHA-256 (sha2 and ring)
  bench-hashes --all               every contender this machine can run
  bench-hashes --contenders K,...  exactly these, in this column order
  bench-hashes --list              contenders and their availability here

Keys: blake3-servil-st, blake3-servil-mt, sha256, sha256-ring,
      blake3-official, blake3-official-mt,
      blake3-commonware-st, blake3-commonware-mt,
      sha256-commonware, sha3-256-commonware,
      sha1dc, sha256-cc, sha3-256, sha256-vg, sha3-256-vg

A run takes under a minute (the default contenders) or two (--all): every
point, to 128 MiB inputs and batches of 262144 messages, 96 rounds, each
cell sampled in a share of them.

  --quick                          seconds: inputs to 512 KiB and batches to
                                   8192 messages, 24 rounds; may misread a
                                   cell now and then; leaves SHA-1DC out of
                                   --all
  --points LABEL,...               measure only these points (labels as in the
                                   report: \"64 B\", \"8 MiB\", \"1024\" messages,
                                   \"interleaved 256\", \"continuous 64 KiB\",
                                   \"continuous batch 1024\"); with
                                   --contenders only
  --cells KEY|LABEL;...            measure only these exact (contender, point)
                                   cells (used by check's second stage)
  --rounds N                       N sample rounds (default 96; --quick 24)
  --for-regression-check           the visits a regression check's run takes
                                   (regress passes it): a cell after a gap in
                                   24 rounds, a nonstop cell in 6 (default:
                                   12 and 6, to measure speed)
  --train W_MS,S                   a nonstop visit's warm-up (ms) and samples
                                   (default 100,6), for settling and variance
                                   studies: 0,N gives settling curves
  --nonstop-visits N               a nonstop cell's visits (default 2)
  --layout-slot I/N                partition after-gap visits across N link
                                   layouts (0 <= I < N; used by record)
  --threads N                      BLAKE3-Servil mt on N threads in all, its
                                   caller among them (default: one a CPU); the
                                   results name the count
  --expect-servil COMMIT           stop before measuring unless this build's
                                   BLAKE3-Servil is BLAKE3-Servil at COMMIT (a full
                                   hash), from a clean tree: a run says what it
                                   measures, and refuses to measure anything else

  bench-hashes record [--fork DIR] [--layouts N] [--when-quiet] [--keep DIR] [ARGS...]
                                   link N (default 4) verified-distinct
                                   randomized layouts, calibrate once, run each
                                   layout's share of the 12 samples/cell (~1x
                                   wall time), pool samples, and render map.html

  bench-hashes compare OLD.tsv... -- NEW.tsv...
                                   compare runs' samples files in pairs (the
                                   i-th old with the i-th new), each cell's
                                   verdict as regress gives it, after each
                                   side's builds (as provenance prints them)
  bench-hashes provenance          this build's bench-hashes and BLAKE3-Servil
                                   commits, each with its tree's state
  bench-hashes regress [--contenders A,B] [--points P,Q | --cells SPEC] OLD_EXE... -- NEW_EXE...
                                   whether the new build is slower: pair i
                                   runs the i-th of each side (fresh
                                   layouts built by `bench-hashes check`),
                                   in alternating order; all cells judged at
                                   once; exit 0, 1 (slower), 2 (no verdict),
                                   or 3 (a side's run stopped: a crash);
                                   default scope measures every default cell;
                                   --contenders, --points, or --cells narrow
                                   the cells measured, every one judged

  bench-hashes check --fork DIR    whether a change to BLAKE3-Servil's checkout
                                   is slower than its base (CONTRIBUTING.md)
  bench-hashes build-against DIR   build against BLAKE3-Servil's checkout at DIR
  bench-hashes map DIR             draw a results folder's map again
  bench-hashes chart SAMPLES.tsv   draw a run's chart again
  bench-hashes overview OUT DIR    the overview page from every folder's run
  bench-hashes beside OUT --check KEPT --run DIR
                                   a map with the release before beside this
                                   run's, from a check's runs (src/beside.rs)
  bench-hashes b3sum ...           time b3sum builds on files (README.md)
  bench-hashes crowd               many programs at once, one a CPU (README.md)
  bench-hashes prior [--out FILE] DIR...
                                   pool historical between-layout log-ratio
                                   variance from archived paired runs on one CPU
  bench-hashes quiet [--wait]      whether the machine is quiet: ten seconds with
                                   no window busy, the gate check and regress
                                   apply (exit 0, else 2 with the reason); with
                                   --wait, until it is: for a job script to run
                                   first
  Each says its own usage when run without what it needs.
";

struct Options {
    selection: Selection,
    explicit: Vec<Algorithm>,
    points: Option<Vec<usize>>,
    cells: Option<(String, std::collections::BTreeSet<(Algorithm, usize)>)>,
    rounds: Option<usize>,
    quick: bool,
    sizes: Sizes,
    /// The file --sizes named, for the samples file's `sample sizes` line.
    sizes_file: Option<String>,
    /// BLAKE3-Servil mt's threads (--threads N; None: one a CPU).
    threads: Option<std::num::NonZeroUsize>,
    /// The run's visits: TO_CHECK_FOR_REGRESSIONS with --for-regression-check
    /// (regress passes it to the runs it starts), else TO_MEASURE_SPEED.
    visits: &'static Visits,
    /// A nonstop visit's warm-up and samples (--train W_MS,S), and a nonstop
    /// cell's visits (--nonstop-visits N): for the settling and variance studies.
    train: Train,
    nonstop_visits: Option<usize>,
    layout_slot: Option<(usize, usize)>,
}

/// How a run sizes each cell's samples. A comparison's runs share one set
/// of sizes (regress calibrates once, before its pairs), so both sides do
/// the same work a sample and no run pays a calibration of its own (about
/// 18 s of a default run's 24 at one round, i7-12700K).
enum Sizes {
    /// Calibrate, as a run on its own does.
    Calibrate,
    /// Calibrate, write each cell's size to this file, and exit.
    CalibrateOnly(std::path::PathBuf),
    /// Each cell's size as this file gives it, keyed by contender and
    /// point (a cell it lacks stops the run): no calibration, one untimed
    /// sample of each cell in its place, which warms it as calibration did.
    From(crate::Map<(String, usize), usize>),
}

/// A sizes file's first line: a file in another format is read with the
/// tools of the commit that wrote it.
const SIZES_VERSION: &str = "# bench-hashes sizes v1";

impl Sizes {
    fn read(path: &str) -> Sizes {
        let text = fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("--sizes: cannot read {path}: {error}"));
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some(SIZES_VERSION),
            "--sizes: {path} begins with {SIZES_VERSION:?}"
        );
        // A row for a point this bench lacks is another bench's (check
        // --old-bench merges both sides' sizes): skipped; a cell this run
        // measures without a size stops it below.
        Sizes::From(
            lines
                .filter(|line| !line.starts_with('#'))
                .filter_map(|line| {
                    let fields: Vec<&str> = line.split('\t').collect();
                    assert_eq!(
                        fields.len(),
                        3,
                        "--sizes: {path}: a row of contender, point, iterations: {line}"
                    );
                    Some((
                        (fields[0].to_owned(), point_if_named(fields[1])?),
                        fields[2]
                            .parse()
                            .expect("--sizes: iterations are a whole number"),
                    ))
                })
                .collect(),
        )
    }

    /// The sizes file for these cells' sizes, after its context lines.
    fn write(
        path: &std::path::Path,
        context: &[(String, String)],
        roster: &Roster,
        batch_iterations: &[Vec<usize>],
    ) {
        let mut out = format!("{SIZES_VERSION}\n");
        for (key, value) in context {
            writeln!(out, "# {key}: {value}").unwrap();
        }
        // The calibration's record (when, and of which fork): no part of
        // a cache file's key.
        writeln!(
            out,
            "## calibrated: {}; {BLAKE3_SERVIL_SOURCE_INFO}",
            utc_timestamp()
        )
        .unwrap();
        for (a, algorithm) in roster.algorithms.iter().enumerate() {
            for &p in roster
                .points
                .iter()
                .filter(|&&p| roster.measures_cell(*algorithm, p))
            {
                writeln!(
                    out,
                    "{}\t{}{}\t{}",
                    algorithm.key(),
                    POINTS[p].use_case.label_prefix(),
                    POINTS[p].label,
                    batch_iterations[a][p]
                )
                .unwrap();
            }
        }
        fs::write(path, out).unwrap_or_else(|error| {
            panic!("--calibrate-only: cannot write {}: {error}", path.display())
        });
    }
}

/*
 * The calibration cache (Zooko, October 31, 2026: calibrating took 54 s of
 * a full run's 230 on the Mac). A run that calibrates writes its sizes,
 * with what they depend on, to a file of the user's cache directory named
 * for that context; a later run in the same context takes its sizes from
 * it and calibrates nothing. A size is how many calls fill a sample, so
 * what makes one wrong is a change to what a cell does: the bench's own
 * source, its commit and clean status (a dirty tree's status fingerprints
 * its diff; the committed lock pins every contender's version). The
 * context is that, the machine (its CPU, their count and identity, the
 * OS), the power source and mode at the start, and the run's contenders, points and
 * threads; each context has a file of its own, kept, so a context that
 * comes back (battery, mains, battery) finds its sizes still there. The
 * code under test is no part of it (Zooko, October 31): a change to it
 * makes a cell faster or slower, a slower one's samples longer, which
 * costs nothing but time, and a faster one's shorter, which the run's own
 * check catches (sizes_stale): a nonstop cell whose median sample came out
 * under a quarter of its target deletes the file, so the next run
 * calibrates again.
 */
fn sizes_context(
    roster: &Roster,
    machine: &MachineMetadata,
    threads: Option<std::num::NonZeroUsize>,
) -> Vec<(String, String)> {
    [
        (
            "bench-hashes".to_owned(),
            format!("{BENCH_VERSION}; {GIT_COMMIT}; {GIT_CLEAN_STATUS}"),
        ),
        (
            "machine".to_owned(),
            format!(
                "{}; {} CPUs; {}; {}",
                machine.cpu_type, machine.cpu_count, machine.cpu_identity, machine.os_type
            ),
        ),
        (
            "power".to_owned(),
            // The source and the mode; the battery's charge changes by the
            // minute and sizes nothing.
            machine.power[0]
                .as_ref()
                .map_or("not reported".to_owned(), |p| {
                    Power {
                        battery_percent: None,
                        ..p.clone()
                    }
                    .describe()
                }),
        ),
        (
            "contenders".to_owned(),
            roster
                .algorithms
                .iter()
                .map(|a| a.key())
                .collect::<Vec<_>>()
                .join(","),
        ),
        (
            "points".to_owned(),
            roster
                .points
                .iter()
                .map(|&p| format!("{}{}", POINTS[p].use_case.label_prefix(), POINTS[p].label))
                .collect::<Vec<_>>()
                .join(","),
        ),
        (
            "threads".to_owned(),
            threads.map_or("one a CPU".to_owned(), |n| n.to_string()),
        ),
    ]
    .into_iter()
    .chain(roster.cells.as_ref().map(|cells| {
        (
            "cells".to_owned(),
            cells
                .iter()
                .map(|&(a, p)| {
                    format!(
                        "{}|{}{}",
                        a.key(),
                        POINTS[p].use_case.label_prefix(),
                        POINTS[p].label
                    )
                })
                .collect::<Vec<_>>()
                .join(";"),
        )
    }))
    .collect()
}

/// The cache file for a context: in $XDG_CACHE_HOME/bench-hashes, or
/// ~/.cache/bench-hashes (on Windows, falling back to %LOCALAPPDATA% or
/// %USERPROFILE%\.cache); None where none of those is set.
fn sizes_cache_path(context: &[(String, String)]) -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| std::path::PathBuf::from(h).join(".cache"))
        })
        .or_else(|| {
            cfg!(windows)
                .then(|| {
                    std::env::var_os("LOCALAPPDATA")
                        .filter(|v| !v.is_empty())
                        .map(std::path::PathBuf::from)
                        .or_else(|| {
                            std::env::var_os("USERPROFILE")
                                .filter(|v| !v.is_empty())
                                .map(|h| std::path::PathBuf::from(h).join(".cache"))
                        })
                })
                .flatten()
        })?;
    let text: String = context.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    let name = &blake3::hash(text.as_bytes()).to_hex()[..16];
    Some(dir.join("bench-hashes").join(format!("sizes-{name}.tsv")))
}

/// The cached sizes for a context, where a file holds them with that very
/// context.
fn cached_sizes(path: &std::path::Path, context: &[(String, String)]) -> Option<(Sizes, String)> {
    let text = fs::read_to_string(path).ok()?;
    let record = text
        .lines()
        .find_map(|l| l.strip_prefix("## calibrated: "))
        .unwrap_or("at an unrecorded time")
        .to_owned();
    let lines: Vec<&str> = text
        .lines()
        .skip(1)
        .take_while(|l| l.starts_with("# "))
        .collect();
    let wanted: Vec<String> = context.iter().map(|(k, v)| format!("# {k}: {v}")).collect();
    (lines == wanted).then(|| (Sizes::read(path.to_str().expect("a UTF-8 path")), record))
}

/// Whether a run on cached sizes found them stale: a nonstop cell,
/// sampled more than one call or batch at a time, whose median sample came
/// out under a quarter of its target (the code under test some 4 times
/// faster than when the sizes were calibrated). A calibration's own cells
/// reach half their target (Mac jobs 1786 and 1791: the least 0.49 and
/// 0.67), so a quarter leaves a margin of two. A sample after a gap sums
/// calls each timed after its gap, whose length bears on nothing but the
/// run's time.
fn sizes_stale(roster: &Roster, samples: &RunSamples, iterations: &[Vec<usize>]) -> Option<String> {
    for a in 0..roster.len() {
        for &p in &roster.points {
            let cell = &samples.solo[a][p];
            if cell.is_empty() || iterations[a][p] <= 1 || POINTS[p].use_case.after_gap() {
                continue;
            }
            let mut ns: Vec<u64> = cell.iter().map(|m| m.ns).collect();
            ns.sort_unstable();
            let target = TARGET_SAMPLE_NS;
            let median = u128::from(ns[ns.len() / 2]);
            if median * 4 < target || median > target * 4 {
                return Some(format!(
                    "{} {}{}: median sample {} ns, target {target} ns, a quarter to four times it",
                    roster.algorithms[a].key(),
                    POINTS[p].use_case.label_prefix(),
                    POINTS[p].label,
                    ns[ns.len() / 2]
                ));
            }
        }
    }
    None
}

/// A build's provenance in one line: bench-hashes' commit and BLAKE3
/// servil's, each with its tree's state (`clean`, or a dirty tree's
/// fingerprint), as the build records them (`servil_info` is
/// BLAKE3_SERVIL_SOURCE_INFO, or "" where a run measured no servil).
/// `compare` and `regress` print each side's, and `build-against` names
/// its executable's directory after it (`bench-hashes provenance`).
fn provenance(bench_commit: &str, bench_status: &str, servil_info: &str) -> String {
    let servil = match servil_info
        .split("; ")
        .find_map(|f| f.strip_prefix("commit "))
    {
        Some(commit) => format!(
            "servil {} {}",
            &commit[..12],
            servil_info
                .rsplit("; ")
                .next()
                .expect("a status after the commit")
        ),
        None => "no servil".to_owned(),
    };
    format!("bench {} {bench_status}; {servil}", &bench_commit[..12])
}

/// Stops unless `info` (this build's BLAKE3_SERVIL_SOURCE_INFO) names the
/// fork at `commit` from a clean tree: `--expect-servil`.
fn expect_servil(commit: &str, info: &str) {
    assert!(
        commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
        "--expect-servil takes a full 40-hex commit, not {commit:?}"
    );
    let named = info
        .split("; ")
        .any(|field| field == format!("commit {commit}"));
    let clean = info.split("; ").any(|field| field == "clean");
    assert!(
        named && clean,
        "--expect-servil {commit}: this build's BLAKE3-Servil is not that commit from a clean tree; it is: {info}\n\
         (build against a checkout with `bench-hashes build-against DIR`; a `--config` patch Cargo leaves unused builds the pin)"
    );
}

fn parse_arguments() -> Options {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();

    /* --quick may accompany any selection. */
    let mut take_flag = |flag: &str| {
        arguments
            .iter()
            .position(|argument| argument == flag)
            .map(|index| {
                arguments.remove(index);
            })
            .is_some()
    };
    let quick = take_flag("--quick");
    let for_check = take_flag("--for-regression-check");

    /* --points LIST and --rounds N narrow a --contenders run. */
    let mut take_value = |flag: &str| {
        arguments
            .iter()
            .position(|argument| argument == flag)
            .map(|index| {
                assert!(
                    index + 1 < arguments.len(),
                    "{flag} needs a value\n\n{USAGE}"
                );
                let value = arguments[index + 1].clone();
                arguments.drain(index..=index + 1);
                value
            })
    };
    let cells_spec = take_value("--cells");
    let points = take_value("--points").map(|list| {
        let mut indices: Vec<usize> = list.split(',').map(point_named).collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    });
    let rounds =
        take_value("--rounds").map(|n| n.parse::<usize>().expect("--rounds takes a whole number"));
    let visits: &'static Visits = if for_check {
        &TO_CHECK_FOR_REGRESSIONS
    } else {
        &TO_MEASURE_SPEED
    };
    /* --train W_MS,S and --nonstop-visits N: the settling and variance studies. */
    let train = take_value("--train").map_or(NONSTOP_TRAIN, |value| {
        let (warm, samples) = value
            .split_once(',')
            .expect("--train takes W_MS,S: a warm-up in ms and samples a visit");
        Train {
            warm_ns: warm.parse::<u64>().expect("--train's warm-up: whole ms") * 1_000_000,
            samples: samples
                .parse::<usize>()
                .expect("--train's samples: a whole number"),
        }
    });
    assert!(
        train.samples > 0,
        "--train takes one sample a visit or more"
    );
    let nonstop_visits = take_value("--nonstop-visits").map(|n| {
        n.parse::<usize>()
            .expect("--nonstop-visits takes a whole number")
    });
    assert!(
        nonstop_visits != Some(0),
        "--nonstop-visits takes one visit or more"
    );
    let layout_slot = take_value("--layout-slot").map(|spec| parse_layout_slot(&spec));
    /* --threads N: BLAKE3-Servil mt's pool, N threads in all (its caller among them). */
    let threads = take_value("--threads").map(|n| {
        n.parse::<std::num::NonZeroUsize>()
            .expect("--threads takes a whole number above 0")
    });
    /* --expect-servil COMMIT: this build's servil is BLAKE3-Servil at COMMIT,
    clean, or nothing is measured (a Cargo patch that goes unused builds the
    pin instead, and says so only in a warning: BLAKE3 #125, October 27). */
    if let Some(commit) = take_value("--expect-servil") {
        expect_servil(&commit, BLAKE3_SERVIL_SOURCE_INFO);
    }
    /* --calibrate-only PATH or --sizes PATH may accompany any selection. */
    let sizes_file = take_value("--sizes");
    let sizes = match (take_value("--calibrate-only"), &sizes_file) {
        (None, None) => Sizes::Calibrate,
        (Some(path), None) => Sizes::CalibrateOnly(path.into()),
        (None, Some(path)) => Sizes::read(path),
        (Some(_), Some(_)) => {
            panic!("--calibrate-only writes sizes and --sizes reads them; take one\n\n{USAGE}")
        }
    };

    let (selection, explicit, points, cells) = if let Some(spec) = cells_spec {
        assert!(
            arguments.is_empty() && points.is_none() && !quick,
            "--cells stands in place of --contenders, --points, --all, --quick and --list\n\n{USAGE}"
        );
        let (algorithms, point_indices, cell_set) = parse_cells(&spec);
        (
            Selection::Explicit,
            algorithms,
            Some(point_indices),
            Some((spec, cell_set)),
        )
    } else {
        let (selection, explicit) = parse_selection(&arguments);
        assert!(
            (points.is_none() && rounds.is_none()) || selection == Selection::Explicit,
            "--points and --rounds narrow a --contenders run\n\n{USAGE}"
        );
        (selection, explicit, points, None)
    };
    Options {
        selection,
        explicit,
        points,
        cells,
        rounds,
        quick,
        sizes,
        threads,
        visits,
        train,
        nonstop_visits,
        layout_slot,
        sizes_file,
    }
}

/// Parse `--layout-slot SLOT/TOTAL` (`0 <= SLOT < TOTAL`, `TOTAL >= 1`).
fn parse_layout_slot(spec: &str) -> (usize, usize) {
    let (slot_s, total_s) = spec
        .split_once('/')
        .unwrap_or_else(|| panic!("--layout-slot takes SLOT/TOTAL, got {spec:?}"));
    let slot: usize = slot_s
        .parse()
        .unwrap_or_else(|_| panic!("--layout-slot SLOT must be an integer, got {spec:?}"));
    let total: usize = total_s
        .parse()
        .unwrap_or_else(|_| panic!("--layout-slot TOTAL must be an integer, got {spec:?}"));
    assert!(
        total > 0 && slot < total,
        "--layout-slot requires 0 <= SLOT < TOTAL (TOTAL > 0), got {spec:?}"
    );
    (slot, total)
}

/// Whether layout slot `layout_slot` executes visit `visit_idx` of a cell.
/// `after_gap` cells partition their 12 visits evenly across layouts; nonstop
/// cells run every scheduled visit in every layout (with per-layout sample
/// count scaled by `record`).
fn layout_slot_takes_visit(
    layout_slot: Option<(usize, usize)>,
    after_gap: bool,
    visit_idx: usize,
) -> bool {
    match layout_slot {
        Some((slot, total)) if after_gap => visit_idx % total == slot,
        _ => true,
    }
}

/// Williams-order index for visit `visit_idx` under `layout_slot`: nonstop
/// cells shift their starting order by `slot` so different layouts start from
/// different algorithm permutations.
fn layout_slot_order_index(
    layout_slot: Option<(usize, usize)>,
    after_gap: bool,
    visit_idx: usize,
) -> usize {
    match layout_slot {
        Some((slot, _)) if !after_gap => visit_idx + slot,
        _ => visit_idx,
    }
}

/// `bench-hashes quiet [--wait]`: the machine-quiet gate `check` and
/// `regress` apply before they measure (clocks::load::quiet_for, ten
/// seconds), as a command of its own, so a job runner or a script asks the
/// same rule instead of carrying a copy of it.
fn quiet(arguments: &[String]) {
    match arguments {
        [] => match clocks::load::quiet_for(10) {
            Ok(()) => println!("quiet"),
            Err(reason) => {
                println!("busy: {reason}");
                exit_with(2);
            }
        },
        [flag] if flag == "--wait" => match clocks::load::wait_until_quiet() {
            Ok(()) => println!("quiet"),
            Err(reason) => {
                println!("unavailable: {reason}");
                exit_with(2);
            }
        },
        _ => panic!("usage: bench-hashes quiet [--wait]"),
    }
}

/*
 * The point a `--points` name names: a label's prefix names its use cases
 * ("interleaved 256", "idle 16", "continuous batch 1024"), the longest
 * prefix that matches, the plain label the calls after other work.
 */
fn point_named(name: &str) -> usize {
    point_if_named(name).unwrap_or_else(|| {
        let (prefix, _) = prefix_and_label(name.trim());
        let labels: Vec<String> = POINTS
            .iter()
            .filter(|point| point.use_case.label_prefix() == prefix)
            .map(|point| format!("{prefix}{}", point.label))
            .collect();
        panic!(
            "--points: no point {name:?}; the points named so are {}",
            labels.join(", ")
        )
    })
}

/// A `--points` name's use-case prefix (the longest that matches) and the
/// label after it.
fn prefix_and_label(name: &str) -> (&'static str, &str) {
    UseCase::ALL
        .into_iter()
        .map(UseCase::label_prefix)
        .filter(|prefix| name.starts_with(prefix))
        .max_by_key(|prefix| prefix.len())
        .map(|prefix| (prefix, &name[prefix.len()..]))
        .expect("the plain prefix matches every label")
}

/// The point a `--points` name names, or None where this bench has no
/// such point (a sizes file written beside another bench, for a cell this
/// one lacks: check --old-bench).
fn point_if_named(name: &str) -> Option<usize> {
    let name = name.trim();
    let (prefix, label) = prefix_and_label(name);
    POINTS
        .iter()
        .position(|point| point.label == label && point.use_case.label_prefix() == prefix)
}

/// Parse `--cells KEY|POINT;...` into ascending unique algorithms, ascending
/// unique POINTS indices, and the exact `(algorithm, point_index)` set.
fn parse_cells(
    spec: &str,
) -> (
    Vec<Algorithm>,
    Vec<usize>,
    std::collections::BTreeSet<(Algorithm, usize)>,
) {
    let mut cell_set = std::collections::BTreeSet::new();
    for entry in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (key, label) = entry
            .split_once('|')
            .unwrap_or_else(|| panic!("--cells: expected KEY|POINT, got {entry:?}\n\n{USAGE}"));
        let algorithm = Algorithm::ALL
            .into_iter()
            .find(|a| a.key() == key.trim())
            .unwrap_or_else(|| {
                eprintln!("unknown contender {key:?}\n\n{USAGE}");
                exit_with(2);
            });
        let point = point_named(label);
        assert!(
            algorithm.takes_part(POINTS[point].use_case),
            "--cells: {} does not take part in {}{}",
            algorithm.key(),
            POINTS[point].use_case.label_prefix(),
            POINTS[point].label
        );
        cell_set.insert((algorithm, point));
    }
    assert!(
        !cell_set.is_empty(),
        "--cells needs at least one cell\n\n{USAGE}"
    );
    let algorithms: Vec<Algorithm> = Algorithm::ALL
        .into_iter()
        .filter(|a| cell_set.iter().any(|&(ca, _)| ca == *a))
        .collect();
    let mut points: Vec<usize> = cell_set.iter().map(|&(_, p)| p).collect();
    points.sort_unstable();
    points.dedup();
    (algorithms, points, cell_set)
}

fn parse_selection(arguments: &[String]) -> (Selection, Vec<Algorithm>) {
    match arguments {
        [] => (Selection::Default, Vec::new()),
        [flag] if flag == "--all" => (Selection::All, Vec::new()),
        [flag] if flag == "--list" => {
            for algorithm in Algorithm::ALL {
                let status = match algorithm.availability() {
                    Ok(()) => "available".to_owned(),
                    Err(reason) => format!("unavailable: {reason}"),
                };
                println!(
                    "  {:<20} {:<22} {status}",
                    algorithm.key(),
                    algorithm.name()
                );
            }
            exit_with(0);
        }
        [flag, keys] if flag == "--contenders" => {
            let algorithms = keys
                .split(',')
                .map(|key| {
                    Algorithm::ALL
                        .into_iter()
                        .find(|algorithm| algorithm.key() == key.trim())
                        .unwrap_or_else(|| {
                            eprintln!("unknown contender {key:?}\n\n{USAGE}");
                            exit_with(2);
                        })
                })
                .collect();
            (Selection::Explicit, algorithms)
        }
        [flag] if flag == "--help" || flag == "-h" => {
            print!("{USAGE}");
            exit_with(0);
        }
        _ => {
            eprint!("{USAGE}");
            exit_with(2);
        }
    }
}

/// Hash maps and sets with one fixed seed, in place of std's per-process
/// random one: a run's tables, their growth and their iteration order, are
/// the same in every run, so neither a measurement nor its report differs
/// by a draw. Every map in the bench is one of these (the test
/// `every_map_is_seeded` keeps it so).
pub(crate) type Map<K, V> = std::collections::HashMap<K, V, Seeded>;
pub(crate) type Set<K> = std::collections::HashSet<K, Seeded>;

#[derive(Clone, Copy, Default)]
pub(crate) struct Seeded;

/// Deterministic 64-bit hasher using 128-bit multiply-xor mixing over 8-byte
/// chunks so map layouts stay reproducible across runs without external crates.
#[derive(Clone, Copy)]
pub(crate) struct SeededHasher {
    state: u64,
}

impl SeededHasher {
    const SEED: u64 = 0x6A09_E667_F3BC_C908;
    const K0: u64 = 0xA076_1D64_78BD_642F;
    const K1: u64 = 0xE703_7ED1_A0B4_28DB;

    #[inline]
    fn mix(a: u64, b: u64) -> u64 {
        let wide = u128::from(a).wrapping_mul(u128::from(b));
        (wide as u64) ^ ((wide >> 64) as u64)
    }
}

impl std::hash::Hasher for SeededHasher {
    #[inline]
    fn finish(&self) -> u64 {
        Self::mix(self.state ^ Self::K0, Self::K1)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut state = Self::mix(self.state ^ (bytes.len() as u64), Self::K0);
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            let word = u64::from_le_bytes(chunk.try_into().unwrap());
            state = Self::mix(state ^ word, Self::K1);
        }
        let tail = chunks.remainder();
        if !tail.is_empty() {
            let mut buf = [0u8; 8];
            buf[..tail.len()].copy_from_slice(tail);
            state = Self::mix(state ^ u64::from_le_bytes(buf), Self::K1);
        }
        self.state = state;
    }
}

impl std::hash::BuildHasher for Seeded {
    type Hasher = SeededHasher;
    fn build_hasher(&self) -> SeededHasher {
        SeededHasher {
            state: SeededHasher::SEED,
        }
    }
}

fn main() {
    #[cfg(windows)]
    if check::is_keeping_linker() {
        std::process::exit(check::run_keeping_linker());
    }
    // Before any thread exists: threads and child processes keep the CPUs
    // and the memory policy they were made with.
    keep_to_one_memory_node();
    // Once per process, before any other call: blake3-servil's contract.
    blake3_servil::initialize();
    // The pauses before calls land when asked (clocks::tight_timers; the
    // pool's threads, made later, inherit it).
    clocks::tight_timers();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("compare") {
        return compare_command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("provenance") {
        assert!(arguments.len() == 1, "usage: bench-hashes provenance");
        println!(
            "{}",
            provenance(GIT_COMMIT, GIT_CLEAN_STATUS, BLAKE3_SERVIL_SOURCE_INFO)
        );
        return;
    }
    if arguments.first().map(String::as_str) == Some("pipeline-lifecycle") {
        if arguments.get(1).map(String::as_str) == Some("--check") {
            assert!(
                arguments.len() == 2,
                "usage: bench-hashes pipeline-lifecycle [--check]"
            );
            return;
        }
        assert!(
            arguments.len() == 1,
            "usage: bench-hashes pipeline-lifecycle [--check]"
        );
        blake3_servil::initialize_multithreaded(None);
        pipeline::cold_lifecycle_probe();
        return;
    }
    if arguments.first().map(String::as_str) == Some("check") {
        exit_with(check::command(&arguments[1..]));
    }
    if arguments.first().map(String::as_str) == Some("build-against") {
        exit_with(check::build_against_command(&arguments[1..]));
    }
    if arguments.first().map(String::as_str) == Some("record") {
        exit_with(check::record_command(&arguments[1..]));
    }
    if arguments.first().map(String::as_str) == Some("regress") {
        exit_with(regress_command(&arguments[1..]));
    }
    if arguments.first().map(String::as_str) == Some("b3sum") {
        return b3sum::command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("crowd") {
        return crowd::command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("prior") {
        return prior::command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("quiet") {
        return quiet(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("chart") {
        return chart::command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("beside") {
        return beside::command(&arguments[1..]);
    }
    if arguments.first().map(String::as_str) == Some("overview") {
        overview::command(&arguments[1..]);
        return;
    }
    if arguments.first().map(String::as_str) == Some("map") {
        return map::command(&arguments[1..]);
    }
    let Options {
        selection,
        explicit,
        points,
        cells,
        rounds,
        quick,
        sizes,
        threads,
        visits,
        train,
        nonstop_visits,
        layout_slot,
        sizes_file,
    } = parse_arguments();
    let mut machine = machine_metadata();

    let (algorithms, selection_note) = match selection {
        Selection::Default => (
            DEFAULT_CONTENDERS.to_vec(),
            String::from("the default contenders"),
        ),
        Selection::All => (
            /* SHA-1DC, the slowest by far, runs in quick runs only when named. */
            Algorithm::ALL
                .into_iter()
                .filter(|algorithm| algorithm.availability().is_ok())
                .filter(|&algorithm| !quick || algorithm != Algorithm::Sha1Dc)
                .collect(),
            String::from("every contender available on this machine"),
        ),
        Selection::Explicit => match &cells {
            Some((spec, _)) => (explicit, format!("--cells {spec}")),
            None => {
                let keys = explicit
                    .iter()
                    .map(|algorithm| algorithm.key())
                    .collect::<Vec<_>>()
                    .join(",");
                (explicit, format!("--contenders {keys}"))
            }
        },
    };
    // The thread count is the run's, so its contenders' note names it.
    let selection_note = match threads {
        Some(n) => format!("{selection_note}; --threads {n}"),
        None => selection_note,
    };
    // A run measured another way than the frozen one says so (the settling
    // and variance studies: --train, --nonstop-visits).
    let selection_note = if train != NONSTOP_TRAIN || nonstop_visits.is_some() {
        format!(
            "{selection_note}; nonstop visits: {} ms warm-up, {} samples a visit{}",
            train.warm_ns / 1_000_000,
            train.samples,
            nonstop_visits.map_or(String::new(), |n| format!(", {n} visits a cell"))
        )
    } else {
        selection_note
    };
    // A program that calls BLAKE3-Servil's multithreaded entry points or its
    // queue starts their threads once, first: BLAKE3-Servil's contract.
    if algorithms.contains(&Algorithm::Blake3ServilMt) {
        blake3_servil::initialize_multithreaded(threads);
    }
    let idle_control = IdleControl::detect(std::path::Path::new("/sys/devices/system/cpu"));
    machine.idle_control = IdleControl::describe(idle_control.as_ref());
    let mut roster = Roster::new(algorithms, quick, points, rounds, visits, idle_control);
    roster.cells = cells.map(|(_, set)| set);
    roster.train = train;
    roster.nonstop_visits = nonstop_visits;
    roster.layout_slot = layout_slot;
    // Sizes from the cache where a calibration in this very context left
    // them (sizes_context); a run given --sizes or --calibrate-only does
    // as it is told.
    let context = sizes_context(&roster, &machine, threads);
    let cache = matches!(sizes, Sizes::Calibrate)
        .then(|| sizes_cache_path(&context))
        .flatten();
    let cached = cache
        .as_deref()
        .and_then(|path| cached_sizes(path, &context));
    let from_cache = cached.is_some();
    let cache_name = cache
        .as_deref()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
    roster.sample_sizes = match (&cached, &sizes_file, &cache_name) {
        (Some((_, record)), _, Some(name)) => {
            format!("from the calibration cache ({name}), calibrated {record}")
        }
        (None, Some(file), _) => format!("from {file} (--sizes)"),
        (None, None, Some(name)) => format!("calibrated in this run, cached as {name}"),
        _ => "calibrated in this run".to_owned(),
    };
    let sizes = cached.map_or(sizes, |(sizes, _)| sizes);
    let (results, samples, load, iterations) = measure_all(&roster, &sizes);
    if let Some(path) = &cache {
        if from_cache {
            if let Some(why) = sizes_stale(&roster, &samples, &iterations) {
                eprintln!("bench-hashes: the cached sample sizes ran short ({why}); the next run calibrates again");
                let _ = fs::remove_file(path);
            }
        } else {
            fs::create_dir_all(path.parent().unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            // Written whole, then renamed into place: a run reading the
            // cache meanwhile finds the file complete or absent.
            let part = path.with_extension(format!("part{}", std::process::id()));
            Sizes::write(&part, &context, &roster, &iterations);
            fs::rename(&part, path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
    machine.load = load;
    machine.power[1] = Power::read();

    let text = generate_text(&roster, &results, &machine, &selection_note);
    print!("{text}");

    let directory = output_directory(&machine);

    fs::create_dir_all(&directory).unwrap_or_else(|error| {
        panic!(
            "failed to create output directory {}: {error}",
            directory.display(),
        )
    });

    let stem = "bench-hashes";
    let text_path = directory.join(format!("{stem}.result.txt"));
    let samples_path = directory.join(format!("{stem}.samples.tsv"));
    let samples = generate_samples_tsv(&roster, &samples, &machine, &selection_note);
    fs::write(&samples_path, &samples)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", samples_path.display()));

    fs::write(&text_path, &text)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", text_path.display()));

    println!("# Data results (text) are in \"{}\" .", text_path.display(),);
    println!("# Samples (TSV) are in \"{}\" .", samples_path.display());
    map::write(&directory, None);
    overview::refresh(&directory);
    let chart_path = directory.join(format!("{stem}.chart.svg"));
    match chart::from_samples(samples_path.to_str().expect("a path in UTF-8")) {
        Some(chart) => {
            fs::write(&chart_path, chart).unwrap_or_else(|error| {
                panic!("failed to write {}: {error}", chart_path.display())
            });
            println!("# Speed chart (SVG) is in \"{}\" .", chart_path.display());
        }
        None => {
            // A quick run has no 128 MiB cells: no chart, and none left from an older run.
            if chart_path.exists() {
                fs::remove_file(&chart_path).unwrap_or_else(|error| {
                    panic!("failed to remove stale {}: {error}", chart_path.display())
                });
            }
        }
    }
}

/*
 * The orders must place every contender in every position equally often
 * and realise every ordered adjacency equally often. This is what lets a
 * handful of orders stand in for all permutations.
 */
fn assert_orders_balanced(rows: &[Vec<usize>], n: usize) {
    assert_eq!(
        rows.len() % n,
        0,
        "the order count must be a multiple of the contender count"
    );
    let per_position = rows.len() / n;
    let per_adjacency = rows.len() / n;

    let mut positions = vec![vec![0usize; n]; n];
    let mut adjacencies = vec![vec![0usize; n]; n];

    for order in rows {
        assert_eq!(order.len(), n);
        for (position, &algorithm) in order.iter().enumerate() {
            positions[algorithm][position] += 1;
            if position > 0 {
                adjacencies[order[position - 1]][algorithm] += 1;
            }
        }
    }

    for algorithm in 0..n {
        for position in 0..n {
            assert_eq!(
                positions[algorithm][position], per_position,
                "contender {algorithm} must take position {position} {per_position} time(s) across the orders"
            );
        }
        for follower in 0..n {
            let expected = if follower == algorithm {
                0
            } else {
                per_adjacency
            };
            assert_eq!(
                adjacencies[algorithm][follower], expected,
                "contender {follower} must run right after {algorithm} {expected} time(s) across the orders"
            );
        }
    }
}

fn measure_all(
    roster: &Roster,
    sizes: &Sizes,
) -> (
    Results,
    RunSamples,
    Vec<clocks::load::Window>,
    Vec<Vec<usize>>,
) {
    /* Inputs for the points measured; an empty buffer stands in for the rest. */
    /*
     * The bytes are irrelevant to every contender's speed, so each point
     * hashes a prefix of one buffer, written once (every page backed by
     * memory of its own); the second copy in a duo sample hashes a prefix
     * of a second buffer, so two copies share no cache lines, for the use
     * cases measured with two copies alone. (A buffer per point held 3.3 GB
     * in a full run.)
     */
    let largest = |wanted: &dyn Fn(usize) -> bool| {
        (0..POINT_COUNT)
            .filter(|&index| roster.measures(index) && wanted(index))
            .map(|index| input_len(POINTS[index]))
            .max()
            .unwrap_or(0)
    };
    let own = make_input_seeded(largest(&|_| true), 0);
    let other = make_input_seeded(
        largest(&|index| {
            roster.algorithms.iter().any(|&a| {
                roster.measures_cell(a, index)
                    && Placement::ALL
                        .into_iter()
                        .any(|pl| Scenario::Shared(pl).measures(a, POINTS[index].use_case))
            })
        }),
        1,
    );
    let prefixes = |buffer: &[u8]| -> Vec<std::ops::Range<usize>> {
        (0..POINT_COUNT)
            .map(|index| {
                if roster.measures(index) && input_len(POINTS[index]) <= buffer.len() {
                    0..input_len(POINTS[index])
                } else {
                    0..0
                }
            })
            .collect()
    };
    /* A point in blocks reads its prefix of an aligned copy (block_copy),
     * or a dedicated zero-padded copy when a single message or collection
     * item ends mid-block (as `Blocks<'a>` requires at construction time). */
    let block_bytes =
        |buffer: &[u8]| largest(&|index| POINTS[index].use_case.in_blocks()).min(buffer.len());
    let (own_batches, own_at) = block_copy(&own[..block_bytes(&own)]);
    let (other_batches, other_at) = block_copy(&other[..block_bytes(&other)]);
    let own_ranges = prefixes(&own);
    let other_ranges = prefixes(&other);
    let own_padded: Vec<Option<(Vec<u8>, usize)>> = own_ranges
        .iter()
        .enumerate()
        .map(|(index, range)| {
            (point_needs_zero_padded_copy(POINTS[index]) && !range.is_empty())
                .then(|| zero_padded_point_copy(POINTS[index], &own[range.clone()]))
        })
        .collect();
    let other_padded: Vec<Option<(Vec<u8>, usize)>> = other_ranges
        .iter()
        .enumerate()
        .map(|(index, range)| {
            (point_needs_zero_padded_copy(POINTS[index]) && !range.is_empty())
                .then(|| zero_padded_point_copy(POINTS[index], &other[range.clone()]))
        })
        .collect();
    let inputs: Vec<&[u8]> = own_ranges
        .into_iter()
        .enumerate()
        .map(|(index, range)| {
            if let Some((ref buf, at)) = own_padded[index] {
                &buf[at..at + range.len()]
            } else if POINTS[index].use_case.in_blocks() && !range.is_empty() {
                &own_batches[own_at..][range]
            } else {
                &own[range]
            }
        })
        .collect();
    let duo_inputs: Vec<&[u8]> = other_ranges
        .into_iter()
        .enumerate()
        .map(|(index, range)| {
            if let Some((ref buf, at)) = other_padded[index] {
                &buf[at..at + range.len()]
            } else if POINTS[index].use_case.in_blocks() && !range.is_empty() {
                &other_batches[other_at..][range]
            } else {
                &other[range]
            }
        })
        .collect();
    let mut progress = Progress::new(roster);
    let duo = Duo::new();

    /*
     * Each algorithm/point combination gets its own calibrated iteration
     * count so that timed blocks have approximately equal durations.
     * The digest checks have already called each contender at every point.
     * Startup and calibration both happen before the timed samples.
     */
    let empty = || -> Samples {
        (0..roster.len())
            .map(|_| {
                (0..POINT_COUNT)
                    .map(|_| Vec::with_capacity(2 * roster.rounds))
                    .collect()
            })
            .collect()
    };
    let mut samples = RunSamples {
        solo: empty(),
        shared: std::array::from_fn(|_| empty()),
        solo_started_ns: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
        shared_started_ns: std::array::from_fn(|_| {
            vec![vec![Vec::new(); POINT_COUNT]; roster.len()]
        }),
        solo_cpu_ns: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
        solo_energy_nj: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
        solo_counts: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
        shared_counts: std::array::from_fn(|_| vec![vec![Vec::new(); POINT_COUNT]; roster.len()]),
        solo_cpu: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
        shared_cpu: std::array::from_fn(|_| vec![vec![Vec::new(); POINT_COUNT]; roster.len()]),
    };
    let mut batch_iterations: Vec<Vec<usize>> = vec![vec![1usize; POINT_COUNT]; roster.len()];
    let point_orders: Vec<_> = (0..POINT_COUNT)
        .map(|point_index| participating_orders_for(roster, point_index))
        .collect();
    /* Other programs' load: clocks reads it between samples, by itself. */
    clocks::load::tick();
    let measuring_from_ns = clocks::load::now_ns();
    let mut visits = vec![0usize; POINT_COUNT];

    /*
     * Each way of calling in a phase of its own, calibrated and sampled
     * apart: the OS sets a core's clock from its recent use, so neighbours
     * that call differently move a cell's clock. In one set of rounds with
     * the calls after a gap, the nonstop cells ran near 3.0 GHz where alone
     * they ran near 4.4 (SHA-256's 1 KiB messages 0.51 against 0.36 ns/B;
     * Mac jobs 738-739, September 28, 2026); beside the calls after other
     * work, the large calls after idling ran at 3.8-4.0 GHz where alone they
     * ran at 4.4 (SHA-256 ring 32 MiB 0.327 against 0.291 ns/B; jobs 818-819,
     * September 30). A program that hashes one input after another does not
     * sleep between them, and one that idles between calls mostly sleeps.
     */
    // Each way of calling its own set of rounds (the brief pause and the
    // long one apart too: a core's clock after 20 μs differs from after 5 ms).
    for pattern in PATTERNS {
        progress.phase("calibrating");

        for (point_index, point) in POINTS.iter().enumerate() {
            for algorithm_index in 0..roster.len() {
                let algorithm = roster.algorithms[algorithm_index];
                if roster.measures_cell(algorithm, point_index)
                    && point.use_case.pattern_key() == pattern
                    && lent_twin(roster, algorithm, point_index).is_none()
                {
                    if let Sizes::From(given) = sizes {
                        let iterations = *given
                            .get(&(algorithm.key().to_owned(), point_index))
                            .unwrap_or_else(|| {
                                panic!(
                                    "--sizes: no size for {} at {}{}",
                                    algorithm.key(),
                                    point.use_case.label_prefix(),
                                    point.label
                                )
                            });
                        // One untimed sample warms the cell, as calibration did;
                        // for a cell after gaps, one call (its calls meet a cold
                        // machine by design, and each takes a gap).
                        take_sample(
                            algorithm,
                            inputs[point_index],
                            *point,
                            if point.use_case.after_gap() {
                                1
                            } else {
                                iterations
                            },
                        );
                        batch_iterations[algorithm_index][point_index] = iterations;
                        continue;
                    }
                    let (iterations, per_iteration_ns) =
                        calibrate_batch(algorithm, inputs[point_index], *point);
                    /*
                     * A synchronous cell's sample: calls after the gap summing
                     * about GAP_SAMPLE_NS (one at least), from calls timed
                     * after the gap (sized from their time back to back, a
                     * 64-byte call's sample summed about 50 calls, each after
                     * its own 1 ms gap, where 7 fill it).
                     */
                    batch_iterations[algorithm_index][point_index] = if point.use_case.after_gap() {
                        let input = inputs[point_index];
                        let timed =
                            take_sample(algorithm, input, *point, CALIBRATION_GAPS as usize);
                        let per_call_ns =
                            u128::from(timed.elapsed_ns) / u128::from(CALIBRATION_GAPS);
                        GAP_SAMPLE_NS.div_ceil(per_call_ns.max(per_iteration_ns).max(1)) as usize
                    } else {
                        iterations
                    };
                }
            }
        }

        if let Sizes::CalibrateOnly(path) = sizes {
            if pattern == PATTERNS[PATTERNS.len() - 1] {
                twins_take_their_sizes(roster, &mut batch_iterations);
                Sizes::write(path, &[], roster, &batch_iterations);
                exit_with(0);
            }
            continue;
        }

        /*
         * No warm-up phase. Calibration has just run every contender at every
         * size, and a cold-start cost that survived it would be one sample
         * among the rounds, which the median drops. A separate warm-up would
         * change nothing measurable and cost a minute of run time.
         */

        /*
         * Point order rotates by round. All participating contenders sample
         * each selected visit, and every visit advances the Williams order.
         * Default sample counts complete the design; explicit --rounds
         * samples every round. No contender skips a position because its
         * calibrated call is slower.
         */
        if !pattern_has_selected_work(roster, &point_orders, pattern) {
            continue;
        }

        progress.phase(match pattern {
            "nonstop" => "measuring one after another",
            "receiving" => "measuring receive and hash",
            "busy" => "measuring after other work",
            "brief" => "measuring after a brief idle",
            "controlled" => "measuring after idling, deep states off",
            _ => "measuring after idling",
        });
        // The controlled cells' rounds run with the deep states off; the
        // guard restores every changed file at the end of the phase (or on
        // unwind in Drop) and reports any restore failure.
        let deep_states_off = (pattern == "controlled")
            .then(|| roster.idle_control.as_ref().map(IdleControl::apply))
            .flatten();

        for round in 0..roster.rounds {
            progress.round(round, &samples.solo);
            clocks::load::tick();

            for point_offset in 0..roster.points.len() {
                let size_index = roster.points[(point_offset + round) % roster.points.len()];
                let point = POINTS[size_index];
                let orders = &point_orders[size_index];
                if point.use_case.pattern_key() != pattern
                    || orders.is_empty()
                    || !cell_wants_sample(
                        round + size_index,
                        roster.rounds,
                        roster.visits_of(point.use_case),
                    )
                {
                    continue;
                }
                let visit_idx = visits[size_index];
                visits[size_index] += 1;
                if !layout_slot_takes_visit(
                    roster.layout_slot,
                    point.use_case.after_gap(),
                    visit_idx,
                ) {
                    continue;
                }
                let order_idx = layout_slot_order_index(
                    roster.layout_slot,
                    point.use_case.after_gap(),
                    visit_idx,
                );
                let algorithm_order = &orders[order_idx % orders.len()];

                let input = inputs[size_index];

                for &algorithm_index in algorithm_order {
                    let algorithm = roster.algorithms[algorithm_index];
                    // Measured as its lent twin (copied below).
                    if lent_twin(roster, algorithm, size_index).is_some() {
                        continue;
                    }
                    let iterations = batch_iterations[algorithm_index][size_index];
                    /* A call after a gap: one sample; a nonstop cell: its train. */
                    let train = if point.use_case.after_gap() {
                        Train {
                            warm_ns: 0,
                            samples: 1,
                        }
                    } else {
                        roster.train
                    };

                    /* The solo samples: this thread runs the batches, alone. */
                    clocks::load::tick();
                    warm_up(algorithm, input, point, iterations, train.warm_ns);
                    let solo: Vec<DuoCopy> = (0..train.samples)
                        .map(|_| {
                            clocks::load::tick();
                            take_sample(algorithm, input, point, iterations)
                        })
                        .collect();

                    /*
                     * The shared samples, under the same conditions, for the
                     * nonstop use cases: two copies, released together, each
                     * run its own train on its own thread, and each copy's
                     * own time is a sample; the copy that finishes first
                     * keeps hashing until the other has finished (#105).
                     */
                    // Each placement the machine has, its two copies on
                    // the pair of CPUs the topology names (Placement).
                    let copies: Vec<(Placement, [DuoWork; 2])> = Placement::ALL
                        .into_iter()
                        .filter(|&p| Scenario::Shared(p).measures(algorithm, point.use_case))
                        .map(|p| {
                            (
                                p,
                                duo.run(
                                    algorithm,
                                    input,
                                    duo_inputs[size_index],
                                    point,
                                    iterations,
                                    train,
                                    topology()
                                        .cpus(p)
                                        .expect("a placement measured has its CPUs, or the OS's"),
                                ),
                            )
                        })
                        .collect();

                    let total_units = point.use_case.units(point, iterations);
                    let per_unit = |ns: u64| Measured::new(ns, total_units);
                    for sample in &solo {
                        samples.solo[algorithm_index][size_index].push(per_unit(sample.elapsed_ns));
                        samples.solo_started_ns[algorithm_index][size_index]
                            .push(sample.started_ns);
                        samples.solo_cpu_ns[algorithm_index][size_index].push(sample.cpu_ns);
                        samples.solo_energy_nj[algorithm_index][size_index].push(sample.energy_nj);
                        samples.solo_counts[algorithm_index][size_index].push(sample.counts);
                        samples.solo_cpu[algorithm_index][size_index].push(sample.cpu);
                    }
                    // In pairs, copy 0's i-th sample beside copy 1's.
                    for (placement, [first, second]) in &copies {
                        let i = placement.index();
                        debug_assert!(
                            both_contended(first, second),
                            "each copy's last sample began before the other's work ended"
                        );
                        for copy in first
                            .samples
                            .iter()
                            .zip(&second.samples)
                            .flat_map(|(a, b)| [a, b])
                        {
                            samples.shared[i][algorithm_index][size_index]
                                .push(per_unit(copy.elapsed_ns));
                            samples.shared_started_ns[i][algorithm_index][size_index]
                                .push(copy.started_ns);
                            samples.shared_counts[i][algorithm_index][size_index].push(copy.counts);
                            samples.shared_cpu[i][algorithm_index][size_index].push(copy.cpu);
                        }
                    }
                }
            }
        }
        if let Some(guard) = deep_states_off {
            guard
                .restore()
                .unwrap_or_else(|e| panic!("restoring cpuidle states: {e}"));
        }
    }

    progress.finish(&samples.solo);
    // Each owned cell measured as its lent twin takes the twin's samples.
    for a in 0..roster.len() {
        for p in 0..POINT_COUNT {
            if let Some(t) = roster
                .measures_cell(roster.algorithms[a], p)
                .then(|| lent_twin(roster, roster.algorithms[a], p))
                .flatten()
            {
                samples.solo[a][p] = samples.solo[a][t].clone();
                samples.solo_started_ns[a][p] = samples.solo_started_ns[a][t].clone();
                samples.solo_cpu_ns[a][p] = samples.solo_cpu_ns[a][t].clone();
                samples.solo_energy_nj[a][p] = samples.solo_energy_nj[a][t].clone();
                samples.solo_counts[a][p] = samples.solo_counts[a][t].clone();
                for i in 0..PLACEMENTS {
                    samples.shared[i][a][p] = samples.shared[i][a][t].clone();
                    samples.shared_started_ns[i][a][p] = samples.shared_started_ns[i][a][t].clone();
                    samples.shared_counts[i][a][p] = samples.shared_counts[i][a][t].clone();
                    samples.shared_cpu[i][a][p] = samples.shared_cpu[i][a][t].clone();
                }
                samples.solo_cpu[a][p] = samples.solo_cpu[a][t].clone();
            }
        }
    }
    twins_take_their_sizes(roster, &mut batch_iterations);
    let load: Vec<clocks::load::Window> = clocks::load::windows()
        .into_iter()
        .filter(|window| window.end_ns > measuring_from_ns)
        .collect();

    let mut results: Results = vec![vec![None; POINT_COUNT]; roster.len()];

    for algorithm_index in 0..roster.len() {
        for (size_index, point) in POINTS.iter().enumerate() {
            if !roster.measures_cell(roster.algorithms[algorithm_index], size_index) {
                continue;
            }
            let solo = &samples.solo[algorithm_index][size_index];
            let train = if point.use_case.after_gap() {
                1
            } else {
                roster.train.samples
            };
            assert!(
                !solo.is_empty() && solo.len() <= roster.rounds * train,
                "one solo sample per round (a nonstop cell: one train) at most, and one at least"
            );
            let algorithm = roster.algorithms[algorithm_index];
            let shared_mean = |placement: Placement| {
                let shared = &samples.shared[placement.index()][algorithm_index][size_index];
                let copies = if Scenario::Shared(placement).measures(algorithm, point.use_case) {
                    2
                } else {
                    0
                };
                assert_eq!(
                    shared.len(),
                    copies * solo.len(),
                    "two shared samples, one per copy, beside every solo sample of a nonstop cell"
                );
                (copies > 0).then(|| Mean::of(shared))
            };
            results[algorithm_index][size_index] = Some(Cell {
                solo: Mean::of(solo),
                shared: Placement::ALL.map(shared_mean),
            });
        }
    }

    (results, samples, load, batch_iterations)
}

/*
 * Live progress on stderr, so stdout stays a clean report. Shows the phase,
 * a bar over the sample rounds, the elapsed and estimated remaining time,
 * and the running mean for every contender at the largest input size.
 * The line redraws in place on a terminal; elsewhere each update is its
 * own line, so a log still shows the run advancing.
 */
struct Progress<'a> {
    roster: &'a Roster,
    started: clocks::Stamp,
    measuring_started: Option<clocks::Stamp>,
    interactive: bool,
    last_width: usize,
}

impl<'a> Progress<'a> {
    const BAR_WIDTH: usize = 30;

    fn new(roster: &'a Roster) -> Self {
        let interactive = std::io::stderr().is_terminal();
        Self {
            roster,
            started: clocks::now(),
            measuring_started: None,
            interactive,
            last_width: 0,
        }
    }

    fn phase(&mut self, name: &str) {
        if name.starts_with("measuring") {
            self.measuring_started = Some(clocks::now());
        }
        self.draw(&format!(
            "[{:>5}s] {name}…",
            tenths_of_seconds(std::time::Duration::from_nanos(clocks::since_ns(
                self.started
            )))
        ));
    }

    /* Called at the start of each round; `samples` holds every round so far. */
    fn round(&mut self, round: usize, samples: &Samples) {
        self.round_inner(
            round,
            &running_means(self.roster, samples, self.roster.progress_point()),
        );
    }

    fn round_inner(&mut self, round: usize, medians: &str) {
        let measuring_started = self
            .measuring_started
            .expect("round() runs inside the measuring phase");

        let rounds = self.roster.rounds;
        let filled = (round * Self::BAR_WIDTH + rounds / 2) / rounds;
        let bar: String = "█".repeat(filled) + &"░".repeat(Self::BAR_WIDTH - filled);

        /* The rounds left at the rate so far: elapsed × left / done, in whole seconds. */
        let remaining = if round > 0 {
            let elapsed_ns = u128::from(clocks::since_ns(measuring_started));
            let left_ns = elapsed_ns * (rounds - round) as u128 / round as u128;
            format!("{:>3}s left", (left_ns + 500_000_000) / 1_000_000_000)
        } else {
            " estimating".to_owned()
        };

        self.draw(&format!(
            "[{:>5}s] measuring {bar} {:>3}/{rounds} rounds · {remaining} · {medians}",
            tenths_of_seconds(std::time::Duration::from_nanos(clocks::since_ns(
                self.started
            ))),
            round,
        ));
    }

    fn finish(&mut self, samples: &Samples) {
        self.finish_inner(&running_means(
            self.roster,
            samples,
            self.roster.progress_point(),
        ));
    }

    fn finish_inner(&mut self, medians: &str) {
        let bar = "█".repeat(Self::BAR_WIDTH);
        let rounds = self.roster.rounds;
        self.draw(&format!(
            "[{:>5}s] measured  {bar} {rounds}/{rounds} rounds · {medians}",
            tenths_of_seconds(std::time::Duration::from_nanos(clocks::since_ns(
                self.started
            ))),
        ));
        eprintln!();
    }

    fn draw(&mut self, line: &str) {
        let mut stderr = std::io::stderr().lock();
        if self.interactive {
            /* Return to column 0, overwrite, blank any leftover from a longer line. */
            let padding = self.last_width.saturating_sub(line.chars().count());
            let _ = write!(stderr, "\r{line}{}", " ".repeat(padding));
        } else {
            let _ = writeln!(stderr, "{line}");
        }
        let _ = stderr.flush();
        self.last_width = line.chars().count();
    }
}

/*
 * "BLAKE3 0.39 · SHA-256 0.33 · … ns/B at 1 MiB" from the samples collected
 * so far, or a placeholder before the first round completes.
 */
/// A duration in seconds with one decimal, rounded once: "12.3".
fn tenths_of_seconds(duration: std::time::Duration) -> String {
    let tenths = (duration.as_nanos() + 50_000_000) / 100_000_000;
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn running_means(roster: &Roster, samples: &Samples, size_index: usize) -> String {
    if samples
        .iter()
        .all(|contender| contender[size_index].is_empty())
    {
        return format!("means at {} pending", POINTS[size_index].label);
    }

    /* Contenders that take no part in this point's use case have no samples there. */
    let parts: Vec<String> = (0..roster.len())
        .filter(|&algorithm_index| !samples[algorithm_index][size_index].is_empty())
        .map(|algorithm_index| {
            format!(
                "{} {}",
                roster.algorithms[algorithm_index].name(),
                Mean::of(&samples[algorithm_index][size_index]).format_ns(1)
            )
        })
        .collect();

    format!("{} ns/B at {}", parts.join(" · "), POINTS[size_index].label)
}

fn make_input(size: usize) -> Vec<u8> {
    make_input_seeded(size, 0)
}

/// The input of `size` bytes for `seed`: `seed` 0 is make_input's buffer,
/// seed 1 the duo copy's.
fn make_input_seeded(size: usize, seed: u64) -> Vec<u8> {
    /*
     * Little-endian 64-bit words `seed << 48 | index`: every block of every
     * input differs, and the two seeds give the duo copies different
     * contents. Hash speed does not depend on the bytes. Generated
     * outside timed intervals.
     */
    let mut input: Vec<u8> = (0..size.div_ceil(8) as u64)
        .flat_map(|index| (seed << 48 | index).to_le_bytes())
        .collect();
    input.truncate(size);
    input
}

fn run_batch(algorithm: Algorithm, input: &[u8], point: Point, iterations: usize) {
    hash_batch(algorithm, input, point, iterations, use_digest);
}

/*
 * The use of each hash, the same in every cell (FROZEN.md, Zooko, October
 * 3, 2026): the program stores it in its slot for the message, in a kept
 * array of DIGEST_SLOTS slots, wherever the design delivers it.
 */
const DIGEST_SLOTS: usize = 1024;

thread_local! {
    static DIGESTS: std::cell::RefCell<(Vec<[u8; 32]>, usize)> = std::cell::RefCell::new((vec![[0; 32]; DIGEST_SLOTS], 0));
}

/// `digests`, one digest or a batch's run of them (32 bytes each; a shorter
/// one, as SHA-1's 20, is one digest): each in its slot, in turn. A run is
/// copied in at most two moves, up to the array's end and on from its start,
/// so the use costs a batch what storing its digests costs (a move a digest
/// took a call to memcpy each: the multithreaded stream's caller paid it for
/// every message, in series with the workers).
fn use_digest(digests: &[u8]) {
    DIGESTS.with_borrow_mut(|(slots, next)| {
        if digests.len() <= 32 {
            let slot = &mut slots[*next % DIGEST_SLOTS];
            match <[u8; 32]>::try_from(digests) {
                Ok(digest) => *slot = digest,
                Err(_) => slot[..digests.len()].copy_from_slice(digests),
            }
            *next += 1;
            return;
        }
        let (mut run, rest) = digests.as_chunks::<32>();
        assert!(
            rest.is_empty(),
            "a run of 32-byte digests, {} bytes",
            digests.len()
        );
        while !run.is_empty() {
            let at = *next % DIGEST_SLOTS;
            let n = run.len().min(DIGEST_SLOTS - at);
            slots[at..at + n].copy_from_slice(&run[..n]);
            *next += n;
            run = &run[n..];
        }
    });
}

/// The cell's own load, untimed, for `warm_ns` (one batch at least; none
/// for 0): a nonstop visit's warm-up (Train).
fn warm_up(algorithm: Algorithm, input: &[u8], point: Point, iterations: usize, warm_ns: u64) {
    if warm_ns == 0 {
        return;
    }
    let started = clocks::now();
    loop {
        run_batch(algorithm, input, point, iterations);
        if clocks::since_ns(started) >= warm_ns {
            break;
        }
    }
}

/// Pin the calling thread to `cpu` (Linux; elsewhere Topology gives no
/// pairs, so the OS places the copies and this is never reached).
fn pin_to_cpu(cpu: usize) {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn sched_setaffinity(pid: i32, size: usize, set: *const u64) -> i32;
        }
        let mut set = [0u64; 16];
        set[cpu / 64] |= 1 << (cpu % 64);
        // Sound: `set` is a cpu_set_t of 1024 bits, the calling thread (0).
        let r = unsafe { sched_setaffinity(0, core::mem::size_of_val(&set), set.as_ptr()) };
        assert_eq!(r, 0, "pin the shared copy to CPU {cpu}");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cpu;
}

/// The benchmark measures one memory node (FROZEN.md, "The benchmark
/// measures one memory node"). On a machine whose CPUs sit on several
/// (two sockets, on Linux), this process keeps to the node of the lowest
/// CPU it may run on: its threads to that node's CPUs among those it may
/// use, its memory bound there, and the pages it already holds elsewhere
/// moved there, its program's own file among them (read from the far
/// node's file cache, small calls after other work ran 1.3 to 1.6 times
/// slower). Pages other programs map too (the C library's) stay where
/// they are. Called first in `main`, before any thread: a thread and a
/// child process keep the CPUs and the memory policy they were made
/// with, so a check's builds and runs stay on the node too. It stops
/// where the kernel refuses: spread over two nodes, identical code read
/// up to 30% apart.
fn keep_to_one_memory_node() {
    let machine = topology();
    if machine.nodes() < 2 {
        return;
    }
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    {
        unsafe extern "C" {
            fn syscall(number: i64, ...) -> i64;
            fn sched_setaffinity(pid: i32, size: usize, set: *const u64) -> i32;
            fn madvise(addr: *mut core::ffi::c_void, len: usize, advice: i32) -> i32;
        }
        const MADV_POPULATE_READ: i32 = 22;
        #[cfg(target_arch = "x86_64")]
        const SYS_SET_MEMPOLICY: i64 = 238;
        #[cfg(target_arch = "x86_64")]
        const SYS_MIGRATE_PAGES: i64 = 256;
        #[cfg(target_arch = "aarch64")]
        const SYS_SET_MEMPOLICY: i64 = 237;
        #[cfg(target_arch = "aarch64")]
        const SYS_MIGRATE_PAGES: i64 = 238;
        const MPOL_BIND: i64 = 2;
        let home = machine.home;
        let why = "the benchmark measures one memory node (METHODOLOGY.md, \"One memory node\")";
        // The CPUs: those of the home node this process may use already.
        let allowed = allowed_cpu();
        let mut cpus = [0u64; 16];
        let mut before = 0;
        let mut kept = 0;
        for cpu in (0..machine.node.len().min(1024)).filter(|&cpu| allowed(cpu)) {
            before += 1;
            if machine.node[cpu] == home {
                cpus[cpu / 64] |= 1 << (cpu % 64);
                kept += 1;
            }
        }
        // Sound: `cpus` is a cpu_set_t of 1024 bits, the calling thread (0).
        let r = unsafe { sched_setaffinity(0, core::mem::size_of_val(&cpus), cpus.as_ptr()) };
        assert_eq!(
            r,
            0,
            "keeping this run to memory node {home}'s CPUs: {}; {why}",
            std::io::Error::last_os_error()
        );
        // The memory: new pages from the home node alone.
        let mut here = [0u64; 16];
        here[home / 64] |= 1 << (home % 64);
        // Sound: `here` holds 1024 node bits.
        let r = unsafe { syscall(SYS_SET_MEMPOLICY, MPOL_BIND, here.as_ptr(), here.len() * 64) };
        assert_eq!(
            r,
            0,
            "binding this run's memory to node {home}: {}; {why}",
            std::io::Error::last_os_error()
        );
        // This program's own file, mapped and mostly untouched so far: a
        // page touched later would be read from wherever the file cache
        // holds it. Touch every page now, so the move below takes them.
        let program = fs::read_link("/proc/self/exe").expect("this program's path");
        let maps = fs::read_to_string("/proc/self/maps").expect("this process's mappings");
        for line in maps.lines() {
            let mut fields = line.split_whitespace();
            let (Some(range), Some(path)) = (fields.next(), fields.nth(4)) else {
                continue;
            };
            if std::path::Path::new(path) != program {
                continue;
            }
            let (start, end) = range.split_once('-').expect("a mapping's range");
            let start = usize::from_str_radix(start, 16).expect("a mapping's start");
            let end = usize::from_str_radix(end, 16).expect("a mapping's end");
            // Sound: the range is a live mapping of this process, and
            // populating it reads its pages without changing them.
            let r = unsafe { madvise(start as *mut _, end - start, MADV_POPULATE_READ) };
            assert_eq!(
                r,
                0,
                "touching this program's pages at {range}: {}; {why}",
                std::io::Error::last_os_error()
            );
        }
        // The pages already held on the machine's other nodes move here.
        let mut elsewhere = [0u64; 16];
        for node in fs::read_dir("/sys/devices/system/node")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_prefix("node")?
                    .parse::<usize>()
                    .ok()
            })
            .filter(|&node| node != home && node < 1024)
        {
            elsewhere[node / 64] |= 1 << (node % 64);
        }
        // Sound: both masks hold 1024 node bits; 0 is this process.
        let moved = unsafe {
            syscall(
                SYS_MIGRATE_PAGES,
                0,
                here.len() * 64,
                elsewhere.as_ptr(),
                here.as_ptr(),
            )
        };
        assert!(
            moved >= 0,
            "moving this run's pages to memory node {home}: {}; {why}",
            std::io::Error::last_os_error()
        );
        if kept < before {
            eprintln!(
                "bench-hashes: this machine's CPUs sit on {} memory nodes; this run keeps to node {home} ({kept} of the {before} CPUs it could use, its memory there): {why}",
                machine.nodes()
            );
        }
    }
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    panic!("keeping a run to one memory node is written for Linux on x86-64 and aarch64");
}

/// The CPU the calling thread runs on now (Linux: sched_getcpu; elsewhere
/// None), read after a sample, outside its timing: a read before the call
/// would warm the core the gap just cooled (bench-hashes #106).
fn current_cpu() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn sched_getcpu() -> i32;
        }
        // Sound: a plain query of the calling thread.
        let cpu = unsafe { sched_getcpu() };
        return u32::try_from(cpu).ok();
    }
    #[allow(unreachable_code)]
    None
}

/*
 * One sample of `iterations` on this thread, as the point's use case
 * calls (FROZEN.md): for a synchronous use case, that many calls, each
 * after the gap and timed alone, summed; for a continuous one, a batch of
 * that many back to back, timed whole. The thread's counts bracket it,
 * outside the timed intervals.
 */
fn take_sample(algorithm: Algorithm, input: &[u8], point: Point, iterations: usize) -> DuoCopy {
    if point.use_case.after_gap() {
        let pause_ns = point.use_case.pause_ns();
        if point.use_case == UseCase::IncrementalMessage {
            let call = incremental::call(algorithm);
            return take_prepared_sample(input, true, iterations, pause_ns, |input| {
                let _ = servil_blocks(input);
                call(input, point.bytes)
            });
        }
        if point.use_case.call() == UseCase::OneMessage {
            // Select the API before the gap and clocks. A cold call should
            // pay for its API, rather than the benchmark's dispatch tree.
            let call = one_message_call(algorithm);
            return take_prepared_sample(
                &input[..point.bytes],
                true,
                iterations,
                pause_ns,
                |input| {
                    // The door, for every contender alike (UseCase::in_blocks):
                    // convert once to aligned whole Blocks with no second check.
                    call(servil_blocks(input), point.bytes)
                },
            );
        }
        if matches!(
            point.use_case.call(),
            UseCase::ManyMessages | UseCase::ManyLongMessages
        ) {
            let hash_many: Option<fn(&[blake3_servil::throughput::Block], usize, &mut [[u8; 32]])> =
                match algorithm {
                    Algorithm::Blake3ServilSt => Some(|b, l, o| {
                        blake3_servil::throughput::hash_many(
                            blake3_servil::Mode::Plain,
                            &blake3_servil::throughput::Batch::from_blocks(b, l),
                            o,
                        )
                    }),
                    Algorithm::Blake3ServilMt => Some(|b, l, o| {
                        blake3_servil::throughput::hash_many_multithreaded(
                            blake3_servil::Mode::Plain,
                            &blake3_servil::throughput::Batch::from_blocks(b, l),
                            o,
                        )
                    }),
                    _ => None,
                };
            if let Some(hash_many) = hash_many {
                let mut digests = take_batch_digests(point.messages);
                let measured = take_prepared_sample(input, true, iterations, pause_ns, |input| {
                    #[cfg(test)]
                    observe_call("hash_many");
                    hash_many(
                        black_box(servil_blocks(input)),
                        point.message_len(),
                        &mut digests[..point.messages],
                    );
                    black_box(digests[..point.messages].as_flattened());
                });
                keep_batch_digests(digests);
                return measured;
            }
        }
        return take_prepared_sample(
            input,
            point.use_case.in_blocks(),
            iterations,
            pause_ns,
            |input| run_batch(algorithm, input, point, 1),
        );
    }
    let started_ns = clocks::load::now_ns();
    let cpu0 = clocks::process_cpu_ns();
    let energy0 = clocks::energy::package_nj();
    let counts0 = clocks::Counts::read();
    let started = clocks::now();
    run_batch(algorithm, input, point, iterations);
    let elapsed_ns = clocks::since_ns(started);
    let counts = counts0
        .zip(clocks::Counts::read())
        .map(|(before, after)| after.since(before));
    let energy_nj = energy0
        .zip(clocks::energy::package_nj())
        .map(|(before, after)| after - before);
    // Unix always has the clock (clocks' process_cpu_ns, BLAKE3 #171).
    let cpu_ns = Some(clocks::process_cpu_ns() - cpu0);
    DuoCopy {
        elapsed_ns,
        counts,
        started_ns,
        cpu_ns,
        energy_nj,
        cpu: current_cpu(),
    }
}

/// Prepare and time an already-selected call, each after the program
/// idled (`idle`) or after its other work. The producer and work buffers
/// stay outside the API's interval, as does dispatch selection. An input
/// `in_blocks` is written from a 64-byte boundary of the producer's buffer,
/// whole blocks behind it (BLOCK_SPARE).
fn take_prepared_sample(
    input: &[u8],
    in_blocks: bool,
    iterations: usize,
    pause_ns: Option<u64>,
    call: impl FnMut(&[u8]),
) -> DuoCopy {
    let mask = pin_measuring_thread();
    let sample = take_prepared_sample_here(input, in_blocks, iterations, pause_ns, call);
    restore_mask(mask);
    sample
}

/// The environment variable by which `regress` names the CPU a run's
/// measuring thread takes each sample after a gap on (bench-hashes #69):
/// a pair's old and new runs on one core.
const PIN_CPU_VARIABLE: &str = "BENCH_HASHES_PIN_CPU";

/// The CPU this run pins its measuring thread to around each sample after
/// a gap (PIN_CPU_VARIABLE; Linux), if any.
fn pinned_cpu() -> Option<usize> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let value = std::env::var(PIN_CPU_VARIABLE).ok()?;
    Some(
        value
            .parse()
            .unwrap_or_else(|_| panic!("{PIN_CPU_VARIABLE}={value}: not a CPU number")),
    )
}

/// The samples header's line: where the measuring thread took its samples
/// after a gap.
fn describe_pinning() -> String {
    match pinned_cpu() {
        Some(cpu) => {
            format!("pinned to CPU {cpu} around each sample after a gap (bench-hashes regress)")
        }
        None => "placed by the OS".to_owned(),
    }
}

/// Pin the main thread to the run's CPU (pinned_cpu) for one sample: its
/// mask, to restore after. The main thread alone, and only around the
/// sample: pinned for the run, it would hand the pool's workers, started
/// later, its one CPU.
fn pin_measuring_thread() -> Option<[u64; 16]> {
    let cpu = pinned_cpu()?;
    if std::thread::current().name() != Some("main") {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn sched_getaffinity(pid: i32, size: usize, set: *mut u64) -> i32;
        }
        let mut mask = [0u64; 16];
        // Sound: `mask` is a cpu_set_t of 1024 bits, the calling thread (0).
        assert_eq!(
            unsafe { sched_getaffinity(0, core::mem::size_of_val(&mask), mask.as_mut_ptr()) },
            0,
            "read the measuring thread's mask"
        );
        pin_to_cpu(cpu);
        return Some(mask);
    }
    #[allow(unreachable_code)]
    {
        let _ = cpu;
        None
    }
}

/// The measuring thread's mask as it was before pin_measuring_thread.
fn restore_mask(mask: Option<[u64; 16]>) {
    #[cfg(target_os = "linux")]
    if let Some(mask) = mask {
        unsafe extern "C" {
            fn sched_setaffinity(pid: i32, size: usize, set: *const u64) -> i32;
        }
        // Sound: as pin_measuring_thread.
        assert_eq!(
            unsafe { sched_setaffinity(0, core::mem::size_of_val(&mask), mask.as_ptr()) },
            0,
            "restore the measuring thread's mask"
        );
    }
    let _ = mask;
}

fn take_prepared_sample_here(
    input: &[u8],
    in_blocks: bool,
    iterations: usize,
    pause_ns: Option<u64>,
    mut call: impl FnMut(&[u8]),
) -> DuoCopy {
    GAP_BUFFERS.with(|kept| {
        let mut buffers = kept.borrow_mut();
        let (work, produced) = &mut *buffers;
        produced.clear();
        let at = if in_blocks {
            produced.reserve(input.len() + BLOCK_SPARE);
            let at = block_start(produced);
            produced.resize(at + input.len().next_multiple_of(BLOCK_LEN), 0);
            at
        } else {
            produced.resize(input.len(), 0);
            0
        };
        // The pause before each call: the use case's idle (brief or long),
        // or GAP_NS of other work.
        let (gap, gap_ns) = match pause_ns {
            Some(ns) => (clocks::Gap::Idle, ns),
            None => (clocks::Gap::Busy(work), GAP_NS),
        };
        let started_ns = clocks::load::now_ns();
        let measured = clocks::measure_after_gaps_prepared(
            iterations as u64,
            gap,
            gap_ns,
            // An input in blocks reaches the call with its whole blocks.
            &mut produced[at..],
            |produced| produced[..input.len()].copy_from_slice(black_box(input)),
            |produced| call(black_box(produced)),
        );
        // The write and the call, both the program's work (FROZEN.md, Zooko,
        // October 3, 2026).
        let counts = measured
            .calls
            .counts
            .zip(measured.preparation.counts)
            .map(|(call, write)| call.plus(write));
        DuoCopy {
            elapsed_ns: measured.calls.wall_ns + measured.preparation.wall_ns,
            counts,
            started_ns,
            cpu_ns: None,
            energy_nj: None,
            cpu: current_cpu(),
        }
    })
}

#[cfg(test)]
thread_local! {
    static CALLS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn observe_call(call: &'static str) {
    CALLS.with(|calls| calls.borrow_mut().push(call));
}

pub(crate) struct TwoArgs;
pub(crate) struct OneArg;

pub(crate) trait HasherCtor<'a, M> {
    fn call(self, mode: blake3_servil::Mode<'a>) -> blake3_servil::convenience::Hasher;
}

impl<'a, F: FnOnce(blake3_servil::Mode<'a>, Option<u64>) -> blake3_servil::convenience::Hasher>
    HasherCtor<'a, TwoArgs> for F
{
    #[inline(always)]
    fn call(self, mode: blake3_servil::Mode<'a>) -> blake3_servil::convenience::Hasher {
        self(mode, None)
    }
}

impl<'a, F: FnOnce(blake3_servil::Mode<'a>) -> blake3_servil::convenience::Hasher>
    HasherCtor<'a, OneArg> for F
{
    #[inline(always)]
    fn call(self, mode: blake3_servil::Mode<'a>) -> blake3_servil::convenience::Hasher {
        self(mode)
    }
}

#[inline(always)]
pub(crate) fn new_servil_hasher(
    mode: blake3_servil::Mode<'_>,
) -> blake3_servil::convenience::Hasher {
    HasherCtor::call(blake3_servil::convenience::Hasher::new, mode)
}

pub(crate) struct ThreeArgs;

pub(crate) trait FinalizeEachCall<'h, M> {
    fn call(
        self,
        hashers: &'h mut [blake3_servil::convenience::Hasher],
        ended: &[usize],
        out: &mut [[u8; 32]],
    );
}

impl<'h, F: FnOnce(&'h mut [blake3_servil::convenience::Hasher], &[usize], &mut [[u8; 32]])>
    FinalizeEachCall<'h, ThreeArgs> for (F, F)
{
    #[inline(always)]
    fn call(
        self,
        hashers: &'h mut [blake3_servil::convenience::Hasher],
        ended: &[usize],
        out: &mut [[u8; 32]],
    ) {
        (self.0)(hashers, ended, out);
    }
}

impl<
        'h,
        FD: FnOnce(&'h mut [blake3_servil::convenience::Hasher], &mut [[u8; 32]]),
        FR: FnOnce(&mut [&'h mut blake3_servil::convenience::Hasher], &mut [[u8; 32]]),
    > FinalizeEachCall<'h, TwoArgs> for (FD, FR)
{
    #[inline(always)]
    fn call(
        self,
        hashers: &'h mut [blake3_servil::convenience::Hasher],
        ended: &[usize],
        out: &mut [[u8; 32]],
    ) {
        let Some(&first) = ended.first() else {
            return;
        };
        // Fast path 1 (zero alloc, zero indirection): `ended` is a contiguous range
        // `first..first + ended.len()` (e.g. `SMALL_ARRIVALS` 1024 x 1 KiB).
        if ended.iter().enumerate().all(|(p, &idx)| idx == first + p) {
            (self.0)(&mut hashers[first..first + ended.len()], out);
            return;
        }
        // Fast path 2 (zero heap alloc for <= 64, single pass): `ended` is strictly ascending
        // (e.g. `INTERLEAVED` 256 where `turn_pieces = 64` divides `open = 256`).
        if ended.windows(2).all(|w| w[0] < w[1]) {
            const STACK: usize = 64;
            if ended.len() <= STACK {
                let mut buf: [core::mem::MaybeUninit<&'h mut blake3_servil::convenience::Hasher>;
                    STACK] = [const { core::mem::MaybeUninit::uninit() }; STACK];
                let mut rest = hashers;
                let mut base = 0usize;
                for (slot, &idx) in buf[..ended.len()].iter_mut().zip(ended.iter()) {
                    let (_, tail) = rest.split_at_mut(idx - base);
                    let (head, after) = tail.split_first_mut().expect("ended index in bounds");
                    slot.write(head);
                    rest = after;
                    base = idx + 1;
                }
                // Sound: every slot in `buf[..ended.len()]` was just initialized with a unique `&mut Hasher`.
                let refs = unsafe {
                    core::slice::from_raw_parts_mut(
                        buf.as_mut_ptr()
                            .cast::<&'h mut blake3_servil::convenience::Hasher>(),
                        ended.len(),
                    )
                };
                (self.1)(refs, out);
                return;
            }
            let mut refs: Vec<&'h mut blake3_servil::convenience::Hasher> =
                Vec::with_capacity(ended.len());
            let mut rest = hashers;
            let mut base = 0usize;
            for &idx in ended {
                let (_, tail) = rest.split_at_mut(idx - base);
                let (head, after) = tail.split_first_mut().expect("ended index in bounds");
                refs.push(head);
                rest = after;
                base = idx + 1;
            }
            (self.1)(&mut refs, out);
            return;
        }
        // General fallback for non-ascending `ended` indices.
        let mut order: Vec<(usize, usize)> = ended.iter().copied().enumerate().collect();
        order.sort_unstable_by_key(|&(_, idx)| idx);
        let mut slots: Vec<Option<&'h mut blake3_servil::convenience::Hasher>> =
            (0..ended.len()).map(|_| None).collect();
        let mut rest = hashers;
        let mut base = 0usize;
        for (orig_pos, idx) in order {
            let rel = idx.checked_sub(base).expect("duplicate ended index");
            let (_, tail) = rest.split_at_mut(rel);
            let (head, after) = tail.split_first_mut().expect("ended index in bounds");
            slots[orig_pos] = Some(head);
            rest = after;
            base = idx + 1;
        }
        let mut refs: Vec<&'h mut blake3_servil::convenience::Hasher> =
            slots.into_iter().map(Option::unwrap).collect();
        (self.1)(&mut refs, out);
    }
}

#[inline(always)]
fn call_finalize_each<'h, M, F: FinalizeEachCall<'h, M>>(
    f: F,
    hashers: &'h mut [blake3_servil::convenience::Hasher],
    ended: &[usize],
    out: &mut [[u8; 32]],
) {
    f.call(hashers, ended, out);
}

trait HashMultithreadedInput<'a>: Copy {
    fn from_blocks(blocks: blake3_servil::throughput::Blocks<'a>) -> Self;
    fn prepare_mut(buf: &'a mut [blake3_servil::throughput::Block], len: usize) -> Self;
}

impl<'a> HashMultithreadedInput<'a> for blake3_servil::throughput::Blocks<'a> {
    #[inline(always)]
    fn from_blocks(blocks: Self) -> Self {
        blocks
    }

    #[inline(always)]
    fn prepare_mut(buf: &'a mut [blake3_servil::throughput::Block], len: usize) -> Self {
        blake3_servil::throughput::Blocks::from_mut(buf, len)
    }
}

impl<'a> HashMultithreadedInput<'a> for &'a [u8] {
    #[inline(always)]
    fn from_blocks(blocks: blake3_servil::throughput::Blocks<'a>) -> Self {
        &blake3_servil::throughput::Block::bytes(blocks.blocks())[..blocks.len()]
    }

    #[inline(always)]
    fn prepare_mut(buf: &'a mut [blake3_servil::throughput::Block], len: usize) -> Self {
        &blake3_servil::throughput::Block::bytes(buf)[..len]
    }
}

#[cfg(not(servil_hash_blocks_mt))]
#[inline(always)]
fn call_hash_multithreaded<'a, A: HashMultithreadedInput<'a>>(
    f: fn(blake3_servil::Mode, A) -> blake3_servil::Hash,
    mode: blake3_servil::Mode,
    blocks: blake3_servil::throughput::Blocks<'a>,
) -> blake3_servil::Hash {
    f(mode, A::from_blocks(blocks))
}

#[inline(always)]
fn run_hash_multithreaded_loop<'a, A: HashMultithreadedInput<'a>>(
    f: fn(blake3_servil::Mode, A) -> blake3_servil::Hash,
    blocks: blake3_servil::throughput::Blocks<'a>,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    let input = A::from_blocks(blocks);
    for _ in 0..iterations {
        let hash = f(blake3_servil::Mode::Plain, black_box(input));
        consume(hash.as_bytes());
    }
}

#[cfg(not(all(servil_blocks_copy_from_slice, servil_hash_blocks_mt)))]
#[inline(always)]
fn call_hash_multithreaded_lent<'a, A: HashMultithreadedInput<'a>>(
    f: fn(blake3_servil::Mode, A) -> blake3_servil::Hash,
    buf: &'a mut [blake3_servil::throughput::Block],
    len: usize,
) -> blake3_servil::Hash {
    let input = A::prepare_mut(buf, len);
    f(blake3_servil::Mode::Plain, black_box(input))
}

/// One whole message through the contender's plain API: the message's
/// `len` bytes, from the whole blocks it comes in (UseCase::in_blocks), which
/// servil's throughput call takes as they are. Selection happens
/// once, before the gap; every result remains observable to the optimizer.
fn one_message_call(algorithm: Algorithm) -> fn(&[blake3_servil::throughput::Block], usize) {
    use blake3_servil::throughput::Block;
    match algorithm {
        Algorithm::Blake3 => {
            |blocks, len| use_digest(blake3::hash(&Block::bytes(blocks)[..len]).as_bytes())
        }
        Algorithm::Blake3ServilSt => |blocks, len| {
            let input = &Block::bytes(blocks)[..len];
            #[cfg(test)]
            observe_call("hash");
            use_digest(blake3_servil::convenience::hash(input).as_bytes());
        },
        Algorithm::Blake3ServilMt => |blocks, len| {
            #[cfg(servil_hash_blocks_mt)]
            {
                let input = &Block::bytes(blocks)[..len];
                use_digest(
                    blake3_servil::throughput::hash_multithreaded(
                        blake3_servil::Mode::Plain,
                        input,
                    )
                    .as_bytes(),
                );
            }
            #[cfg(not(servil_hash_blocks_mt))]
            use_digest(
                call_hash_multithreaded(
                    blake3_servil::throughput::hash_multithreaded,
                    blake3_servil::Mode::Plain,
                    servil_blocks_msg(blocks, len),
                )
                .as_bytes(),
            );
        },
        Algorithm::Sha256 => {
            |blocks, len| use_digest(&Sha256::digest(&Block::bytes(blocks)[..len]))
        }
        Algorithm::Sha256Ring => |blocks, len| {
            use_digest(
                ring::digest::digest(&ring::digest::SHA256, &Block::bytes(blocks)[..len]).as_ref(),
            )
        },
        Algorithm::Sha256CommonCrypto => {
            |blocks, len| use_digest(&common_crypto::sha256(&Block::bytes(blocks)[..len]))
        }
        Algorithm::Sha3_256 => {
            |blocks, len| use_digest(&sha3::Sha3_256::digest(&Block::bytes(blocks)[..len]))
        }
        Algorithm::Sha256Vg => |blocks, len| {
            use_digest(&verified_garbage::hashes::sha256::Sha256::digest(
                &Block::bytes(blocks)[..len],
            ))
        },
        Algorithm::Sha3_256Vg => |blocks, len| {
            use_digest(&verified_garbage::hashes::sha3::Sha3_256::digest(
                &Block::bytes(blocks)[..len],
            ))
        },
        Algorithm::Sha1Dc => |blocks, len| {
            use_digest(sha1_checked::Sha1::try_digest(&Block::bytes(blocks)[..len]).hash())
        },
        Algorithm::Blake3Rayon => |blocks, len| {
            let input = &Block::bytes(blocks)[..len];
            use_digest(
                blake3::Hasher::new()
                    .update_rayon(input)
                    .finalize()
                    .as_bytes(),
            )
        },
        Algorithm::Blake3CommonwareSt => |blocks, len| {
            use_digest(
                commonware_cryptography_blake3::hash(&Block::bytes(blocks)[..len]).as_bytes(),
            )
        },
        Algorithm::Blake3CommonwareMt => |blocks, len| {
            use commonware_cryptography::Hasher as _;
            let input = &Block::bytes(blocks)[..len];
            use_digest(
                commonware_cryptography_blake3::Blake3::hash_across(&[input], commonware_rayon())
                    .as_ref(),
            )
        },
        Algorithm::Sha256Commonware => |blocks, len| {
            use_digest(&commonware_cryptography_sha2::sha256::hash(
                &Block::bytes(blocks)[..len],
            ))
        },
        Algorithm::Sha3_256Commonware => |blocks, len| {
            use_digest(&commonware_cryptography_keccak::hash(
                &Block::bytes(blocks)[..len],
            ))
        },
    }
}

thread_local! {
    /// Kept digest output buffer for Commonware single-threaded batch calls
    /// (`hash_pairs` / `hash_many`), avoiding per-batch allocation in lent cells.
    static COMMONWARE_DIGESTS: std::cell::RefCell<Vec<[u8; 32]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run a Commonware single-threaded batch call over `messages` back-to-back
/// `message_len`-byte inputs using zero-copy `[u8; 64]` / `[u8; 4096]` chunk
/// slices where possible and a kept thread-local digest buffer.
#[inline(always)]
fn commonware_st_batch<'a>(
    input: &'a [u8],
    messages: usize,
    message_len: usize,
    iterations: usize,
    call_64: impl Fn(&[[u8; 64]], &mut [[u8; 32]]),
    call_4096: impl Fn(&[[u8; 4096]], &mut [[u8; 32]]),
    call_var: impl Fn(&[&'a [u8]], &mut [[u8; 32]]),
    mut consume: impl FnMut(&[u8]),
) {
    COMMONWARE_DIGESTS.with(|cell| {
        let mut digests = cell.borrow_mut();
        if digests.len() < messages {
            digests.resize(messages, [0u8; 32]);
        }
        let out = &mut digests[..messages];
        if message_len == 64 {
            let (chunks, rem) = input.as_chunks::<64>();
            debug_assert!(rem.is_empty() && chunks.len() == messages);
            for _ in 0..iterations {
                call_64(black_box(chunks), out);
                for d in out.iter() {
                    consume(d);
                }
            }
        } else if message_len == 4096 {
            let (chunks, rem) = input.as_chunks::<4096>();
            debug_assert!(rem.is_empty() && chunks.len() == messages);
            for _ in 0..iterations {
                call_4096(black_box(chunks), out);
                for d in out.iter() {
                    consume(d);
                }
            }
        } else {
            let slices: Vec<&[u8]> = input.chunks_exact(message_len).collect();
            for _ in 0..iterations {
                call_var(black_box(&slices), out);
                for d in out.iter() {
                    consume(d);
                }
            }
        }
    });
}

thread_local! {
    /// Written counter bytes give the working set physical pages, including
    /// on systems that share untouched zero pages. Keep one work buffer and
    /// one producer buffer per measuring thread, outside timed intervals.
    static GAP_BUFFERS: std::cell::RefCell<(Vec<u8>, Vec<u8>)> = std::cell::RefCell::new((make_input(GAP_WORK_BYTES), Vec::new()));
}

/*
 * The dispatch of every timed batch. The callback is monomorphized: timed
 * batches black-box each digest (a test observes them). Selection and
 * allocation stay outside the per-hash loop.
 *
 * `input` holds `messages` messages of the use case's length (for one
 * message, the whole slice). A contender with a batch entry point hands
 * it every batch of two messages or more: BLAKE3-Servil's hash_many, the
 * blake3 crate's hidden Platform::hash_many sixteen messages per call.
 * Every other contender, and every contender for one message,
 * hashes the messages one call each through its plain entry point. The
 * contender must take part in the point's use case.
 */
#[cfg(not(test))]
fn hash_batch(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    hash_batch_dispatch(algorithm, input, point, iterations, consume)
}

#[cfg(test)]
fn hash_batch(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    // Type-erase test consumers so each test closure does not monomorphize all
    // Algorithm::ALL x UseCase::ALL timed_cell instances into the test binary.
    let consume: &mut dyn FnMut(&[u8]) = &mut consume;
    hash_batch_dispatch(algorithm, input, point, iterations, consume)
}

fn hash_batch_dispatch(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    // Each cell's timed code is a function of its own (timed_cell): its
    // contender's calls for its use case, compiled with nothing else in
    // sight.
    macro_rules! each_use_case {
        ($a:literal: $($u:literal)*) => {
            match UseCase::ALL.iter().position(|u| *u == point.use_case) {
                $(Some($u) => timed_cell::<$a, $u>(input, point, iterations, consume),)*
                _ => unreachable!("every use case is in UseCase::ALL"),
            }
        };
    }
    macro_rules! each_contender {
        ($($a:literal)*) => {
            match Algorithm::ALL.iter().position(|a| *a == algorithm) {
                $(Some($a) => each_use_case!($a: 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25),)*
                _ => unreachable!("every contender is in Algorithm::ALL"),
            }
        };
    }
    each_contender!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14)
}

/// One cell's timed batches: contender `A` (its place in Algorithm::ALL)
/// in use case `U` (its place in UseCase::ALL), in a function of its own,
/// never inlined. The compiler lays out its loop with this contender's
/// calls for this use case alone, so a change in another cell's code
/// cannot move this one's. (BLAKE3 #368: on one machine the stream's cells
/// moved 8 to 15% when a different call inlined differently into the
/// function they shared with every other contender.)
#[inline(never)]
fn timed_cell<const A: usize, const U: usize>(
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    let point = Point {
        use_case: const { UseCase::ALL[U] },
        ..point
    };
    hash_batch_of(
        const { Algorithm::ALL[A] },
        input,
        point,
        iterations,
        consume,
    )
}

#[inline(always)]
fn hash_batch_of(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    assert!(iterations > 0, "batch size must be positive");
    let messages = point.messages;
    let message_len = if point.use_case.batch() {
        point.message_len()
    } else {
        input.len()
    };
    assert!(
        messages == 1
            || matches!(
                point.use_case,
                UseCase::Collection | UseCase::ContinuousCollection | UseCase::MerkleTree
            )
            || input.len() == messages * message_len,
        "a batch is {messages} messages of {message_len} bytes"
    );
    assert!(
        algorithm.takes_part(point.use_case),
        "{} takes no part in {:?}",
        algorithm.key(),
        point.use_case
    );

    match point.use_case {
        UseCase::ReceivingMessage => {
            let spacing = receive::CASES
                .iter()
                .find(|(label, _)| *label == point.label)
                .expect("the receiving case")
                .1;
            return hash_stream_from::<true>(
                algorithm,
                input,
                iterations,
                consume,
                |input, each| {
                    receive::paced(input, each, spacing);
                },
            );
        }
        UseCase::Interleaved
        | UseCase::InterleavedTurn
        | UseCase::IdleInterleavedTurn
        | UseCase::BriefIdleInterleavedTurn
        | UseCase::ControlledIdleInterleavedTurn => {
            return hash_interleaved(
                algorithm,
                point.use_case != UseCase::Interleaved,
                interleaved_spec(&point),
                input,
                point.bytes,
                iterations,
                consume,
            )
        }
        UseCase::Collection => {
            return hash_collection(algorithm, input, point, iterations, consume)
        }
        UseCase::ContinuousCollection => {
            return hash_continuous_collection(algorithm, input, point, iterations, consume)
        }
        UseCase::ContinuousMessages => {
            return hash_continuous_messages(algorithm, input, point.bytes, iterations, consume)
        }
        UseCase::ContinuousKeyedMessages => {
            return hash_continuous_keyed_messages(
                algorithm,
                input,
                point.bytes,
                iterations,
                consume,
            )
        }
        UseCase::ContinuousLentMessages if algorithm == Algorithm::Blake3ServilMt => {
            return pipeline::lent_messages(
                std::iter::repeat_n(&input[..point.bytes], iterations),
                consume,
            );
        }
        UseCase::ContinuousBatches => {
            return hash_continuous_batches(algorithm, input, point, iterations, consume)
        }
        UseCase::LentMessages | UseCase::LentBatches | UseCase::LentIncrementalMessage => {
            return hash_lent(algorithm, input, point, iterations, consume)
        }
        UseCase::MerkleTree => return hash_merkle(algorithm, input, point, iterations, consume),
        UseCase::ContinuousLentMessages
        | UseCase::OneMessage
        | UseCase::IncrementalMessage
        | UseCase::IdleOneMessage
        | UseCase::BriefIdleOneMessage
        | UseCase::ControlledIdleOneMessage
        | UseCase::ManyMessages
        | UseCase::ManyLongMessages
        | UseCase::IdleManyMessages
        | UseCase::BriefIdleManyMessages
        | UseCase::ControlledIdleManyMessages => {
            hash_in_memory(algorithm, input, point, iterations, consume)
        }
    }
}

/// hash_batch for the use cases whose input is in memory: one message, or
/// a batch of them.
#[inline(always)]
fn hash_in_memory(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    // The door, for every contender alike: convert once to aligned whole
    // Blocks so no contender pays a duplicate alignment/length check.
    let blocks = point.use_case.in_blocks().then(|| servil_blocks(input));
    let message_len = if point.use_case.batch() {
        point.message_len()
    } else {
        point.bytes
    };
    if matches!(
        point.use_case,
        UseCase::IncrementalMessage | UseCase::LentIncrementalMessage
    ) {
        let mut consume = consume;
        for _ in 0..iterations {
            incremental::hash(
                algorithm,
                &mut |update| update(black_box(&input[..message_len])),
                &mut consume,
            );
        }
        return;
    }
    hash_messages(
        algorithm,
        input,
        blocks,
        point.messages,
        message_len,
        point.use_case.batch(),
        iterations,
        consume,
    );
}

/// `messages` messages of `message_len` bytes back to back in `input`,
/// each contender's way: through its batch call where `batch` and it has
/// one, else one call each; every digest into `consume`.
#[inline(always)]
fn hash_messages(
    algorithm: Algorithm,
    input: &[u8],
    blocks: Option<&[blake3_servil::throughput::Block]>,
    messages: usize,
    message_len: usize,
    batch: bool,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    // A single message comes in its whole blocks (UseCase::in_blocks):
    // BLAKE3-Servil's throughput calls take them as they are, every other
    // contender the message's bytes. These are the calls made one after
    // another (lent messages, a pipelined collection's items), so servil st
    // makes its throughput call, the one for call after call (John
    // Servil, November 6, 2026, BLAKE3-Servil #253; Zooko, November 5,
    // "Cold calls and warm calls, by their API"); the calls after a gap keep
    // convenience::hash (one_message_call).
    if !batch
        && matches!(
            algorithm,
            Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt
        )
    {
        let blocks = servil_blocks_msg(blocks.unwrap_or_else(|| servil_blocks(input)), message_len);
        if algorithm == Algorithm::Blake3ServilMt {
            #[cfg(servil_hash_blocks_mt)]
            let hash_mt = blake3_servil::throughput::hash_blocks_multithreaded;
            #[cfg(not(servil_hash_blocks_mt))]
            let hash_mt = blake3_servil::throughput::hash_multithreaded;
            run_hash_multithreaded_loop(hash_mt, blocks, iterations, consume);
        } else {
            for _ in 0..iterations {
                let hash = blake3_servil::throughput::hash_blocks(
                    blake3_servil::Mode::Plain,
                    black_box(blocks),
                );
                consume(hash.as_bytes());
            }
        }
        return;
    }
    let input = if batch { input } else { &input[..message_len] };
    match algorithm {
        Algorithm::Blake3 => {
            // The crate's hidden batch function hashes each message as one
            // chunk: longer messages, as a program would, one call each.
            if !batch || message_len > blake3::guts::CHUNK_LEN {
                each_message(
                    input,
                    message_len,
                    iterations,
                    |m| *blake3::hash(m).as_bytes(),
                    consume,
                )
            } else {
                blake3_batch(input, message_len, None, iterations, consume)
            }
        }
        Algorithm::Sha256 => each_message(
            input,
            message_len,
            iterations,
            |m| Sha256::digest(m),
            consume,
        ),
        Algorithm::Sha3_256 => each_message(
            input,
            message_len,
            iterations,
            |m| {
                let digest: [u8; 32] = sha3::Sha3_256::digest(m).into();
                digest
            },
            consume,
        ),
        Algorithm::Sha256Vg => each_message(
            input,
            message_len,
            iterations,
            verified_garbage::hashes::sha256::Sha256::digest,
            consume,
        ),
        Algorithm::Sha3_256Vg => each_message(
            input,
            message_len,
            iterations,
            verified_garbage::hashes::sha3::Sha3_256::digest,
            consume,
        ),
        Algorithm::Sha1Dc => each_message(
            input,
            message_len,
            iterations,
            |m| {
                let result = sha1_checked::Sha1::try_digest(m);
                let mut digest = [0u8; 20];
                digest.copy_from_slice(result.hash());
                digest
            },
            consume,
        ),
        // A batch: a single message took its throughput call above.
        Algorithm::Blake3ServilSt => servil_batch(
            blocks.unwrap_or_else(|| servil_blocks(input)),
            messages,
            message_len,
            iterations,
            |b, l, o| {
                blake3_servil::throughput::hash_many(
                    blake3_servil::Mode::Plain,
                    &blake3_servil::throughput::Batch::from_blocks(b, l),
                    o,
                )
            },
            consume,
        ),
        Algorithm::Sha256CommonCrypto => each_message(
            input,
            message_len,
            iterations,
            |m| common_crypto::sha256(m),
            consume,
        ),
        Algorithm::Sha256Ring => each_message(
            input,
            message_len,
            iterations,
            |m| ring::digest::digest(&ring::digest::SHA256, m),
            consume,
        ),
        Algorithm::Blake3Rayon => {
            assert_eq!(
                messages, 1,
                "BLAKE3 mt takes no part in the many-messages use case"
            );
            each_message(
                input,
                message_len,
                iterations,
                |m| *blake3::Hasher::new().update_rayon(m).finalize().as_bytes(),
                consume,
            )
        }
        Algorithm::Blake3ServilMt => servil_batch(
            blocks.unwrap_or_else(|| servil_blocks(input)),
            messages,
            message_len,
            iterations,
            |b, l, o| {
                blake3_servil::throughput::hash_many_multithreaded(
                    blake3_servil::Mode::Plain,
                    &blake3_servil::throughput::Batch::from_blocks(b, l),
                    o,
                )
            },
            consume,
        ),
        Algorithm::Blake3CommonwareSt if !batch => each_message(
            input,
            message_len,
            iterations,
            |m| *commonware_cryptography_blake3::hash(m).as_bytes(),
            consume,
        ),
        Algorithm::Blake3CommonwareSt => commonware_st_batch(
            input,
            messages,
            message_len,
            iterations,
            commonware_cryptography_blake3::hash_pairs,
            commonware_cryptography_blake3::hash_many,
            commonware_cryptography_blake3::hash_many,
            consume,
        ),
        Algorithm::Blake3CommonwareMt if !batch => {
            use commonware_cryptography::Hasher as _;
            let strategy = commonware_rayon();
            each_message(
                input,
                message_len,
                iterations,
                |m| {
                    let mut digest = [0u8; 32];
                    digest.copy_from_slice(
                        commonware_cryptography_blake3::Blake3::hash_across(&[m], strategy)
                            .as_ref(),
                    );
                    digest
                },
                consume,
            )
        }
        Algorithm::Blake3CommonwareMt => {
            use commonware_cryptography::Hasher as _;
            let strategy = commonware_rayon();
            if message_len == 64 {
                let (chunks, rem) = input.as_chunks::<64>();
                debug_assert!(rem.is_empty() && chunks.len() == messages);
                for _ in 0..iterations {
                    let digests = commonware_cryptography_blake3::Blake3::hash_many(
                        black_box(chunks),
                        strategy,
                    );
                    for d in &digests {
                        consume(d.as_ref());
                    }
                }
            } else if message_len == 4096 {
                let (chunks, rem) = input.as_chunks::<4096>();
                debug_assert!(rem.is_empty() && chunks.len() == messages);
                for _ in 0..iterations {
                    let digests = commonware_cryptography_blake3::Blake3::hash_many(
                        black_box(chunks),
                        strategy,
                    );
                    for d in &digests {
                        consume(d.as_ref());
                    }
                }
            } else {
                let slices: Vec<&[u8]> = input.chunks_exact(message_len).collect();
                for _ in 0..iterations {
                    let digests = commonware_cryptography_blake3::Blake3::hash_many(
                        black_box(&slices),
                        strategy,
                    );
                    for d in &digests {
                        consume(d.as_ref());
                    }
                }
            }
        }
        Algorithm::Sha256Commonware if !batch => each_message(
            input,
            message_len,
            iterations,
            commonware_cryptography_sha2::sha256::hash,
            consume,
        ),
        Algorithm::Sha256Commonware => commonware_st_batch(
            input,
            messages,
            message_len,
            iterations,
            commonware_cryptography_sha2::sha256::hash_many,
            commonware_cryptography_sha2::sha256::hash_many,
            commonware_cryptography_sha2::sha256::hash_many,
            consume,
        ),
        Algorithm::Sha3_256Commonware if !batch => each_message(
            input,
            message_len,
            iterations,
            commonware_cryptography_keccak::hash,
            consume,
        ),
        Algorithm::Sha3_256Commonware => commonware_st_batch(
            input,
            messages,
            message_len,
            iterations,
            commonware_cryptography_keccak::hash_many,
            commonware_cryptography_keccak::hash_many,
            commonware_cryptography_keccak::hash_many,
            consume,
        ),
    }
}

/*
 * A collection (COLLECTIONS): `iterations` passes over its items, laid out
 * one after another in `input`, each item hashed by the contender's
 * one-message call (hash_in_memory), its hash to `consume`.
 */
/// A collection point's items: each (offset, length) in its input, made once.
fn items_of(point: Point, input: &[u8]) -> &'static [(usize, usize)] {
    static ITEMS: [std::sync::OnceLock<Vec<(usize, usize)>>; COLLECTION_COUNT] =
        [const { std::sync::OnceLock::new() }; COLLECTION_COUNT];
    let index = collection_index(point);
    assert_eq!(
        input.len(),
        input_len(point),
        "the collection's messages, each in its whole blocks, fill its input"
    );
    ITEMS[index].get_or_init(|| collection_items(COLLECTIONS[index].1))
}

/// The COLLECTIONS entry a collection point measures.
fn collection_index(point: Point) -> usize {
    COLLECTIONS
        .iter()
        .position(|(label, _)| *label == point.label)
        .expect("a collection's point")
}

/// The bytes a point's input takes: a collection's layout, each message in
/// its own whole blocks; any other point's bytes. (A point's bytes are its
/// work: what a speed divides by.)
fn input_len(point: Point) -> usize {
    match point.use_case {
        UseCase::Collection | UseCase::ContinuousCollection => {
            collection_layout_bytes(COLLECTIONS[collection_index(point)].1)
        }
        // A message in blocks comes with its whole blocks.
        use_case if use_case.in_blocks() => point.bytes.next_multiple_of(BLOCK_LEN),
        _ => point.bytes,
    }
}

/*
 * A collection pipelined (UseCase::ContinuousCollection): `iterations`
 * passes over its items, one after another, each read into a buffer of the
 * program's, then hashed, its digest into `consume`. BLAKE3-Servil mt reads
 * each straight into Pipeline rooms and hashes on its workers while the
 * next is read; every other hash, on the program's thread
 * after reading it, as it hashes one message in memory.
 */
#[inline(always)]
fn hash_continuous_collection(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    let items = items_of(point, input);
    if algorithm == Algorithm::Blake3ServilMt {
        return pipeline::messages(
            (0..iterations).flat_map(|_| {
                items
                    .iter()
                    .map(|&(offset, len)| &input[offset..offset + len])
            }),
            consume,
        );
    }
    #[cfg(servil_blocks_copy_from_slice)]
    if algorithm == Algorithm::Blake3ServilSt {
        let longest = items.iter().map(|&(_, len)| len).max().unwrap_or(0);
        let mut block_buf = take_block_buffer(longest.div_ceil(BLOCK_LEN).max(1));
        for _ in 0..iterations {
            for &(offset, len) in items {
                let blocks = blake3_servil::throughput::Blocks::copy_from_slice(
                    &mut block_buf,
                    black_box(&input[offset..offset + len]),
                );
                let hash = blake3_servil::throughput::hash_blocks(
                    blake3_servil::Mode::Plain,
                    black_box(blocks),
                );
                consume(hash.as_bytes());
            }
        }
        keep_block_buffer(block_buf);
        return;
    }
    let longest = items.iter().map(|&(_, len)| len).max().unwrap_or(0);
    let mut buffers = take_buffers(1, longest + BLOCK_SPARE);
    for _ in 0..iterations {
        for &(offset, len) in items {
            let buffer = &mut buffers[0];
            let at = block_message(buffer, black_box(&input[offset..offset + len]));
            hash_in_memory(
                algorithm,
                &buffer[at..][..len.next_multiple_of(BLOCK_LEN)],
                Point::one("", len),
                1,
                &mut consume,
            );
        }
    }
    keep_buffers(1, longest + BLOCK_SPARE, buffers);
}

#[inline(always)]
fn hash_collection(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    let items = items_of(point, input);
    if matches!(
        algorithm,
        Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt
    ) {
        // BLAKE3-Servil's call for a collection: every item in one call.
        let each = if algorithm == Algorithm::Blake3ServilSt {
            blake3_servil::throughput::hash_each
        } else {
            blake3_servil::throughput::hash_each_multithreaded
        };
        // Each item in its whole zero-padded blocks (the collection's layout),
        // sliced from one checked Block view of the collection.
        let all_blocks = servil_blocks(input);
        let slices: Vec<blake3_servil::throughput::Blocks<'_>> = items
            .iter()
            .map(|&(offset, len)| {
                assert_eq!(
                    offset % BLOCK_LEN,
                    0,
                    "collection item starts at a block boundary"
                );
                let start = offset / BLOCK_LEN;
                let count = len.next_multiple_of(BLOCK_LEN) / BLOCK_LEN;
                servil_blocks_msg(&all_blocks[start..start + count], len)
            })
            .collect();
        let mut digests = take_batch_digests(slices.len());
        let out = &mut digests[..slices.len()];
        for _ in 0..iterations {
            each(blake3_servil::Mode::Plain, black_box(&slices), out);
            for digest in out.iter() {
                consume(digest);
            }
        }
        keep_batch_digests(digests);
        return;
    }
    if matches!(
        algorithm,
        Algorithm::Blake3CommonwareSt
            | Algorithm::Blake3CommonwareMt
            | Algorithm::Sha256Commonware
            | Algorithm::Sha3_256Commonware
    ) {
        let slices: Vec<&[u8]> = items
            .iter()
            .map(|&(offset, len)| &input[offset..offset + len])
            .collect();
        match algorithm {
            Algorithm::Blake3CommonwareMt => {
                use commonware_cryptography::Hasher as _;
                let strategy = commonware_rayon();
                for _ in 0..iterations {
                    let digests = commonware_cryptography_blake3::Blake3::hash_many(
                        black_box(&slices),
                        strategy,
                    );
                    for digest in &digests {
                        consume(digest.as_ref());
                    }
                }
            }
            _ => {
                let mut digests = vec![[0u8; 32]; slices.len()];
                for _ in 0..iterations {
                    match algorithm {
                        Algorithm::Blake3CommonwareSt => {
                            commonware_cryptography_blake3::hash_many(
                                black_box(&slices),
                                &mut digests,
                            );
                        }
                        Algorithm::Sha256Commonware => {
                            commonware_cryptography_sha2::sha256::hash_many(
                                black_box(&slices),
                                &mut digests,
                            );
                        }
                        Algorithm::Sha3_256Commonware => {
                            commonware_cryptography_keccak::hash_many(
                                black_box(&slices),
                                &mut digests,
                            );
                        }
                        _ => unreachable!(),
                    }
                    for digest in &digests {
                        consume(digest);
                    }
                }
            }
        }
        return;
    }
    for _ in 0..iterations {
        for &(offset, len) in items {
            hash_in_memory(
                algorithm,
                &input[offset..offset + len.next_multiple_of(BLOCK_LEN)],
                Point::one("", len),
                1,
                &mut consume,
            );
        }
    }
}

/*
 * A long message in pieces: one message produced in PIECE_LEN pieces, each
 * copied from `input` as a read would (one copy when the message is
 * shorter, none when empty), then finalized; one digest per pass into
 * `consume`. The copy stands for a read, the cheapest one there is. Every
 * contender gets each piece read into a PIECE_LEN buffer and then hashes
 * it through its incremental API, so reading and hashing take turns.
 */
#[inline(always)]
fn hash_stream(algorithm: Algorithm, input: &[u8], iterations: usize, consume: impl FnMut(&[u8])) {
    hash_stream_from::<false>(algorithm, input, iterations, consume, |_, _| {});
}

/// The same incremental calls, with either the uniform read trace or the
/// receiving trace. The constant chooses the producer before the timed loop.
#[inline(always)]
fn hash_stream_from<const RECEIVING: bool>(
    algorithm: Algorithm,
    input: &[u8],
    iterations: usize,
    consume: impl FnMut(&[u8]),
    arrivals: impl Fn(&[u8], &mut dyn FnMut(&[u8])),
) {
    if RECEIVING && algorithm == Algorithm::Blake3ServilMt {
        return pipeline::receive(input, iterations, arrivals, consume);
    }
    each_stream::<RECEIVING>(algorithm, input, iterations, &arrivals, consume);
}

/*
 * Many messages at once (INTERLEAVED): `iterations` units of
 * INTERLEAVED.chunk bytes of pieces, each piece copied from `input` into
 * the program's piece buffer (as a receive writes it), then fed to its
 * message's incremental API; each message's hash, when it ends, goes to
 * `consume`.
 */
#[inline(always)]
fn hash_interleaved(
    algorithm: Algorithm,
    // A turn cell (its buffers the program's own between calls): BLAKE3
    // servil mt serves it through the Pipeline. The lent cell keeps the
    // synchronous call, as every lent cell does.
    turn: bool,
    spec: &'static InterleavedSpec,
    input: &[u8],
    budget: usize,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    use sha1_checked::digest::Update as _;
    use sha2::Digest as _;
    let key = algorithm.key();
    match algorithm {
        Algorithm::Blake3 => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            blake3::Hasher::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut blake3::Hasher, p| {
                    h.update(p);
                }),
            ),
            per_message(blake3::Hasher::new, |h| *h.finalize().as_bytes()),
            consume,
        ),
        Algorithm::Blake3Rayon => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            blake3::Hasher::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut blake3::Hasher, p| {
                    h.update_rayon(p);
                }),
            ),
            per_message(blake3::Hasher::new, |h| *h.finalize().as_bytes()),
            consume,
        ),
        Algorithm::Blake3ServilMt if turn => {
            // The Pipeline serves the arrivals: a Room per open message.
            // Its schedule is kept apart from the lent cell's Hashers.
            let key = "blake3-servil-mt turn";
            let turns = (key, spec.label);
            let mut consume = consume;
            each_interleaved(
                key,
                spec,
                input,
                budget,
                iterations,
                pipeline::TurnSlot::new,
                move |slots: &mut [pipeline::TurnSlot], arriving: &[(usize, &[u8])]| {
                    pipeline::turn_update(turns, slots, arriving)
                },
                move |slots: &mut [pipeline::TurnSlot],
                      ended: &[usize],
                      consume: &mut dyn FnMut(&[u8])| {
                    pipeline::turn_finish(turns, slots, ended, consume)
                },
                &mut consume,
            );
            pipeline::turn_drain(turns, spec.open, &mut consume)
        }
        Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt => {
            // The library's one call for a turn of pieces lent by many open
            // messages, made on the calling thread. mt's pool serves the
            // same arrivals through the Pipeline, in the turn cells above.
            let update = blake3_servil::throughput::update_each;
            let mut digests = Vec::new();
            each_interleaved(
                key,
                spec,
                input,
                budget,
                iterations,
                || new_servil_hasher(blake3_servil::Mode::Plain),
                read_into_buffer(spec, update),
                move |hashers: &mut [blake3_servil::convenience::Hasher],
                      ended: &[usize],
                      consume: &mut dyn FnMut(&[u8])| {
                    digests.resize(ended.len(), [0u8; 32]);
                    // finalize_each resets the ended hashers for their next message.
                    call_finalize_each(
                        (
                            blake3_servil::throughput::finalize_each,
                            blake3_servil::throughput::finalize_each,
                        ),
                        hashers,
                        ended,
                        &mut digests,
                    );
                    for digest in &digests {
                        consume(digest);
                    }
                },
                consume,
            )
        }
        Algorithm::Sha256 => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            Sha256::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut Sha256, p| sha2::Digest::update(h, p)),
            ),
            per_message(Sha256::new, |h| -> [u8; 32] { h.finalize().into() }),
            consume,
        ),
        Algorithm::Sha256Ring => {
            let new = || ring::digest::Context::new(&ring::digest::SHA256);
            each_interleaved(
                key,
                spec,
                input,
                budget,
                iterations,
                new,
                read_into_buffer(
                    spec,
                    per_piece(|h: &mut ring::digest::Context, p| h.update(p)),
                ),
                per_message(new, |h| {
                    let mut digest = [0u8; 32];
                    digest.copy_from_slice(h.finish().as_ref());
                    digest
                }),
                consume,
            )
        }
        Algorithm::Sha256CommonCrypto => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            common_crypto::Sha256State::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut common_crypto::Sha256State, p| h.update(p)),
            ),
            per_message(common_crypto::Sha256State::new, |h| h.finish()),
            consume,
        ),
        Algorithm::Sha1Dc => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            sha1_checked::Sha1::new,
            read_into_buffer(spec, per_piece(|h: &mut sha1_checked::Sha1, p| h.update(p))),
            per_message(sha1_checked::Sha1::new, |h| {
                let mut digest = [0u8; 20];
                digest.copy_from_slice(h.try_finalize().hash());
                digest
            }),
            consume,
        ),
        Algorithm::Sha3_256 => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            sha3::Sha3_256::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut sha3::Sha3_256, p| sha3::Digest::update(h, p)),
            ),
            per_message(sha3::Sha3_256::new, |h| -> [u8; 32] { h.finalize().into() }),
            consume,
        ),
        Algorithm::Sha256Vg => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            verified_garbage::hashes::sha256::Sha256::default,
            read_into_buffer(
                spec,
                per_piece(|h: &mut verified_garbage::hashes::sha256::Sha256, p| h.update(p)),
            ),
            per_message(verified_garbage::hashes::sha256::Sha256::default, |h| {
                h.finalize()
            }),
            consume,
        ),
        Algorithm::Sha3_256Vg => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            verified_garbage::hashes::sha3::Sha3_256::default,
            read_into_buffer(
                spec,
                per_piece(|h: &mut verified_garbage::hashes::sha3::Sha3_256, p| h.update(p)),
            ),
            per_message(verified_garbage::hashes::sha3::Sha3_256::default, |h| {
                h.finalize()
            }),
            consume,
        ),
        Algorithm::Blake3CommonwareSt | Algorithm::Blake3CommonwareMt => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            commonware_cryptography_blake3::Hasher::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut commonware_cryptography_blake3::Hasher, p| {
                    h.update(p);
                }),
            ),
            per_message(commonware_cryptography_blake3::Hasher::new, |h| {
                *h.finalize().as_bytes()
            }),
            consume,
        ),
        Algorithm::Sha256Commonware => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            commonware_cryptography_sha2::sha256::Hasher::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut commonware_cryptography_sha2::sha256::Hasher, p| {
                    h.update(p);
                }),
            ),
            per_message(commonware_cryptography_sha2::sha256::Hasher::new, |h| {
                h.finalize()
            }),
            consume,
        ),
        Algorithm::Sha3_256Commonware => each_interleaved(
            key,
            spec,
            input,
            budget,
            iterations,
            commonware_cryptography_keccak::Hasher::new,
            read_into_buffer(
                spec,
                per_piece(|h: &mut commonware_cryptography_keccak::Hasher, p| {
                    h.update(p);
                }),
            ),
            per_message(commonware_cryptography_keccak::Hasher::new, |h| {
                h.finalize()
            }),
            consume,
        ),
    }
}

/// A turn's pieces through a contender's incremental API, one update each.
fn per_piece<S>(update: impl Fn(&mut S, &[u8])) -> impl Fn(&mut [S], &[(usize, &[u8])]) {
    move |states, pieces| {
        for &(i, piece) in pieces {
            update(&mut states[i], piece);
        }
    }
}

/// The messages that ended in a turn finished one at a time, each slot
/// left with a fresh state.
fn per_message<S, D: AsRef<[u8]>>(
    new: impl Fn() -> S,
    finish: impl Fn(S) -> D,
) -> impl FnMut(&mut [S], &[usize], &mut dyn FnMut(&[u8])) {
    move |states, ended, consume| {
        for &i in ended {
            consume(finish(std::mem::replace(&mut states[i], new())).as_ref());
        }
    }
}

/// The open messages of many messages at once and where the schedule
/// stands, kept from sample to sample on each thread, one per contender.
struct Schedule<S> {
    states: Vec<S>,
    left: Vec<usize>,
    piece: usize,
    opened: usize,
    source: usize,
}

thread_local! {
    /// Kept by contender and schedule.
    static SCHEDULES: std::cell::RefCell<Vec<((&'static str, &'static str), Box<dyn std::any::Any>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[allow(clippy::too_many_arguments)]
fn each_interleaved<S: 'static>(
    key: &'static str,
    spec: &'static InterleavedSpec,
    input: &[u8],
    budget: usize,
    iterations: usize,
    new: impl Fn() -> S,
    update: impl Fn(&mut [S], &[(usize, &[u8])]),
    mut finish: impl FnMut(&mut [S], &[usize], &mut dyn FnMut(&[u8])),
    mut consume: impl FnMut(&[u8]),
) {
    let longest = spec.pieces.iter().copied().max().unwrap();
    let key = (key, spec.label);
    assert!(
        input.len() >= budget && input.len() > longest,
        "the pieces come from a source of a call's budget, longer than a piece"
    );
    assert!(
        spec.turn_pieces <= spec.open,
        "a turn holds at most one piece of each open message"
    );
    let kept = SCHEDULES.with(|all| {
        let mut all = all.borrow_mut();
        all.iter()
            .position(|(k, _)| *k == key)
            .map(|i| all.swap_remove(i).1)
    });
    let mut schedule: Schedule<S> = match kept {
        Some(any) => *any.downcast().expect("one schedule type per contender"),
        None => Schedule {
            states: (0..spec.open).map(|_| new()).collect(),
            left: (0..spec.open)
                .map(|n| spec.messages[n % spec.messages.len()])
                .collect(),
            piece: 0,
            opened: spec.open,
            source: 0,
        },
    };
    let mut pieces: Vec<(usize, &[u8])> = Vec::with_capacity(spec.turn_pieces);
    let mut ended: Vec<usize> = Vec::with_capacity(spec.turn_pieces);
    for _ in 0..iterations {
        let mut budget = budget;
        while budget > 0 {
            // A turn: up to turn_pieces pieces, each arriving from the source;
            // `update` reads each into the contender's own storage.
            pieces.clear();
            ended.clear();
            while pieces.len() < spec.turn_pieces && budget > 0 {
                let slot = schedule.piece % spec.open;
                let len = spec.pieces[schedule.piece % spec.pieces.len()]
                    .min(schedule.left[slot])
                    .min(budget);
                schedule.piece += 1;
                if schedule.source + len > input.len() {
                    schedule.source = 0;
                }
                pieces.push((
                    slot,
                    &black_box(input)[schedule.source..schedule.source + len],
                ));
                schedule.source += len;
                schedule.left[slot] -= len;
                budget -= len;
                if schedule.left[slot] == 0 {
                    ended.push(slot);
                    schedule.left[slot] = spec.messages[schedule.opened % spec.messages.len()];
                    schedule.opened += 1;
                }
            }
            update(&mut schedule.states, black_box(&pieces));
            finish(&mut schedule.states, &ended, &mut consume);
        }
    }
    SCHEDULES.with(|all| all.borrow_mut().push((key, Box::new(schedule))));
}

/// A turn's pieces read into the program's piece buffer, each into its own
/// place (as a receive writes them), then handed to `update` together: how
/// every contender takes a turn.
fn read_into_buffer<S>(
    spec: &'static InterleavedSpec,
    update: impl Fn(&mut [S], &[(usize, &[u8])]),
) -> impl Fn(&mut [S], &[(usize, &[u8])]) {
    let longest = spec.pieces.iter().copied().max().unwrap();
    move |states, arriving| {
        let mut buffer = STREAM_BUFFER.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
        if buffer.len() < spec.turn_pieces * longest {
            buffer = written(spec.turn_pieces * longest, 1u8);
        }
        let mut at = 0;
        let mut turn: Vec<(usize, usize, usize)> = Vec::with_capacity(spec.turn_pieces);
        for &(slot, piece) in arriving {
            buffer[at..at + piece.len()].copy_from_slice(piece);
            turn.push((slot, at, piece.len()));
            at += piece.len();
        }
        let pieces: Vec<(usize, &[u8])> = turn
            .iter()
            .map(|&(slot, at, len)| (slot, &buffer[at..at + len]))
            .collect();
        update(states, black_box(&pieces));
        STREAM_BUFFER.with(|kept| *kept.borrow_mut() = buffer);
    }
}

/*
 * The continuous messages use case: `iterations` messages, each a copy of
 * `input` read into a buffer of the program's (a memory copy, the
 * cheapest read) in pieces of up to PIECE_LEN, then hashed, its digest
 * into `consume`. Every contender but BLAKE3-Servil's multithreaded one
 * hashes each message after reading it, one call for a message of up to
 * PIECE_LEN, its incremental API per piece for a longer one, so reading
 * and hashing take turns; BLAKE3-Servil's Pipeline lends rooms to the
 * producer and hashes committed bytes while the next are read.
 */
/// THE BENCHMARKS REPRESENT THIS IN TWO DIFFERENT WAYS TO USERS (the
/// map's and the report's "buffers owned" and "buffers lent" rows), so if
/// you change the way these cells call a contender (this predicate, or
/// hash_continuous_messages, hash_continuous_batches, hash_lent), you need
/// to update the benchmarks: FROZEN.md's calls, and how the two rows are
/// measured and drawn. Where it holds, the run measures such an owned cell
/// once, as its lent twin (lent_twin).
///
/// Whether a contender's continuous cell with buffers owned runs the same
/// calls on the same input as its cell with buffers lent, at a message of
/// `len` bytes (a batch: `None`): synchronous contenders at messages that
/// arrive in one buffer (up to PIECE_LEN), and at batches. Servil mt's
/// owned cells use Pipeline while its lent cells keep synchronous calls.
fn owned_runs_lent(algorithm: Algorithm, len: Option<usize>) -> bool {
    algorithm != Algorithm::Blake3ServilMt && len.is_none_or(|len| len <= PIECE_LEN)
}

/// Each owned cell measured as its lent twin (lent_twin) takes the twin's
/// sample size: its calls, and so its work a sample, are the twin's. A
/// sizes file (--calibrate-only) written before this held 1 for those
/// cells, which `regress` gave both sides (merge_sizes: the old side's
/// size): a new side that measures such a cell itself (a contender whose
/// owned calls changed) then timed one call a sample, a stream opened and
/// finished per message (bench #133: +72% read where it was -93%).
fn twins_take_their_sizes(roster: &Roster, batch_iterations: &mut [Vec<usize>]) {
    for (a, sizes) in batch_iterations.iter_mut().enumerate() {
        for p in 0..POINT_COUNT {
            if let Some(t) = roster
                .measures_cell(roster.algorithms[a], p)
                .then(|| lent_twin(roster, roster.algorithms[a], p))
                .flatten()
            {
                sizes[p] = sizes[t];
            }
        }
    }
}

/// The lent cell whose samples stand for an owned cell in this run: where
/// the two run the same calls (owned_runs_lent) and the run measures the
/// lent one, the owned cell is not measured again, and its samples are the
/// lent cell's (Zooko, October 31, 2026: one measurement, shown in both
/// rows, where two measurements of it differed by up to 40% in a run).
fn lent_twin(roster: &Roster, algorithm: Algorithm, point_index: usize) -> Option<usize> {
    let point = POINTS[point_index];
    let (lent, len) = match point.use_case {
        UseCase::ContinuousMessages => (UseCase::LentMessages, Some(point.bytes)),
        UseCase::ContinuousBatches => (UseCase::LentBatches, None),
        _ => return None,
    };
    if !owned_runs_lent(algorithm, len) {
        return None;
    }
    let twin = POINTS
        .iter()
        .position(|p| p.use_case == lent && p.label == point.label)?;
    roster.measures_cell(algorithm, twin).then_some(twin)
}

#[inline(always)]
fn hash_continuous_messages(
    algorithm: Algorithm,
    blocks: &[u8],
    len: usize,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    // The message's `len` bytes; `blocks`, its whole blocks (UseCase::in_blocks).
    let input = &blocks[..len];
    if algorithm == Algorithm::Blake3ServilMt {
        return pipeline::messages(std::iter::repeat_n(input, iterations), consume);
    }
    if !owned_runs_lent(algorithm, Some(len)) {
        return hash_stream(algorithm, input, iterations, consume);
    }
    // The lent cell's calls (owned_runs_lent): each message read into a
    // kept buffer, then hashed through the one-shot call.
    let one = Point {
        label: "",
        bytes: len,
        messages: 1,
        use_case: UseCase::LentMessages,
    };
    hash_lent(algorithm, input, one, iterations, consume)
}

#[inline(always)]
fn hash_continuous_keyed_messages(
    algorithm: Algorithm,
    blocks: &[u8],
    len: usize,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    let input = &blocks[..len];
    if algorithm == Algorithm::Blake3ServilMt {
        return pipeline::keyed_messages(
            (0..iterations).map(|i| (input, &PER_MESSAGE_KEYS[i & 1])),
            consume,
        );
    }
    if algorithm == Algorithm::Blake3ServilSt && len <= PIECE_LEN {
        let mut block_buf = take_block_buffer(len.next_multiple_of(BLOCK_LEN) / BLOCK_LEN);
        for i in 0..iterations {
            let key = black_box(&PER_MESSAGE_KEYS[i & 1]);
            #[cfg(servil_blocks_copy_from_slice)]
            let blocks = blake3_servil::throughput::Blocks::copy_from_slice(
                &mut block_buf,
                black_box(input),
            );
            #[cfg(not(servil_blocks_copy_from_slice))]
            let blocks = {
                let bytes = blake3_servil::throughput::Block::bytes_mut(&mut block_buf);
                bytes[..len].copy_from_slice(black_box(input));
                blake3_servil::throughput::Blocks::from_mut(&mut block_buf, len)
            };
            let hash = blake3_servil::throughput::hash_blocks(
                blake3_servil::Mode::Keyed(key),
                black_box(blocks),
            );
            consume(hash.as_bytes());
        }
        keep_block_buffer(block_buf);
        return;
    }
    let piece_cap = if algorithm == Algorithm::Blake3Rayon {
        len
    } else {
        len.min(PIECE_LEN)
    };
    let buf_len = piece_cap + BLOCK_SPARE;
    let mut buffers = take_buffers(1, buf_len);
    for i in 0..iterations {
        let key = black_box(&PER_MESSAGE_KEYS[i & 1]);
        let buffer = &mut buffers[0];
        match algorithm {
            Algorithm::Blake3ServilSt => {
                let mut hasher = new_servil_hasher(blake3_servil::Mode::Keyed(key));
                for piece in black_box(input).chunks(PIECE_LEN) {
                    buffer.clear();
                    buffer.extend_from_slice(piece);
                    hasher.update(buffer);
                }
                consume(hasher.finalize().as_bytes());
            }
            Algorithm::Blake3 if len <= PIECE_LEN => {
                buffer.clear();
                buffer.extend_from_slice(black_box(input));
                let hash = blake3::keyed_hash(key, buffer);
                consume(hash.as_bytes());
            }
            Algorithm::Blake3 => {
                let mut hasher = blake3::Hasher::new_keyed(key);
                for piece in black_box(input).chunks(PIECE_LEN) {
                    buffer.clear();
                    buffer.extend_from_slice(piece);
                    hasher.update(buffer);
                }
                consume(hasher.finalize().as_bytes());
            }
            Algorithm::Blake3Rayon => {
                buffer.clear();
                buffer.extend_from_slice(black_box(input));
                let mut hasher = blake3::Hasher::new_keyed(key);
                hasher.update_rayon(buffer);
                consume(hasher.finalize().as_bytes());
            }
            Algorithm::Blake3CommonwareSt if len <= PIECE_LEN => {
                buffer.clear();
                buffer.extend_from_slice(black_box(input));
                let hash = commonware_cryptography_blake3::keyed_hash(key, buffer);
                consume(hash.as_bytes());
            }
            Algorithm::Blake3CommonwareSt => {
                let mut hasher = commonware_cryptography_blake3::Hasher::new_keyed(key);
                for piece in black_box(input).chunks(PIECE_LEN) {
                    buffer.clear();
                    buffer.extend_from_slice(piece);
                    hasher.update(buffer);
                }
                consume(hasher.finalize().as_bytes());
            }
            _ => unreachable!("ContinuousKeyedMessages measures only BLAKE3 contenders"),
        }
    }
    keep_buffers(1, buf_len, buffers);
}

/*
 * The continuous batches use case: `iterations` batches, each a copy of
 * `input` read into a buffer of the program's, then hashed, the batch's
 * digests into `consume`. Every contender but BLAKE3-Servil's
 * multithreaded one hashes each batch after reading it, as it hashes a
 * batch in memory (hash_batch); BLAKE3-Servil's Pipeline takes owned
 * batches and digest boxes, returning both for reuse after completion.
 */
#[inline(always)]
fn hash_continuous_batches(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    if algorithm == Algorithm::Blake3ServilMt {
        return pipeline::batches(input, point.messages, iterations, consume);
    }
    // The lent cell's calls (owned_runs_lent): each batch read into a kept
    // buffer, then hashed through the batch call (the point's own use
    // case: in blocks and a batch, as the lent one is).
    hash_lent(algorithm, input, point, iterations, consume)
}

/// The producer lends a whole message or batch for one synchronous call.
/// Each read is timed; the kept buffer and digest space avoid allocation
/// after calibration, just as the queue's producer does.
#[inline(always)]
fn hash_lent(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    if matches!(
        algorithm,
        Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt
    ) && point.use_case == UseCase::LentMessages
    {
        let len = point.bytes;
        let msg = &input[..len];
        let mut block_buf = take_block_buffer(len.div_ceil(BLOCK_LEN).max(1));
        for _ in 0..iterations {
            #[cfg(all(servil_blocks_copy_from_slice, servil_hash_blocks_mt))]
            let hash = {
                let blocks = blake3_servil::throughput::Blocks::copy_from_slice(
                    &mut block_buf,
                    black_box(msg),
                );
                if algorithm == Algorithm::Blake3ServilMt {
                    blake3_servil::throughput::hash_blocks_multithreaded(
                        blake3_servil::Mode::Plain,
                        black_box(blocks),
                    )
                } else {
                    blake3_servil::throughput::hash_blocks(
                        blake3_servil::Mode::Plain,
                        black_box(blocks),
                    )
                }
            };
            #[cfg(not(all(servil_blocks_copy_from_slice, servil_hash_blocks_mt)))]
            let hash = {
                let bytes = blake3_servil::throughput::Block::bytes_mut(&mut block_buf);
                bytes[..len].copy_from_slice(black_box(msg));
                if algorithm == Algorithm::Blake3ServilMt {
                    #[cfg(servil_hash_blocks_mt)]
                    let hash_mt = blake3_servil::throughput::hash_blocks_multithreaded;
                    #[cfg(not(servil_hash_blocks_mt))]
                    let hash_mt = blake3_servil::throughput::hash_multithreaded;
                    call_hash_multithreaded_lent(hash_mt, &mut block_buf, len)
                } else {
                    let blocks = blake3_servil::throughput::Blocks::from_mut(&mut block_buf, len);
                    blake3_servil::throughput::hash_blocks(
                        blake3_servil::Mode::Plain,
                        black_box(blocks),
                    )
                }
            };
            consume(hash.as_bytes());
        }
        keep_block_buffer(block_buf);
        return;
    }
    // Messages and batches lent alike are in blocks (UseCase::in_blocks),
    // and hash_in_memory reads nothing else of the use case.
    let msg = if point.use_case == UseCase::LentMessages {
        &input[..point.bytes]
    } else {
        input
    };
    let buf_len = msg.len() + BLOCK_SPARE;
    let mut buffers = take_buffers(1, buf_len);
    for _ in 0..iterations {
        let buffer = &mut buffers[0];
        let at = block_message(buffer, black_box(msg));
        hash_in_memory(
            algorithm,
            &buffer[at..][..msg.len().next_multiple_of(BLOCK_LEN)],
            point,
            1,
            &mut consume,
        );
    }
    keep_buffers(1, buf_len, buffers);
}

/*
 * A Merkle tree (UseCase::MerkleTree, MERKLE): `iterations` trees, each
 * over the point's leaves written into the program's kept buffer (the
 * prover producing its codeword in place), then hashed layer by layer
 * with the contender's batch call (hash_messages): the leaves, then each
 * layer of parents, a parent two children's digests side by side, to the
 * root, every layer kept in buffers of the program's; the root into
 * `consume`.
 */
/*
 * A tree's two kinds of node hash, kept apart (Zooko, October 19): were a
 * leaf hashed as a parent is, a parent's two child digests would pass for
 * a leaf, and a proof could open a leaf the tree never held (the standard
 * Merkle tree vulnerability). The BLAKE3 contenders hash leaves and
 * parents as keyed hashes under two keys derived from their contexts,
 * BLAKE3's own domain separation, at a batch call's speed; every other
 * hash prefixes a byte, 0x00 to a leaf and 0x01 to a parent (RFC 6962).
 */
#[derive(Clone, Copy, PartialEq, Debug)]
enum Node {
    Leaf,
    Parent,
}

impl Node {
    fn key(self) -> &'static [u8; 32] {
        static KEYS: std::sync::LazyLock<[[u8; 32]; 2]> = std::sync::LazyLock::new(|| {
            [
                blake3::derive_key("bench-hashes 2026-10-19 Merkle tree leaf", b""),
                blake3::derive_key("bench-hashes 2026-10-19 Merkle tree parent", b""),
            ]
        });
        &KEYS[self as usize]
    }

    fn prefix(self) -> u8 {
        self as u8
    }
}

/// One layer of a tree: `input`'s messages of `message_len` bytes hashed as
/// `node`s, each contender's way (Node), every digest into `consume`.
#[inline(always)]
fn hash_tree_layer(
    algorithm: Algorithm,
    input: &[u8],
    message_len: usize,
    node: Node,
    consume: impl FnMut(&[u8]),
) {
    use sha1_checked::digest::Update as _;
    use sha2::Digest as _;
    assert_blocks_aligned(input);
    let messages = input.len() / message_len;
    let prefix = [node.prefix()];
    match algorithm {
        Algorithm::Blake3 => blake3_batch(input, message_len, Some(node.key()), 1, consume),
        Algorithm::Blake3ServilSt => servil_batch(
            servil_blocks(input),
            messages,
            message_len,
            1,
            |b, l, o| {
                blake3_servil::throughput::hash_many(
                    blake3_servil::Mode::Keyed(node.key()),
                    &blake3_servil::throughput::Batch::from_blocks(b, l),
                    o,
                )
            },
            consume,
        ),
        Algorithm::Blake3ServilMt => servil_batch(
            servil_blocks(input),
            messages,
            message_len,
            1,
            |b, l, o| {
                blake3_servil::throughput::hash_many_multithreaded(
                    blake3_servil::Mode::Keyed(node.key()),
                    &blake3_servil::throughput::Batch::from_blocks(b, l),
                    o,
                )
            },
            consume,
        ),
        Algorithm::Sha256 => each_message(
            input,
            message_len,
            1,
            |m| -> [u8; 32] {
                Sha256::new()
                    .chain_update(prefix)
                    .chain_update(m)
                    .finalize()
                    .into()
            },
            consume,
        ),
        Algorithm::Sha3_256 => each_message(
            input,
            message_len,
            1,
            |m| -> [u8; 32] {
                sha3::Sha3_256::new()
                    .chain_update(prefix)
                    .chain_update(m)
                    .finalize()
                    .into()
            },
            consume,
        ),
        Algorithm::Sha256Vg => each_message(
            input,
            message_len,
            1,
            |m| {
                let mut h = verified_garbage::hashes::sha256::Sha256::default();
                h.update(&prefix);
                h.update(m);
                h.finalize()
            },
            consume,
        ),
        Algorithm::Sha3_256Vg => each_message(
            input,
            message_len,
            1,
            |m| {
                let mut h = verified_garbage::hashes::sha3::Sha3_256::default();
                h.update(&prefix);
                h.update(m);
                h.finalize()
            },
            consume,
        ),
        Algorithm::Sha256Ring => each_message(
            input,
            message_len,
            1,
            |m| {
                let mut context = ring::digest::Context::new(&ring::digest::SHA256);
                context.update(&prefix);
                context.update(m);
                context.finish()
            },
            consume,
        ),
        Algorithm::Sha256CommonCrypto => each_message(
            input,
            message_len,
            1,
            |m| {
                common_crypto::sha256_pieces(&mut |piece: &mut dyn FnMut(&[u8])| {
                    piece(&prefix);
                    piece(m);
                })
            },
            consume,
        ),
        Algorithm::Sha1Dc => each_message(
            input,
            message_len,
            1,
            |m| {
                let mut hasher = sha1_checked::Sha1::new();
                hasher.update(&prefix);
                hasher.update(m);
                let mut digest = [0u8; 20];
                digest.copy_from_slice(hasher.try_finalize().hash());
                digest
            },
            consume,
        ),
        Algorithm::Blake3CommonwareSt => each_message(
            input,
            message_len,
            1,
            |m| *commonware_cryptography_blake3::keyed_hash(node.key(), m).as_bytes(),
            consume,
        ),
        Algorithm::Sha256Commonware => each_message(
            input,
            message_len,
            1,
            |m| commonware_cryptography_sha2::sha256::hash_parts(&[&prefix, m]),
            consume,
        ),
        Algorithm::Sha3_256Commonware => each_message(
            input,
            message_len,
            1,
            |m| commonware_cryptography_keccak::hash_parts(&[&prefix, m]),
            consume,
        ),
        Algorithm::Blake3Rayon | Algorithm::Blake3CommonwareMt => {
            panic!("{} takes no part in a Merkle tree", algorithm.key())
        }
    }
}

#[inline(always)]
fn hash_merkle(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    let leaf_len = point.bytes / point.messages;
    assert!(
        point.messages.is_power_of_two() && input.len() == point.messages * leaf_len,
        "a tree's leaves are a power of two of one length"
    );
    if matches!(
        algorithm,
        Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt
    ) {
        if leaf_len < BLOCK_LEN {
            return hash_merkle_packed(algorithm, input, point, iterations, consume);
        }
        if leaf_len % BLOCK_LEN == 0 {
            return hash_merkle_block_leaves(
                algorithm, input, point, leaf_len, iterations, consume,
            );
        }
    }
    let depth = point.messages.trailing_zeros() as usize;
    /* The leaves, then each layer's digests: a buffer each, of its size. */
    let size = |k: usize| {
        if k == 0 {
            input.len()
        } else {
            (point.messages >> (k - 1)) * algorithm.digest_len()
        }
    };
    /* Every layer is a batch: each buffer starts its layer at a 64-byte
     * boundary (batch_start), at `at[k]`. */
    let mut buffers: Vec<Vec<u8>> = (0..depth + 2)
        .map(|k| take_buffers(1, size(k) + BLOCK_SPARE).pop().unwrap())
        .collect();
    let mut at = vec![0; depth + 2];
    for _ in 0..iterations {
        at[0] = block_start(&mut buffers[0]);
        buffers[0].extend_from_slice(black_box(input));
        let mut message_len = leaf_len;
        for layer in 0..=depth {
            let (done, rest) = buffers.split_at_mut(layer + 1);
            let (from, to) = (&done[layer][at[layer]..], &mut rest[0]);
            at[layer + 1] = block_start(to);
            let node = if layer == 0 { Node::Leaf } else { Node::Parent };
            hash_tree_layer(algorithm, from, message_len, node, |digest| {
                to.extend_from_slice(digest)
            });
            message_len = 2 * algorithm.digest_len();
        }
        consume(&buffers[depth + 1][at[depth + 1]..]);
    }
    for (k, buffer) in buffers.into_iter().enumerate() {
        keep_buffers(1, size(k) + BLOCK_SPARE, vec![buffer]);
    }
}

/// A tree over whole-block leaves (`leaf_len >= 64`, `leaf_len % 64 == 0`),
/// BLAKE3-Servil's way: the leaves are written once into a kept aligned buffer
/// (matching every other contender's leaf write), then each layer's digests
/// land directly in a kept `Packed<32>` whose `as_blocks()` view feeds the next
/// parent layer with zero intermediate digest copy.
#[inline(always)]
fn hash_merkle_block_leaves(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    leaf_len: usize,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    use blake3_servil::throughput::{Batch, Packed};
    let depth = point.messages.trailing_zeros() as usize;
    let hash_many = |mode: blake3_servil::Mode, batch: &Batch, out: &mut [[u8; 32]]| match algorithm
    {
        Algorithm::Blake3ServilSt => blake3_servil::throughput::hash_many(mode, batch, out),
        Algorithm::Blake3ServilMt => {
            blake3_servil::throughput::hash_many_multithreaded(mode, batch, out)
        }
        _ => unreachable!("the block-leaf tree is BLAKE3-Servil's"),
    };
    let mut leaf_buf = take_buffers(1, input.len() + BLOCK_SPARE).pop().unwrap();
    let mut layers: Vec<Packed<32>> = (0..=depth)
        .map(|k| take_packed::<32>(point.messages >> k))
        .collect();
    for _ in 0..iterations {
        let at = block_start(&mut leaf_buf);
        leaf_buf.extend_from_slice(black_box(input));
        let leaf_blocks = servil_blocks(&leaf_buf[at..]);
        let leaves = Batch::from_blocks(leaf_blocks, leaf_len);
        hash_many(
            blake3_servil::Mode::Keyed(Node::Leaf.key()),
            &leaves,
            &mut layers[0],
        );
        for k in 1..=depth {
            let (done, rest) = layers.split_at_mut(k);
            let parents = Batch::from_blocks(done[k - 1].as_blocks(), 2 * 32);
            hash_many(
                blake3_servil::Mode::Keyed(Node::Parent.key()),
                &parents,
                &mut rest[0],
            );
        }
        consume(layers[depth].as_flattened());
    }
    keep_buffers(1, input.len() + BLOCK_SPARE, vec![leaf_buf]);
    for layer in layers {
        keep_packed::<32>(layer);
    }
}

/// A tree over short packed leaves (16 or 32 bytes), BLAKE3-Servil's way:
/// the leaves written into a `Packed<N>` of their length (the program
/// producing them in place, as the other contenders write theirs into a
/// buffer), each layer's digests into a `Packed<32>` which, two by two, is
/// the next layer's batch of 64-byte parents (`as_blocks`): no copy into
/// blocks, every layer kept.
#[inline(always)]
fn hash_merkle_packed(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    match point.bytes / point.messages {
        16 => hash_merkle_packed_leaves::<16>(algorithm, input, point, iterations, consume),
        32 => hash_merkle_packed_leaves::<32>(algorithm, input, point, iterations, consume),
        other => unreachable!("unsupported packed Merkle leaf length {other}"),
    }
}

#[inline(always)]
fn hash_merkle_packed_leaves<const N: usize>(
    algorithm: Algorithm,
    input: &[u8],
    point: Point,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) where
    blake3_servil::throughput::Packed<N>: PackedKeep,
{
    use blake3_servil::throughput::{Batch, Packed};
    let depth = point.messages.trailing_zeros() as usize;
    let hash_many =
        |mode: blake3_servil::Mode, parents: &Batch, out: &mut [[u8; 32]]| match algorithm {
            Algorithm::Blake3ServilSt => blake3_servil::throughput::hash_many(mode, parents, out),
            Algorithm::Blake3ServilMt => {
                blake3_servil::throughput::hash_many_multithreaded(mode, parents, out)
            }
            _ => unreachable!("the packed tree is BLAKE3-Servil's"),
        };
    let hash_leaves = |leaves: &Packed<N>, out: &mut [[u8; 32]]| match algorithm {
        Algorithm::Blake3ServilSt => blake3_servil::throughput::hash_many(
            blake3_servil::Mode::Keyed(Node::Leaf.key()),
            leaves,
            out,
        ),
        Algorithm::Blake3ServilMt => blake3_servil::throughput::hash_many_multithreaded(
            blake3_servil::Mode::Keyed(Node::Leaf.key()),
            leaves,
            out,
        ),
        _ => unreachable!("the packed tree is BLAKE3-Servil's"),
    };
    /* The leaves and each layer's digests, kept from sample to sample. */
    let mut leaves = take_packed::<N>(point.messages);
    let mut layers: Vec<Packed<32>> = (0..=depth)
        .map(|k| take_packed::<32>(point.messages >> k))
        .collect();
    for _ in 0..iterations {
        leaves.as_flattened_mut().copy_from_slice(black_box(input));
        hash_leaves(&leaves, &mut layers[0]);
        for k in 1..=depth {
            let (done, rest) = layers.split_at_mut(k);
            let parents = Batch::from_blocks(done[k - 1].as_blocks(), 2 * 32);
            hash_many(
                blake3_servil::Mode::Keyed(Node::Parent.key()),
                &parents,
                &mut rest[0],
            );
        }
        consume(layers[depth].as_flattened());
    }
    keep_packed(leaves);
    for layer in layers {
        keep_packed::<32>(layer);
    }
}

thread_local! {
    /// Packed storage kept from sample to sample on each thread, by length
    /// and count (as INPUT_BUFFERS are): a fresh allocation would put its
    /// page faults inside the sample.
    static PACKED32: std::cell::RefCell<Vec<blake3_servil::throughput::Packed<32>>> = const { std::cell::RefCell::new(Vec::new()) };
    static PACKED16: std::cell::RefCell<Vec<blake3_servil::throughput::Packed<16>>> = const { std::cell::RefCell::new(Vec::new()) };
}

trait PackedKeep: Sized {
    fn kept() -> &'static std::thread::LocalKey<std::cell::RefCell<Vec<Self>>>;
    fn count(&self) -> usize;
    fn make(count: usize) -> Self;
}
impl PackedKeep for blake3_servil::throughput::Packed<32> {
    fn kept() -> &'static std::thread::LocalKey<std::cell::RefCell<Vec<Self>>> {
        &PACKED32
    }
    fn count(&self) -> usize {
        self.len()
    }
    fn make(count: usize) -> Self {
        Self::new(count)
    }
}
impl PackedKeep for blake3_servil::throughput::Packed<16> {
    fn kept() -> &'static std::thread::LocalKey<std::cell::RefCell<Vec<Self>>> {
        &PACKED16
    }
    fn count(&self) -> usize {
        self.len()
    }
    fn make(count: usize) -> Self {
        Self::new(count)
    }
}

/// This thread's kept packed storage of `count` messages, made the first time.
fn take_packed<const N: usize>(count: usize) -> blake3_servil::throughput::Packed<N>
where
    blake3_servil::throughput::Packed<N>: PackedKeep,
{
    <blake3_servil::throughput::Packed<N> as PackedKeep>::kept().with(|kept| {
        let mut kept = kept.borrow_mut();
        match kept.iter().position(|p| p.count() == count) {
            Some(i) => kept.swap_remove(i),
            None => <blake3_servil::throughput::Packed<N> as PackedKeep>::make(count),
        }
    })
}

fn keep_packed<const N: usize>(packed: blake3_servil::throughput::Packed<N>)
where
    blake3_servil::throughput::Packed<N>: PackedKeep,
{
    <blake3_servil::throughput::Packed<N> as PackedKeep>::kept()
        .with(|kept| kept.borrow_mut().push(packed));
}

thread_local! {
    /*
     * The continuous use cases' read buffers, kept from one sample to the
     * next on each thread, a set per count and length: a fresh allocation
     * of a large buffer would put its page faults inside the timed sample,
     * and one set shared by every cell had each cell free or grow the
     * last one's inside its own sample (SHA-256's 1 KiB messages took 2-5%
     * more cycles per byte after BLAKE3-Servil's queue's 1024 buffers,
     * September 28, 2026).
     */
    static INPUT_BUFFERS: std::cell::RefCell<crate::Map<(usize, usize), Vec<Vec<u8>>>> = std::cell::RefCell::new(crate::Map::default());
}

/// `count` empty buffers with room for `len` bytes, this thread's kept set
/// for the pair (made on first use); give them back with keep_buffers.
fn take_buffers(count: usize, len: usize) -> Vec<Vec<u8>> {
    let mut kept = INPUT_BUFFERS
        .with(|kept| kept.borrow_mut().remove(&(count, len)))
        .unwrap_or_default();
    assert!(
        kept.len() <= count,
        "a kept set holds the buffers taken for it"
    );
    kept.resize_with(count, || {
        let mut buffer = written(len, 1u8);
        buffer.clear();
        buffer
    });
    for buffer in &mut kept {
        buffer.clear();
    }
    kept
}

/*
 * A buffer of `len` bytes, every byte written, so its pages are mapped
 * before any sample: a kept buffer of a real program has met its first
 * use long before. vec![0; len] is no substitute: it takes zeroed pages
 * the system maps only at their first write, inside the first sample
 * (fork tmp/lentprobe: 330 against 217 μs a queue batch).
 */
fn written<T: Clone>(len: usize, value: T) -> Vec<T> {
    vec![value; len]
}

/*
 * Inputs in blocks (UseCase::in_blocks): every batch, and every message of
 * a cell where servil's call is a throughput call, starts at a 64-byte
 * boundary with whole 64-byte blocks behind it, for every contender alike
 * (Zooko, October 24: BLAKE3-Servil's throughput calls take their inputs as
 * Blocks, and the bench aligns the inputs of every cell that has a
 * performance-call contender). A message of the other cells starts where
 * the allocator puts it (glibc places a large one 16 bytes into a line), as
 * a real program's does. A kept buffer for blocks has BLOCK_SPARE bytes to
 * spare: the message is written from the first boundary within
 * (block_start) and padded with zeros to its last block's end
 * (block_message).
 */
const BLOCK_LEN: usize = 64;
const BLOCK_SPARE: usize = 2 * (BLOCK_LEN - 1);

/// Empties `buffer` back to its first 64-byte boundary, where its message
/// or batch is then written: the offset. The bytes before the boundary are
/// written once, the first time, and kept: the work of every later message
/// is the same whatever the buffer's address (writing them every time cost
/// 0 to 26 instructions a 64-byte message by the heap's offset, so a run's
/// count for the same code moved 4% with what else the process had
/// allocated: bench-hashes #144). With BLOCK_SPARE bytes beyond the input
/// in its capacity, the writes never move it.
fn block_start(buffer: &mut Vec<u8>) -> usize {
    let at = buffer.as_ptr().align_offset(BLOCK_LEN);
    assert!(
        at < BLOCK_LEN,
        "a byte buffer reaches a 64-byte boundary within 63 bytes"
    );
    if buffer.len() < at {
        buffer.resize(at, 0);
    } else {
        buffer.truncate(at);
    }
    at
}

/// `input` written into `buffer` in blocks: from its first boundary, then
/// zeros to its last block's end; the offset.
fn block_message(buffer: &mut Vec<u8>, input: &[u8]) -> usize {
    let at = block_start(buffer);
    buffer.extend_from_slice(input);
    buffer.resize(at + input.len().next_multiple_of(BLOCK_LEN), 0);
    at
}

/// `input` copied into blocks (block_message): the copy and its offset.
fn block_copy(input: &[u8]) -> (Vec<u8>, usize) {
    let mut copy = Vec::with_capacity(input.len() + BLOCK_SPARE);
    let at = block_message(&mut copy, input);
    (copy, at)
}

/// The placement of an input in blocks, at the contenders' door.
fn assert_blocks_aligned(input: &[u8]) {
    // An empty input's pointer says nothing of placement.
    assert!(
        input.is_empty() || input.as_ptr().align_offset(BLOCK_LEN) == 0,
        "an input in blocks starts at a 64-byte boundary"
    );
}

/// Whether an `in_blocks` point holds any message ending mid-block, so it
/// needs its own aligned copy with trailing bytes zeroed for `Blocks<'a>`.
fn point_needs_zero_padded_copy(point: Point) -> bool {
    point.use_case.in_blocks()
        && (point.use_case == UseCase::Collection
            || (!point.use_case.batch() && point.bytes % BLOCK_LEN != 0))
}

/// Aligned whole-block copy of `source` with every trailing padding byte past
/// each message's length zeroed (generated once outside timed intervals).
fn zero_padded_point_copy(point: Point, source: &[u8]) -> (Vec<u8>, usize) {
    let (mut copy, at) = block_copy(source);
    let slice = &mut copy[at..at + source.len()];
    if point.use_case == UseCase::Collection {
        for &(offset, len) in items_of(point, slice) {
            let end = offset + len.next_multiple_of(BLOCK_LEN);
            slice[offset + len..end].fill(0);
        }
    } else if point.bytes % BLOCK_LEN != 0 {
        slice[point.bytes..].fill(0);
    }
    (copy, at)
}

/// An input in blocks (a batch, or a message with its whole blocks) as
/// servil's throughput calls take it, using `Block::from_bytes` so alignment
/// and whole-block length remain enforced in release builds with no unsafe cast.
fn servil_blocks(blocks: &[u8]) -> &[blake3_servil::throughput::Block] {
    blake3_servil::throughput::Block::from_bytes(blocks).expect(
        "an input in blocks starts at a 64-byte boundary and consists of whole 64-byte blocks",
    )
}

/// One message of `len` bytes borrowed from already-zero-padded aligned blocks.
#[inline(always)]
fn servil_blocks_msg(
    blocks: &[blake3_servil::throughput::Block],
    len: usize,
) -> blake3_servil::throughput::Blocks<'_> {
    blake3_servil::throughput::Blocks::from_zero_padded(blocks, len)
        .expect("an input in blocks has zero-padded trailing bytes past its length")
}

fn keep_buffers(count: usize, len: usize, buffers: Vec<Vec<u8>>) {
    INPUT_BUFFERS.with(|kept| kept.borrow_mut().insert((count, len), buffers));
}

/*
 * How many buffers a continuous cell's warm-up covers (FROZEN.md): about
 * IN_FLIGHT_BYTES in all, or IN_FLIGHT_BUFFERS buffers, whichever is
 * fewer, and two at least: what a pipelined API holds in flight to cover
 * its round trip (Little's law: in flight = rate x round trip).
 */
const IN_FLIGHT_BYTES: usize = 1 << 20;
const IN_FLIGHT_BUFFERS: usize = 1024;

fn in_flight(buffer_len: usize) -> usize {
    (IN_FLIGHT_BYTES / buffer_len.max(1)).clamp(2, IN_FLIGHT_BUFFERS)
}

/// A producer hands one message's pieces to the incremental update callback
/// in order. Each workload owns its input preparation.
type Pieces<'a> = &'a mut dyn FnMut(&mut dyn FnMut(&[u8]));

/// `iterations` streams of `input` through the shared incremental API
/// adapter, each piece copied in order; every digest goes to `consume`.
#[inline(always)]
fn each_stream<const RECEIVING: bool>(
    algorithm: Algorithm,
    input: &[u8],
    iterations: usize,
    arrivals: &impl Fn(&[u8], &mut dyn FnMut(&[u8])),
    mut consume: impl FnMut(&[u8]),
) {
    /* The program's read buffer, kept from call to call (a fresh one per
     * message would put its allocation and zeroing, microseconds after the
     * gap, inside every short stream's time). */
    let mut buffer = STREAM_BUFFER.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
    if buffer.len() < PIECE_LEN {
        buffer = written(PIECE_LEN, 1u8);
    }
    for _ in 0..iterations {
        let mut pieces = |each: &mut dyn FnMut(&[u8])| {
            let mut copied = |piece: &[u8]| {
                buffer[..piece.len()].copy_from_slice(piece);
                each(black_box(&buffer[..piece.len()]));
            };
            if RECEIVING {
                arrivals(black_box(input), &mut copied);
            } else {
                for piece in black_box(input).chunks(PIECE_LEN) {
                    copied(piece);
                }
            }
        };
        incremental::hash(algorithm, &mut pieces, &mut consume);
    }
    STREAM_BUFFER.with(|kept| *kept.borrow_mut() = buffer);
}

thread_local! {
    /// The streaming use case's read buffer, kept as INPUT_BUFFERS are.
    static STREAM_BUFFER: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/*
 * What the benchmark asks of BLAKE3-Servil, by contender and use case:
 * BLAKE3-Servil's call and its usage pattern. FROZEN.md lists the same, with the
 * reasons; a test compares them. A change follows FROZEN.md's decision rules
 * and is recorded there. Keep the dispatch (hash_batch) calling exactly these.
 */
#[cfg(test)]
const SERVIL_CALLS: [(Algorithm, UseCase, &str); 40] = [
    (Algorithm::Blake3ServilSt, UseCase::IncrementalMessage, "convenience::Hasher::new(Mode::Plain, None), one update of the complete message, finalize and consume; fresh hasher per call after other work; same prepared-input copy and alignment as OneMessage"),
    (Algorithm::Blake3ServilMt, UseCase::IncrementalMessage, "convenience::Hasher::new(Mode::Plain, None), one throughput::update_multithreaded of the complete message, finalize and consume; fresh hasher per call after other work; same prepared-input copy and alignment as OneMessage"),
    (Algorithm::Blake3ServilSt, UseCase::LentIncrementalMessage, "convenience::Hasher::new(Mode::Plain, None), one update of the complete message, finalize and consume; fresh hasher per nonstop call; same kept-buffer input copy as LentMessages"),
    (Algorithm::Blake3ServilMt, UseCase::LentIncrementalMessage, "convenience::Hasher::new(Mode::Plain, None), one throughput::update_multithreaded of the complete message, finalize and consume; fresh hasher per nonstop call; same kept-buffer input copy as LentMessages"),
    (Algorithm::Blake3ServilSt, UseCase::ReceivingMessage, "convenience::Hasher::new(Mode::Plain, None), update per received fragment, finalize after the last; 1448 B, 4 KiB, 16 KiB and 64 KiB arrivals in a repeating cycle, cut at message end; a kept 64 KiB receive buffer; fixed arrival deadlines from the first fragment (saturated, 2 μs, 20 μs); reads, waits, updates and finalization timed together"),
    (Algorithm::Blake3ServilMt, UseCase::ReceivingMessage, "throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB); message with no length hint, received fragments accumulated directly in rooms, commit each full room and the final partial room, end, then consume the Hashed event before the next message; the same fragment trace and fixed deadlines as servil st; reads, waits, commits and completion timed together"),
    (Algorithm::Blake3ServilSt, UseCase::InterleavedTurn, "the Hashers of the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after other work: throughput::update_each, then throughput::finalize_each for the messages that ended in it"),
    (Algorithm::Blake3ServilSt, UseCase::IdleInterleavedTurn, "the Hashers of the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after idling: throughput::update_each, then throughput::finalize_each for the messages that ended in it"),
    (Algorithm::Blake3ServilMt, UseCase::InterleavedTurn, "the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after other work: throughput::Pipeline kept per producer (twice the open messages in message slots, and as many Rooms of 64 KiB and 16 more); a Room per open message whatever its length, each arriving piece read straight into it, a full Room committed, what is left committed when the message ends; every ended message's Hashed event consumed before the call returns"),
    (Algorithm::Blake3ServilMt, UseCase::IdleInterleavedTurn, "the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after idling: throughput::Pipeline kept per producer (twice the open messages in message slots, and as many Rooms of 64 KiB and 16 more); a Room per open message whatever its length, each arriving piece read straight into it, a full Room committed, what is left committed when the message ends; every ended message's Hashed event consumed before the call returns"),
    (Algorithm::Blake3ServilSt, UseCase::MerkleTree, "throughput::hash_many(Mode::Keyed(key), &Batch::from_blocks(layer, len), out) for each layer, a tree a sample: the leaves (256 B) written into a kept buffer and hashed under the leaf key, then each layer of parents (64 B, two children's digests) under the parent key into a kept buffer of its own, to the root; leaves of 32 or 16 bytes written into a kept Packed of their length and hashed as they are, each layer's digests into a kept Packed<32>, two by two the next layer's parents (as_blocks), with no copy into blocks"),
    (Algorithm::Blake3ServilMt, UseCase::MerkleTree, "throughput::hash_many_multithreaded(Mode::Keyed(key), &Batch::from_blocks(layer, len), out) for each layer, a tree a sample: the leaves (256 B) written into a kept buffer and hashed under the leaf key, then each layer of parents (64 B, two children's digests) under the parent key into a kept buffer of its own, to the root; leaves of 32 or 16 bytes written into a kept Packed of their length and hashed as they are, each layer's digests into a kept Packed<32>, two by two the next layer's parents (as_blocks), with no copy into blocks"),
    (Algorithm::Blake3ServilSt, UseCase::OneMessage, "convenience::hash(input), each call after other work"),
    (Algorithm::Blake3ServilSt, UseCase::ManyMessages, "throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after other work"),
    (Algorithm::Blake3ServilMt, UseCase::OneMessage, "throughput::hash_multithreaded(Mode::Plain, blocks, len), each call after other work"),
    (Algorithm::Blake3ServilMt, UseCase::ManyMessages, "throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after other work"),
    (Algorithm::Blake3ServilSt, UseCase::ManyLongMessages, "throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 4096), out), the batch borrowed in place, each call after other work"),
    (Algorithm::Blake3ServilMt, UseCase::ManyLongMessages, "throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 4096), out), the batch borrowed in place, each call after other work"),
    (Algorithm::Blake3ServilMt, UseCase::ContinuousMessages, "throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB); message, copy into rooms, commit, end; short messages share a room, each nonfinal commit of a long message fills a room; consume Hashed events at the message limit and drain every result before the sample ends"),
    (Algorithm::Blake3ServilMt, UseCase::ContinuousKeyedMessages, "throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB, separate from plain ContinuousMessages); message_with(Mode::Keyed(key)) alternating two keys per message, copy into rooms, commit, end; consume Hashed events at the message limit and drain every result before the sample ends"),
    (Algorithm::Blake3ServilMt, UseCase::ContinuousLentMessages, "throughput::Pipeline kept per producer (1024 message slots, 0 rooms, separate from room-fed ContinuousMessages); message, unsafe lent(message, input) with up to 1024 Lent guards in flight; consume Hashed events and drop each Lent guard at the message limit and drain every result before the sample ends"),
    (Algorithm::Blake3ServilMt, UseCase::ContinuousBatches, "throughput::Pipeline and owned Batch inputs and digest boxes kept per producer and batch size; about 1 MiB of input buffers, at least 2 and at most 1024; refill by one bulk copy, message, batch; consume each Batch event's digests before reusing its storage, drain every result before the sample ends"),
    (Algorithm::Blake3ServilSt, UseCase::ContinuousMessages, "throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, each read into a kept buffer of the program's in whole blocks and hashed on its thread (a Hasher fed 64 KiB pieces above 64 KiB)"),
    (Algorithm::Blake3ServilSt, UseCase::ContinuousKeyedMessages, "throughput::hash_blocks(Mode::Keyed(key), blocks, len), alternating two keys per message, each read into a kept buffer of the program's in whole blocks and hashed on its thread (a keyed Hasher fed 64 KiB pieces above 64 KiB)"),
    (Algorithm::Blake3ServilSt, UseCase::ContinuousLentMessages, "throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, lent directly in place with no extra copy"),
    (Algorithm::Blake3ServilSt, UseCase::ContinuousBatches, "throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, one batch after another, each read into a kept buffer of the program's and hashed on its thread"),
    (Algorithm::Blake3ServilMt, UseCase::ContinuousCollection, "throughput::Pipeline, the same rooms and calls as ContinuousMessages, the collection's items in order, each copied once into rooms; consume every item's Hashed event before the sample ends"),
    (Algorithm::Blake3ServilSt, UseCase::ContinuousCollection, "throughput::hash_blocks(Mode::Plain, blocks, len), the collection's messages one after another, each read into a kept buffer of the program's in whole blocks and hashed on its thread"),
    (Algorithm::Blake3ServilSt, UseCase::LentMessages, "throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, each read into a kept buffer in whole blocks and lent until the call returns"),
    (Algorithm::Blake3ServilSt, UseCase::Interleaved, "a Hasher per open message, 256 messages open at once, the pieces arriving in turns of 64, each read into its own kept buffer; throughput::update_each per turn, then throughput::finalize_each for the messages that ended in it, each buffer lent until the calls return"),
    (Algorithm::Blake3ServilSt, UseCase::Collection, "throughput::hash_each(Mode::Plain, items, out), every item of the collection in one call, in memory"),
    (Algorithm::Blake3ServilSt, UseCase::LentBatches, "throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, batches one after another, each read into a kept buffer and lent with kept digests until the call returns"),
    (Algorithm::Blake3ServilMt, UseCase::LentMessages, "throughput::hash_multithreaded(Mode::Plain, blocks, len), one message after another, each read into a kept buffer and lent until the call returns"),
    (Algorithm::Blake3ServilMt, UseCase::Interleaved, "a Hasher per open message, 256 messages open at once, the pieces arriving in turns of 64, each read into its own kept buffer; throughput::update_each per turn, then throughput::finalize_each for the messages that ended in it, each buffer lent until the calls return"),
    (Algorithm::Blake3ServilMt, UseCase::Collection, "throughput::hash_each_multithreaded(Mode::Plain, items, out), every item of the collection in one call, in memory"),
    (Algorithm::Blake3ServilMt, UseCase::LentBatches, "throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, batches one after another, each read into a kept buffer and lent with kept digests until the call returns"),
    (Algorithm::Blake3ServilSt, UseCase::IdleOneMessage, "convenience::hash(input), each call after idling"),
    (Algorithm::Blake3ServilSt, UseCase::IdleManyMessages, "throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after idling"),
    (Algorithm::Blake3ServilMt, UseCase::IdleOneMessage, "throughput::hash_multithreaded(Mode::Plain, blocks, len), each call after idling"),
    (Algorithm::Blake3ServilMt, UseCase::IdleManyMessages, "throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after idling"),
];

/// The frozen contract as text, from the code's own tables: FROZEN.md's
/// block must read the same (the test frozen_contract_matches_frozen_md).
#[cfg(test)]
fn frozen_contract() -> String {
    let mut text = String::new();
    for use_case in UseCase::ALL {
        let labels: Vec<&str> = POINTS
            .iter()
            .filter(|point| point.use_case == use_case)
            .map(|point| point.label)
            .collect();
        text += &format!("use case {use_case:?}: {}\n", labels.join(", "));
    }
    let keys = |scenarios: &[Scenario]| {
        scenarios
            .iter()
            .map(|scenario| scenario.key())
            .collect::<Vec<_>>()
            .join(", ")
    };
    text += &format!("receive trace: {}\n", receive::description());
    text += &format!("scenarios: {}\n", keys(&Scenario::ALL));
    let shared: Vec<String> = UseCase::ALL
        .into_iter()
        .filter(|&use_case| Algorithm::Blake3ServilMt.multithreaded() && !use_case.after_gap())
        .map(|use_case| format!("{use_case:?}"))
        .collect();
    text += &format!("shared measures: {}\n", shared.join(", "));
    text += "shared placements: two cores under one last-level cache; two cores under two (where the machine has two); where it offers no pair (macOS), wherever the OS runs them\n";
    let multithreaded: Vec<&str> = Algorithm::ALL
        .iter()
        .filter(|a| a.multithreaded())
        .map(|a| a.key())
        .collect();
    text += &format!("shared contenders: {}\n", multithreaded.join(", "));
    for (algorithm, use_case, call) in SERVIL_CALLS {
        assert!(
            algorithm.takes_part(use_case),
            "{} takes part in {use_case:?}",
            algorithm.key()
        );
        text += &format!("{} {use_case:?}: {call}\n", algorithm.key());
    }
    text += &overview::frozen_lines();
    text
}

/// `iterations` passes over the batch through one of BLAKE3-Servil's batch entry
/// points, which take the messages back to back in one buffer with their
/// length and fill a slice of digests; the whole batch's digests go to
/// `consume` per pass.
#[inline(always)]
fn servil_batch(
    blocks: &[blake3_servil::throughput::Block],
    messages: usize,
    message_len: usize,
    iterations: usize,
    hash_many: impl Fn(&[blake3_servil::throughput::Block], usize, &mut [[u8; 32]]),
    mut consume: impl FnMut(&[u8]),
) {
    assert_eq!(blocks.len() * BLOCK_LEN, messages * message_len);
    let mut digests = take_batch_digests(messages);
    for _ in 0..iterations {
        hash_many(black_box(blocks), message_len, &mut digests[..messages]);
        consume(digests[..messages].as_flattened());
    }
    keep_batch_digests(digests);
}

thread_local! {
    /// Kept aligned block buffer for single-threaded keyed messages so the
    /// per-message loop never repeats alignment checks or allocation.
    static KEYED_BLOCK_BUFFER: std::cell::RefCell<Vec<blake3_servil::throughput::Block>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn take_block_buffer(blocks: usize) -> Vec<blake3_servil::throughput::Block> {
    let mut buf = KEYED_BLOCK_BUFFER.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
    if buf.len() < blocks {
        buf.resize(blocks, blake3_servil::throughput::Block::ZERO);
    }
    buf
}

fn keep_block_buffer(buf: Vec<blake3_servil::throughput::Block>) {
    KEYED_BLOCK_BUFFER.with(|kept| *kept.borrow_mut() = buf);
}

thread_local! {
    /* The batches' digest space, kept from call to call: a fresh one per
     * call would put its allocation and zeroing (page faults for the
     * largest batches) inside every call after the gap. */
    static BATCH_DIGESTS: std::cell::RefCell<Vec<[u8; 32]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// This thread's kept digest space, at least `messages` digests long.
/// Keep its initialized length when a smaller cell borrows a prefix: growing
/// a truncated vector would zero the outputs again inside a later sample.
fn take_batch_digests(messages: usize) -> Vec<[u8; 32]> {
    let mut digests = BATCH_DIGESTS.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
    if digests.len() < messages {
        digests.resize(messages, [0; 32]);
    }
    digests
}

fn keep_batch_digests(digests: Vec<[u8; 32]>) {
    BATCH_DIGESTS.with(|kept| *kept.borrow_mut() = digests);
}

/// `iterations` passes over the batch through the blake3 crate's hidden
/// batch function, `blake3::platform::Platform::hash_many::<N>`, sixteen
/// messages per call, with the flags and counter that make each digest the
/// message's hash: how a program reaches the official crate's batch speed
/// (WHIR's Merkle trees call it this way). The whole batch's digests go to
/// `consume` per pass.
#[inline(always)]
fn blake3_batch(
    input: &[u8],
    message_len: usize,
    key: Option<&[u8; 32]>,
    iterations: usize,
    consume: impl FnMut(&[u8]),
) {
    match message_len {
        MESSAGE_LEN => blake3_batch_of::<MESSAGE_LEN>(input, key, iterations, consume),
        256 => blake3_batch_of::<256>(input, key, iterations, consume),
        // The crate's batch function takes whole blocks: a message under a
        // block (a packed Merkle leaf) is hashed one call each, as a
        // program would.
        16 | 32 => each_message(
            input,
            message_len,
            iterations,
            |m| match key {
                Some(key) => *blake3::keyed_hash(key, m).as_bytes(),
                None => *blake3::hash(m).as_bytes(),
            },
            consume,
        ),
        other => panic!("no blake3 batch of {other}-byte messages"),
    }
}

#[inline(always)]
fn blake3_batch_of<const N: usize>(
    input: &[u8],
    key: Option<&[u8; 32]>,
    iterations: usize,
    mut consume: impl FnMut(&[u8]),
) {
    /* BLAKE3's IV and flags, private in the crate. */
    const IV: [u32; 8] = [
        0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB,
        0x5BE0CD19,
    ];
    const CHUNK_START: u8 = 1 << 0;
    const CHUNK_END: u8 = 1 << 1;
    const ROOT: u8 = 1 << 3;
    const KEYED_HASH: u8 = 1 << 4;
    /* A keyed hash's key words, little-endian, in place of the IV. */
    let (words, keyed) = match key {
        Some(k) => (
            core::array::from_fn(|i| u32::from_le_bytes(k[4 * i..4 * i + 4].try_into().unwrap())),
            KEYED_HASH,
        ),
        None => (IV, 0),
    };
    let (messages, rest) = input.as_chunks::<N>();
    assert!(rest.is_empty(), "a batch is whole {N}-byte messages");
    let platform = blake3::platform::Platform::detect();
    let mut digests = take_batch_digests(messages.len());
    for _ in 0..iterations {
        for (group, out) in black_box(messages)
            .chunks(16)
            .zip(digests[..messages.len()].chunks_mut(16))
        {
            let mut table = [&group[0]; 16];
            for (slot, message) in table.iter_mut().zip(group) {
                *slot = message;
            }
            platform.hash_many::<N>(
                &table[..group.len()],
                &words,
                0,
                blake3::IncrementCounter::No,
                keyed,
                CHUNK_START,
                CHUNK_END | ROOT,
                out.as_flattened_mut(),
            );
        }
        consume(digests[..messages.len()].as_flattened());
    }
    keep_batch_digests(digests);
}

/// `iterations` passes over the input, each hashing every message with one
/// call of `hash`, digest by digest into `consume`.
#[inline(always)]
fn each_message<D: AsRef<[u8]>>(
    input: &[u8],
    message_len: usize,
    iterations: usize,
    hash: impl Fn(&[u8]) -> D,
    mut consume: impl FnMut(&[u8]),
) {
    for _ in 0..iterations {
        if message_len == input.len() {
            consume(hash(black_box(input)).as_ref());
        } else {
            for message in black_box(input).chunks_exact(message_len) {
                consume(hash(message).as_ref());
            }
        }
    }
}

/*
 * The duo measurement: two independent copies of a contender run at once,
 * each on its own thread over its own input, and each sample is one copy's own elapsed time. A hash that takes the whole
 * machine to go faster alone runs beside a copy of itself here and shows
 * what that costs; a hash that leaves room finishes at its solo speed.
 * Every run measures duo; with --solo every sample interval takes a solo
 * sample and then a duo sample of the same batch, so each cell reports
 * both, side by side, from the same moment of the run.
 *
 * The two copy threads persist for the run. The caller posts a job, and
 * each copy takes it and polls a generation counter (yielding between
 * polls) until the caller has seen both arrive and flips it. Both copies
 * are then on a CPU, in the instruction stream, when the release happens,
 * and each starts its sample as its own first act (take_sample): for a
 * continuous use case it reads the sample clock, and the later finish is
 * the later of the two finish times, each measured from that copy's own
 * start; for a synchronous one it walks its own work buffer, prepares the input,
 * and times each call alone. Both gaps begin at the shared release; each
 * call follows its own preparation. A release through a barrier or condition variable would
 * instead need the operating system to wake a sleeping thread, which on a
 * busy machine can take hundreds of microseconds (a two-CPU virtual
 * machine measured 300 μs when the caller's own thread had just finished
 * a batch on that CPU); a copy that starts late finishes late through no
 * fault of the contender, and the pair's later finish would carry the
 * wake, not the hash. A polling copy needs no wake.
 *
 * The caller then sleeps on a condition variable until both copies have
 * finished. The finishes are sample-clock reads the copies take
 * themselves, so the caller's own wake, however slow, enters no sample;
 * and a sleeping caller holds no CPU, which matters on a machine with as
 * many CPUs as copies. Between jobs the copies sleep the same way, so an
 * idle run holds no CPU either.
 *
 * Reported per byte per copy: a duo sample over N bytes per copy is
 * divided by N, so the number reads as "the time one hash costs when
 * another runs beside it".
 */
struct Duo {
    /// A job for both threads, or None between jobs.
    job: std::sync::Mutex<Option<DuoJob>>,
    posted: std::sync::Condvar,
    /// Copies that hold the job and are spinning, ready to start.
    ready: std::sync::atomic::AtomicUsize,
    /// Advances once both copies are ready: the release.
    generation: std::sync::atomic::AtomicU64,
    /// Copies still taking their samples. The copy that finishes first
    /// keeps hashing, unsampled, until this reaches zero, so the other's
    /// last samples are taken under contention like its first (#105: the
    /// tail ran alone, about 1% optimistic).
    sampling: std::sync::atomic::AtomicUsize,
    /// Each copy's finished work; None while a copy is still running.
    finished: std::sync::Mutex<[Option<DuoWork>; 2]>,
    done: std::sync::Condvar,
}

/// One copy's work for a job: its train's samples, in order, and when its
/// work ended (the load windows' scale), after the other copy's last
/// sample began.
struct DuoWork {
    samples: Vec<DuoCopy>,
    worked_until_ns: u64,
}

/// Whether each copy's last sample began while the other copy still
/// worked: the shared contract (#105), which Duo keeps by having the copy
/// that finishes first hash on until the other has finished.
fn both_contended(first: &DuoWork, second: &DuoWork) -> bool {
    let began_under = |copy: &DuoWork, other: &DuoWork| {
        copy.samples
            .last()
            .is_none_or(|last| last.started_ns <= other.worked_until_ns)
    };
    began_under(first, second) && began_under(second, first)
}

/// One copy's part of a duo sample: nanoseconds from its own start to its
/// finish, and its thread's counts across the sample (read outside the
/// timed interval; None where the platform counts none).
#[derive(Clone, Copy)]
struct DuoCopy {
    /// Start of this copy's sample on the load windows' scale, outside timing.
    started_ns: u64,
    elapsed_ns: u64,
    counts: Option<clocks::Counts>,
    /// The CPU this copy's thread was on when the sample ended, read after
    /// the timed interval (bench-hashes #108: where the two shared copies
    /// ran, an SMT pair, one L3 domain, one SME cluster or two, decides
    /// what they share; a reader can now tell). None where the OS says none.
    cpu: Option<u32>,
    /// The process's CPU time across the sample, all its threads (read
    /// outside the timed interval): None for a sample after gaps (their
    /// other work is no part of the call's), or where the platform has no
    /// process CPU clock.
    cpu_ns: Option<u64>,
    /// The CPU package's energy across the sample, in nanojoules
    /// (clocks::energy, read outside the timed interval beside the CPU
    /// time): the whole package's, so a quiet machine's alone means the
    /// call's. None where cpu_ns is, or where the platform counts none.
    energy_nj: Option<u64>,
}

#[derive(Clone, Copy)]
struct DuoJob {
    algorithm: Algorithm,
    inputs: [*const [u8]; 2],
    point: Point,
    iterations: usize,
    /// Each copy's warm-up and samples, back to back from the release.
    train: Train,
    /// The CPU each copy's thread runs on for this job, or None where the
    /// OS places them (Placement).
    cpus: Option<[usize; 2]>,
    /// Which workers have taken this job (a bit each).
    taken: u8,
}

// The input pointers are borrows of the caller's buffers, which outlive the
// job: run() returns only after both finishes are read.
unsafe impl Send for DuoJob {}

impl Duo {
    fn new() -> &'static Self {
        use std::sync::atomic::{AtomicU64, AtomicUsize};
        let duo: &'static Self = Box::leak(Box::new(Self {
            job: std::sync::Mutex::new(None),
            posted: std::sync::Condvar::new(),
            ready: AtomicUsize::new(0),
            generation: AtomicU64::new(0),
            sampling: AtomicUsize::new(0),
            finished: std::sync::Mutex::new([None, None]),
            done: std::sync::Condvar::new(),
        }));
        for copy in 0..2 {
            std::thread::Builder::new()
                .name(format!("duo-copy-{copy}"))
                .spawn(move || duo.worker(copy))
                .expect("spawning a duo copy thread");
        }
        duo
    }

    /// Run `train` of `algorithm`'s batches of `iterations` on both threads
    /// at once, copy 0 over `input` and copy 1 over `other`, each copy its
    /// warm-up and then its samples back to back from one release; returns
    /// each copy's samples, each its time from its own start and its counts.
    fn run(
        &self,
        algorithm: Algorithm,
        input: &[u8],
        other: &[u8],
        point: Point,
        iterations: usize,
        train: Train,
        cpus: Option<[usize; 2]>,
    ) -> [DuoWork; 2] {
        use std::sync::atomic::Ordering;
        assert_eq!(
            input.len(),
            other.len(),
            "the two copies hash inputs of one size"
        );
        {
            let mut job = self.job.lock().unwrap();
            assert!(job.is_none(), "one duo job at a time");
            *job = Some(DuoJob {
                algorithm,
                inputs: [input, other],
                point,
                iterations,
                train,
                cpus,
                taken: 0,
            });
            self.sampling.store(2, Ordering::Release);
            self.posted.notify_all();
        }
        /*
         * Both copies spinning: release. The caller yields between polls
         * so that on a machine with as many CPUs as copies the copies get
         * theirs; a copy is spinning within microseconds of the post.
         */
        while self.ready.load(Ordering::Acquire) < 2 {
            std::thread::yield_now();
        }
        self.ready.store(0, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        /* Sleep until both copies have finished. */
        let mut finished = self.finished.lock().unwrap();
        while finished.iter().any(Option::is_none) {
            finished = self.done.wait(finished).unwrap();
        }
        std::mem::take(&mut *finished).map(|copy| copy.unwrap())
    }

    fn worker(&self, copy: usize) {
        use std::sync::atomic::Ordering;
        let mut seen = self.generation.load(Ordering::Acquire);
        loop {
            let job = {
                let mut job = self.job.lock().unwrap();
                loop {
                    if let Some(current) = job.as_mut() {
                        if current.taken & (1 << copy) == 0 {
                            current.taken |= 1 << copy;
                            let taken = *current;
                            if taken.taken == 0b11 {
                                *job = None;
                            }
                            break taken;
                        }
                    }
                    job = self.posted.wait(job).unwrap();
                }
            };
            /*
             * Arrive, then poll until the caller releases, yielding between
             * polls. A copy that spun without yielding would hold its CPU
             * for a scheduler quantum, and on a machine with as many CPUs
             * as copies the other copy's worker threads (a multithreaded
             * contender's) would wait that quantum to start: measured, a
             * 128 KiB multithreaded hash beside two hard spinners took 2 ms in
             * place of 29 μs. A yielding poll still has the copy in the
             * instruction stream when the release comes, within a
             * microsecond of it.
             */
            // On this placement's CPU before arriving, so the release finds
            // the copy there. The copy's thread alone is pinned; a
            // multithreaded contender's workers run where its pool puts them.
            if let Some(cpus) = job.cpus {
                pin_to_cpu(cpus[copy]);
            }
            // Sound: run() holds the borrows until both finishes are read.
            let input = unsafe { &*job.inputs[copy] };
            self.ready.fetch_add(1, Ordering::AcqRel);
            while self.generation.load(Ordering::Acquire) == seen {
                std::thread::yield_now();
            }
            seen = self.generation.load(Ordering::Acquire);
            warm_up(
                job.algorithm,
                input,
                job.point,
                job.iterations,
                job.train.warm_ns,
            );
            let samples: Vec<DuoCopy> = (0..job.train.samples)
                .map(|_| take_sample(job.algorithm, input, job.point, job.iterations))
                .collect();
            self.sampling.fetch_sub(1, Ordering::AcqRel);
            while self.sampling.load(Ordering::Acquire) > 0 {
                take_sample(job.algorithm, input, job.point, job.iterations);
            }
            let worked_until_ns = clocks::load::now_ns();
            let mut finished = self.finished.lock().unwrap();
            finished[copy] = Some(DuoWork {
                samples,
                worked_until_ns,
            });
            self.done.notify_all();
        }
    }
}

/*
 * Apple's CommonCrypto SHA-256, linked from libSystem, through the
 * streaming Init/Update/Final calls: the fastest route into corecrypto.
 * Measured on an M4 Max, a 64-byte digest takes 51 ns this way and 182 ns
 * through the one-shot CC_SHA256(), whose finalisation spends about
 * 110 ns per compression; bulk throughput is identical on both. Keep the
 * three-call form.
 */
#[cfg(target_vendor = "apple")]
mod common_crypto {
    pub const DIGEST_LEN: usize = 32;

    /// CC_SHA256_CTX: two 32-bit counters, eight state words, a 64-byte
    /// block buffer. Layout fixed by <CommonCrypto/CommonDigest.h>.
    #[repr(C)]
    struct Context {
        count: [u32; 2],
        hash: [u32; 8],
        wbuf: [u32; 16],
    }

    unsafe extern "C" {
        fn CC_SHA256_Init(ctx: *mut Context) -> i32;
        /// CC_LONG is uint32_t, so one Update takes at most 4 GiB; every
        /// input here is at most 128 MiB.
        fn CC_SHA256_Update(ctx: *mut Context, data: *const u8, len: u32) -> i32;
        fn CC_SHA256_Final(md: *mut u8, ctx: *mut Context) -> i32;
    }

    pub fn sha256(input: &[u8]) -> [u8; DIGEST_LEN] {
        sha256_pieces(&mut |each: &mut dyn FnMut(&[u8])| each(input))
    }

    /// A SHA-256 in progress, for many messages at once.
    pub struct Sha256State(Context);

    impl Sha256State {
        pub fn new() -> Self {
            let mut context = Context {
                count: [0; 2],
                hash: [0; 8],
                wbuf: [0; 16],
            };
            // Safe: `context` is a valid CC_SHA256_CTX.
            assert_eq!(
                unsafe { CC_SHA256_Init(&mut context) },
                1,
                "CC_SHA256_Init failed"
            );
            Sha256State(context)
        }

        pub fn update(&mut self, piece: &[u8]) {
            let len = u32::try_from(piece.len()).expect("CC_SHA256_Update takes a 32-bit length");
            // Safe: the context is valid and `piece` holds `len` bytes.
            assert_eq!(
                unsafe { CC_SHA256_Update(&mut self.0, piece.as_ptr(), len) },
                1,
                "CC_SHA256_Update failed"
            );
        }

        pub fn finish(mut self) -> [u8; DIGEST_LEN] {
            let mut digest = [0u8; DIGEST_LEN];
            // Safe: Final writes exactly 32 bytes to `digest`.
            assert_eq!(
                unsafe { CC_SHA256_Final(digest.as_mut_ptr(), &mut self.0) },
                1,
                "CC_SHA256_Final failed"
            );
            digest
        }
    }

    /// One Update per piece, in order.
    pub fn sha256_pieces(pieces: super::Pieces) -> [u8; DIGEST_LEN] {
        let mut context = Context {
            count: [0; 2],
            hash: [0; 8],
            wbuf: [0; 16],
        };
        let mut digest = [0u8; DIGEST_LEN];
        // Safe: `context` is a valid CC_SHA256_CTX for every call, each
        // piece is valid for its `len` bytes, and Final writes exactly 32
        // bytes to `digest`. Each call returns 1 on success.
        unsafe {
            assert_eq!(CC_SHA256_Init(&mut context), 1, "CC_SHA256_Init failed");
            pieces(&mut |piece| {
                let len =
                    u32::try_from(piece.len()).expect("CC_SHA256_Update takes a 32-bit length");
                assert_eq!(
                    CC_SHA256_Update(&mut context, piece.as_ptr(), len),
                    1,
                    "CC_SHA256_Update failed"
                );
            });
            assert_eq!(
                CC_SHA256_Final(digest.as_mut_ptr(), &mut context),
                1,
                "CC_SHA256_Final failed"
            );
        }
        digest
    }
}

#[cfg(not(target_vendor = "apple"))]
mod common_crypto {
    /// Never called: Roster::new rejects the contender off Apple.
    pub fn sha256(_input: &[u8]) -> [u8; 32] {
        unreachable!("CommonCrypto SHA-256 is an Apple-only contender")
    }

    pub fn sha256_pieces(_pieces: super::Pieces) -> [u8; 32] {
        unreachable!("CommonCrypto SHA-256 is an Apple-only contender")
    }

    pub struct Sha256State;

    impl Sha256State {
        pub fn new() -> Self {
            unreachable!("CommonCrypto SHA-256 is an Apple-only contender")
        }

        pub fn update(&mut self, _piece: &[u8]) {}

        pub fn finish(self) -> [u8; 32] {
            unreachable!()
        }
    }
}

/*
 * The machine's power state: whether it draws from a battery, the
 * battery's charge, and a power mode that trades speed for energy. It
 * changes where the OS runs threads: an M4 Max on battery ran 233 of 400
 * calls that each followed 1 ms of sleep on its efficiency cores, against
 * 32 of 400 on mains power (fork runner jobs 351 and 357, September 27,
 * 2026). macOS reports it through pmset, Linux through
 * /sys/class/power_supply and the ACPI platform profile; a VM reports
 * none.
 */
#[derive(Clone, PartialEq, Eq)]
struct Power {
    on_battery: bool,
    /// The battery's charge in percent, where there is a battery.
    battery_percent: Option<u64>,
    /// The power mode as the OS names it ("Low Power Mode", "High Power
    /// mode", "platform profile balanced"), where it reports one.
    mode: Option<String>,
    /// The mode trades speed for energy.
    low_power: bool,
}

impl Power {
    /// The power state now, or None where the OS reports none.
    fn read() -> Option<Power> {
        if cfg!(target_os = "macos") {
            Self::read_macos()
        } else if cfg!(windows) {
            Self::read_windows()
        } else {
            Self::read_linux()
        }
    }

    #[cfg(windows)]
    fn read_windows() -> Option<Power> {
        #[repr(C)]
        struct SystemPowerStatus {
            ac_line_status: u8,
            battery_flag: u8,
            battery_life_percent: u8,
            system_status_flag: u8,
            battery_life_time: u32,
            battery_full_life_time: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemPowerStatus(lp_status: *mut SystemPowerStatus) -> i32;
        }
        let mut st = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 255,
            battery_life_percent: 255,
            system_status_flag: 0,
            battery_life_time: u32::MAX,
            battery_full_life_time: u32::MAX,
        };
        // Sound: `st` is live writable `SYSTEM_POWER_STATUS` stack storage.
        if unsafe { GetSystemPowerStatus(&mut st) } == 0 || st.ac_line_status == 255 {
            return None;
        }
        let on_battery = st.ac_line_status == 0;
        let no_battery = st.battery_flag != 255 && (st.battery_flag & 128) != 0;
        let low_power = (st.system_status_flag & 1) != 0;
        let battery_percent =
            (st.battery_life_percent <= 100).then(|| u64::from(st.battery_life_percent));
        let mut modes = Vec::new();
        if no_battery {
            modes.push("no battery");
        }
        if low_power {
            modes.push("Energy Saver");
        }
        Some(Power {
            on_battery,
            battery_percent,
            mode: (!modes.is_empty()).then(|| modes.join(", ")),
            low_power,
        })
    }

    #[cfg(not(windows))]
    fn read_windows() -> Option<Power> {
        None
    }

    fn read_macos() -> Option<Power> {
        let pmset = |args: &[&str]| {
            let out = std::process::Command::new("pmset")
                .args(args)
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        Self::parse_pmset(
            &pmset(&["-g", "batt"])?,
            &pmset(&["-g"]).unwrap_or_default(),
        )
    }

    /// The state from `pmset -g batt` and `pmset -g` (the settings in use).
    fn parse_pmset(batt: &str, settings: &str) -> Option<Power> {
        let source = batt.lines().next()?.split('\'').nth(1)?.to_owned();
        let battery_percent = batt.split_whitespace().find_map(|word| {
            word.strip_suffix("%;")
                .or_else(|| word.strip_suffix('%'))?
                .parse()
                .ok()
        });
        /* The settings in use: "lowpowermode 1", or on Macs with a High Power mode "powermode 0|1|2". */
        let setting = |key: &str| {
            settings.lines().find_map(|line| {
                let mut words = line.split_whitespace();
                (words.next() == Some(key))
                    .then(|| words.next()?.parse::<u64>().ok())
                    .flatten()
            })
        };
        let (mode, low_power) = match (setting("powermode"), setting("lowpowermode")) {
            (Some(1), _) | (None, Some(1)) => (Some("Low Power Mode".to_owned()), true),
            (Some(2), _) => (Some("High Power mode".to_owned()), false),
            (Some(0), _) => (Some("automatic power mode".to_owned()), false),
            _ => (None, false),
        };
        Some(Power {
            on_battery: source == "Battery Power",
            battery_percent,
            mode,
            low_power,
        })
    }

    fn read_linux() -> Option<Power> {
        let read = |path: std::path::PathBuf| {
            fs::read_to_string(path)
                .ok()
                .map(|text| text.trim().to_owned())
        };
        let supplies: Vec<(String, Option<String>, Option<u64>)> =
            fs::read_dir("/sys/class/power_supply")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    Some((
                        read(path.join("type"))?,
                        read(path.join("status")),
                        read(path.join("capacity")).and_then(|c| c.parse().ok()),
                    ))
                })
                .collect();
        // Every CPU's frequency policy, as each names it.
        let every_cpu = |file: &str| -> Vec<String> {
            let mut values: Vec<String> = fs::read_dir("/sys/devices/system/cpu/cpufreq")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| read(e.path().join(file)))
                .collect();
            values.sort();
            values.dedup();
            values
        };
        Self::parse_linux(
            &supplies,
            read("/sys/firmware/acpi/platform_profile".into()).as_deref(),
            &every_cpu("scaling_governor"),
            &every_cpu("energy_performance_preference"),
        )
    }

    /// The state from Linux's power supplies (type, status, capacity), its
    /// ACPI platform profile, and its CPU frequency governors and
    /// energy-performance preferences (each distinct value once): None
    /// where it reports none of them.
    fn parse_linux(
        supplies: &[(String, Option<String>, Option<u64>)],
        profile: Option<&str>,
        governors: &[String],
        preferences: &[String],
    ) -> Option<Power> {
        let batteries: Vec<_> = supplies
            .iter()
            .filter(|(kind, _, _)| kind == "Battery")
            .collect();
        if supplies.is_empty()
            && profile.is_none()
            && governors.is_empty()
            && preferences.is_empty()
        {
            return None;
        }
        let on_battery = batteries
            .iter()
            .any(|(_, status, _)| status.as_deref() == Some("Discharging"));
        let battery_percent = batteries.iter().find_map(|(_, _, capacity)| *capacity);
        let mut mode = Vec::new();
        if batteries.is_empty() {
            mode.push("no battery".to_owned());
        }
        if let Some(p) = profile {
            mode.push(format!("platform profile {p}"));
        }
        if !governors.is_empty() {
            mode.push(format!("CPU frequency governor {}", governors.join("/")));
        }
        if !preferences.is_empty() {
            mode.push(format!(
                "energy-performance preference {}",
                preferences.join("/")
            ));
        }
        let low_power = profile
            .is_some_and(|p| p.starts_with("low-power") || p == "quiet" || p == "cool")
            || preferences.iter().any(|p| p == "power");
        Some(Power {
            on_battery,
            battery_percent,
            mode: Some(mode.join(", ")),
            low_power,
        })
    }

    /// Whether this state can make results read slower than the machine
    /// runs on mains power.
    fn slowing(&self) -> bool {
        self.on_battery || self.low_power
    }

    /// "mains power, High Power mode", "battery power (47% charged), Low Power Mode".
    fn describe(&self) -> String {
        let mut line = if self.on_battery {
            "battery power".to_owned()
        } else {
            "mains power".to_owned()
        };
        if let (true, Some(percent)) = (self.on_battery, self.battery_percent) {
            write!(line, " ({percent}% charged)").unwrap();
        }
        if let Some(mode) = &self.mode {
            write!(line, ", {mode}").unwrap();
        }
        line
    }
}

impl MachineMetadata {
    /// Whether the power state at the start or the end can make results
    /// read slow.
    fn power_slowing(&self) -> bool {
        self.power.iter().flatten().any(Power::slowing)
    }

    /// One line for readers: the power state, and its change where it
    /// changed during the run; "not reported by this OS" where there is none.
    fn describe_power(&self) -> String {
        let [start, end] = &self.power;
        let line = match (start, end) {
            (None, None) => return "not reported by this OS".to_owned(),
            (Some(start), Some(end)) if start.describe() != end.describe() => {
                format!(
                    "{} at the start, {} at the end",
                    start.describe(),
                    end.describe()
                )
            }
            (Some(one), _) | (None, Some(one)) => one.describe(),
        };
        if self.power_slowing() {
            line + "; results may differ from a run on mains power in the normal mode"
        } else {
            line
        }
    }
}

/// Spread `visits` of a point over `rounds`, at the point's offset
/// (UseCase::visits). The visits walk the Williams orders in turn; a count
/// that is no multiple of the order count leaves some orders one visit
/// ahead, a position effect of a fraction of a visit per contender, which
/// is accepted (Zooko, October 19, 2026) for the time it saves: rounding
/// up to whole cycles cost the nonstop phase a third with eight
/// contenders. Requires positive counts; explicit --rounds bypasses
/// thinning.
fn cell_wants_sample(slot: usize, rounds: usize, visits: usize) -> bool {
    assert!(rounds > 0);
    let target = visits.min(rounds);
    slot * target % rounds < target
}

/// (iterations per sample, nanoseconds per iteration measured).
/*
 * The fewest inputs a continuous cell's sample holds: twice the buffers
 * its program keeps in flight (FROZEN.md), so the sample times the
 * queue's steady flow over many inputs rather than one filling and
 * draining. A queue's first inputs cost tens of microseconds to start
 * (its pool and delivery thread wake), so a sample calibrated from one
 * input held a dozen (September 28, 2026: 12 messages of 64 B, far short
 * of the 1024 in flight).
 */
fn continuous_min_inputs(input: &[u8], point: Point) -> usize {
    match point.use_case {
        UseCase::ContinuousMessages
        | UseCase::ContinuousKeyedMessages
        | UseCase::ContinuousLentMessages => {
            let pieces = input.len().div_ceil(PIECE_LEN).max(1);
            2 * in_flight(input.len().min(PIECE_LEN)).div_ceil(pieces)
        }
        UseCase::ContinuousBatches => 2 * in_flight(input.len()),
        UseCase::OneMessage
        | UseCase::IncrementalMessage
        | UseCase::LentIncrementalMessage
        | UseCase::IdleOneMessage
        | UseCase::BriefIdleOneMessage
        | UseCase::ControlledIdleOneMessage
        | UseCase::ManyMessages
        | UseCase::ManyLongMessages
        | UseCase::IdleManyMessages
        | UseCase::BriefIdleManyMessages
        | UseCase::ControlledIdleManyMessages
        | UseCase::LentMessages
        | UseCase::ReceivingMessage
        | UseCase::Interleaved
        | UseCase::Collection
        | UseCase::LentBatches
        | UseCase::MerkleTree
        | UseCase::InterleavedTurn
        | UseCase::IdleInterleavedTurn
        | UseCase::BriefIdleInterleavedTurn
        | UseCase::ControlledIdleInterleavedTurn => 1,
        /* A pass over the collection keeps its many items in flight. */
        UseCase::ContinuousCollection => 1,
    }
}

/// Round a calibrated sample count for its use case.
///
/// `ContinuousKeyedMessages` alternates two keys (`PER_MESSAGE_KEYS[0..2]`)
/// starting at index 0 on every batch, so rounding up to an even count ensures
/// complete key pairs and guarantees consecutive samples never place the same
/// key on adjacent messages (FROZEN.md).
fn round_calibrated_iterations(use_case: UseCase, iterations: u128) -> usize {
    let rounded = if use_case == UseCase::ContinuousKeyedMessages {
        iterations
            .checked_next_multiple_of(2)
            .expect("calibrated iteration count overflowed")
    } else {
        iterations
    };
    usize::try_from(rounded).expect("calibrated iteration count must fit in usize")
}

/// Untimed batches before a cell's calibration, and probes it takes the
/// fastest of (calibrate_batch).
const CALIBRATION_WARMUPS: usize = 3;
const CALIBRATION_PROBES: usize = 3;

fn calibrate_batch(algorithm: Algorithm, input: &[u8], point: Point) -> (usize, u128) {
    let fewest = continuous_min_inputs(input, point);
    let mut iterations = fewest;
    /*
     * A cell's first calls carry one-time costs (a pool or a queue's
     * delivery thread starting, a self-test, first-touched buffers), which
     * would size its samples short: untimed batches first (Devon Jonte,
     * bench-hashes#4: the queue's 64 B samples 154-199 μs against the 1 ms
     * target; the Mac's 176 μs), and each probe the fastest of three. One
     * untimed batch and one probe left Interleaved 256 still warming
     * in some builds (i7-12700K: probes 0.57-0.79 ms against 0.28 ms an
     * iteration steady), which halved its samples and read it 4-10% slower
     * with no slower hashing (servil-software-factory/bench-hashes#11).
     */
    for _ in 0..CALIBRATION_WARMUPS {
        run_batch(algorithm, input, point, fewest);
    }

    loop {
        let elapsed_ns = (0..CALIBRATION_PROBES)
            .map(|_| {
                let started = clocks::now();
                run_batch(algorithm, input, point, iterations);
                u128::from(clocks::since_ns(started))
            })
            .min()
            .expect("a probe at least");

        /*
         * A sufficiently short interval can be below a platform timer's
         * effective resolution. Increase the batch until it is measurable.
         */
        if elapsed_ns == 0 {
            iterations = iterations
                .checked_mul(2)
                .expect("calibration iteration count overflowed");

            continue;
        }

        if elapsed_ns >= CALIBRATION_PROBE_NS {
            let scaled = (iterations as u128 * TARGET_SAMPLE_NS + elapsed_ns / 2) / elapsed_ns;

            let scaled = round_calibrated_iterations(point.use_case, scaled.max(fewest as u128));

            return (scaled, elapsed_ns / iterations as u128);
        }

        let growth = (CALIBRATION_PROBE_NS + elapsed_ns - 1) / elapsed_ns;

        assert!(
            growth >= 2,
            "a sub-probe measurement must require a larger batch"
        );

        iterations = iterations
            .checked_mul(
                usize::try_from(growth).expect("calibration growth factor must fit in usize"),
            )
            .expect("calibration iteration count overflowed");
    }
}

/// A cell's summary from its samples: their mean (clocks::summary), kept
/// exact for display.

/*
 * The text report: results first, one table per scenario and use case,
 * each cell's mean; then where the numbers came from, for whoever needs
 * to trust or reproduce them.
 */
fn generate_text(
    roster: &Roster,
    results: &Results,
    machine: &MachineMetadata,
    selection_note: &str,
) -> String {
    let mut output = String::new();

    writeln!(
        output,
        "Hash speed on {} ({}, {} CPUs), {}",
        machine.cpu_type, machine.os_type, machine.cpu_count, machine.timestamp
    )
    .unwrap();
    writeln!(
        output,
        "{} run: {} rounds{}. Each cell is the mean time per unit (total time over total work), lower is better.",
        if roster.points.iter().all(|&index| POINTS[index].quick()) { "Quick" } else { "Full" },
        roster.rounds,
        if roster.points.iter().all(|&index| POINTS[index].quick()) { "; a full run confirms and adds the largest inputs and batches" } else { "" },
    )
    .unwrap();
    writeln!(output).unwrap();

    /* How the program calls, for the tables this run shows. */
    for key in PATTERNS {
        let names: Vec<String> = UseCase::ALL
            .into_iter()
            .filter(|&use_case| {
                use_case.pattern_key() == key
                    && roster
                        .points
                        .iter()
                        .any(|&index| POINTS[index].use_case == use_case)
            })
            .map(|use_case| format!("\u{201c}{}\u{201d}", use_case.heading()))
            .collect();
        let Some(pattern) = UseCase::ALL
            .into_iter()
            .find(|use_case| use_case.pattern_key() == key)
            .map(UseCase::pattern)
        else {
            continue;
        };
        let list = match names.as_slice() {
            [] => continue,
            [one] => one.clone(),
            [first, second] => format!("{first} and {second}"),
            [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
        };
        writeln!(output, "In {list}, {pattern}.").unwrap();
    }
    writeln!(output).unwrap();

    for scenario in Scenario::ALL {
        writeln!(
            output,
            "{}: {}.",
            scenario.heading().to_uppercase(),
            scenario.description()
        )
        .unwrap();
        writeln!(output).unwrap();
        for use_case in UseCase::ALL {
            append_table(&mut output, roster, results, scenario, use_case);
        }
    }

    writeln!(output, "PROVENANCE").unwrap();
    writeln!(
        output,
        "  bench-hashes {BENCH_VERSION}, {GIT_SOURCE}, commit {GIT_COMMIT} ({GIT_CLEAN_STATUS})"
    )
    .unwrap();
    writeln!(output, "  contenders: {selection_note}").unwrap();
    for algorithm in &roster.algorithms {
        writeln!(
            output,
            "  {}: {}; {}",
            algorithm.name(),
            algorithm.source(),
            algorithm.mode()
        )
        .unwrap();
    }
    writeln!(output, "  CPU: {}", machine.cpu_identity).unwrap();
    writeln!(
        output,
        "  {RUSTC_VERSION}; target {BUILD_TARGET}; features {TARGET_FEATURES}"
    )
    .unwrap();
    if let Some(allocator) = diag_alloc::DESCRIPTION {
        writeln!(output, "  global allocator: {allocator}").unwrap();
    }
    writeln!(output, "  clock: {}", clocks::WALL_CLOCK).unwrap();
    writeln!(output, "  clocks: {CLOCKS_SOURCE_INFO}").unwrap();
    writeln!(
        output,
        "  load during the run: {}",
        clocks::load::describe(&machine.load)
    )
    .unwrap();
    writeln!(output, "  power: {}", machine.describe_power()).unwrap();

    output
}

/// One results table: a row per point, a column per contender taking part.
fn append_table(
    output: &mut String,
    roster: &Roster,
    results: &Results,
    scenario: Scenario,
    use_case: UseCase,
) {
    let points: Vec<usize> = use_case
        .points()
        .filter(|&index| {
            roster.measures(index)
                && (0..roster.len()).any(|a| {
                    roster.measures_cell(roster.algorithms[a], index)
                        && scenario.measures(roster.algorithms[a], use_case)
                })
        })
        .collect();
    let contenders: Vec<usize> = (0..roster.len())
        .filter(|&index| {
            roster.algorithms[index].takes_part(use_case)
                && scenario.measures(roster.algorithms[index], use_case)
                && points
                    .iter()
                    .any(|&p| roster.measures_cell(roster.algorithms[index], p))
        })
        .collect();
    if points.is_empty() || contenders.is_empty() {
        return;
    }
    writeln!(
        output,
        "  {} ({})",
        use_case.heading(),
        use_case.time_unit()
    )
    .unwrap();
    write!(output, "  {:<8}", use_case.column()).unwrap();
    for &algorithm_index in &contenders {
        write!(
            output,
            "  {:>14}",
            column_heading(roster.algorithms[algorithm_index])
        )
        .unwrap();
    }
    writeln!(output).unwrap();
    for &point_index in &points {
        write!(output, "  {:<8}", POINTS[point_index].label).unwrap();
        for &algorithm_index in &contenders {
            match &results[algorithm_index][point_index] {
                Some(c) => {
                    let statistics = c.get(scenario);
                    write!(output, "  {:>13} ", statistics.format_ns(1)).unwrap();
                }
                None => write!(output, "  {:>13} ", "-").unwrap(),
            }
        }
        writeln!(output).unwrap();
    }
    writeln!(output).unwrap();
}

/// Column heading that fits the 13-character summary columns.
fn column_heading(algorithm: Algorithm) -> &'static str {
    match algorithm {
        Algorithm::Blake3 => "B3 official",
        Algorithm::Blake3Rayon => "B3 official mt",
        Algorithm::Sha256CommonCrypto => "SHA-256 CC",
        Algorithm::Sha256Ring => "SHA-256 ring",
        Algorithm::Blake3ServilSt => "B3 servil st",
        Algorithm::Blake3ServilMt => "B3 servil mt",
        Algorithm::Blake3CommonwareSt => "B3 cw st",
        Algorithm::Blake3CommonwareMt => "B3 cw mt",
        Algorithm::Sha256Commonware => "SHA-256 cw",
        Algorithm::Sha3_256Commonware => "SHA3-256 cw",
        other => other.name(),
    }
}

fn parse_linux_cpuinfo(text: &str) -> (Option<String>, usize) {
    let mut cpu_type: Option<String> = None;
    let mut cpu_count: usize = 0;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "processor" => cpu_count += 1,
            "model name" if cpu_type.is_none() => {
                let value = value.trim();
                if !value.is_empty() {
                    cpu_type = Some(value.to_owned());
                }
            }
            _ => {}
        }
    }
    (cpu_type, cpu_count)
}

fn format_os_type(os: &str, kernel: &str) -> String {
    if os == "macos" {
        let kernel_major = kernel
            .split('.')
            .next()
            .expect("kernel version must have a first component");
        format!("darwin{kernel_major}")
    } else {
        format!("{os}{kernel}")
    }
}

fn sysctl_value(key: &str) -> Option<String> {
    let out = std::process::Command::new("sysctl")
        .args(["-n", key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn available_cpus() -> usize {
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(0)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn windows_cpu_brand() -> Option<String> {
    let max_ext = core::arch::x86_64::__cpuid(0x8000_0000).eax;
    if max_ext < 0x8000_0004 {
        return None;
    }
    let mut bytes = [0u8; 48];
    for (idx, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004]
        .into_iter()
        .enumerate()
    {
        let r = core::arch::x86_64::__cpuid(leaf);
        let base = idx * 16;
        bytes[base..base + 4].copy_from_slice(&r.eax.to_le_bytes());
        bytes[base + 4..base + 8].copy_from_slice(&r.ebx.to_le_bytes());
        bytes[base + 8..base + 12].copy_from_slice(&r.ecx.to_le_bytes());
        bytes[base + 12..base + 16].copy_from_slice(&r.edx.to_le_bytes());
    }
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let brand = String::from_utf8_lossy(&bytes[..end]).trim().to_owned();
    (!brand.is_empty()).then_some(brand)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn windows_cpu_brand() -> Option<String> {
    None
}

#[cfg(windows)]
fn windows_os_release() -> Option<String> {
    #[repr(C)]
    struct OsVersionInfoW {
        os_version_info_size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        csd_version: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(lp_version_information: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        os_version_info_size: core::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        csd_version: [0u16; 128],
    };
    // Sound: `info` is live writable `OSVERSIONINFOW` with matching `os_version_info_size`.
    if unsafe { RtlGetVersion(&mut info) } != 0 || info.major == 0 {
        return None;
    }
    if info.major == 10 && info.build >= 22000 {
        Some(format!("11-{}", info.build))
    } else {
        Some(format!("{}.{}.{}", info.major, info.minor, info.build))
    }
}

#[cfg(not(windows))]
fn windows_os_release() -> Option<String> {
    None
}

fn host_cpu_and_kernel() -> (String, usize, String) {
    // Read CPU brand, logical CPU count, and kernel version directly from the
    // OS (avoiding process-table scans that shift heap addresses, #65).
    let (cpu_type, cpu_count, kernel) = if cfg!(target_os = "macos") {
        let brand = sysctl_value("machdep.cpu.brand_string")
            .unwrap_or_else(|| std::env::consts::ARCH.to_owned());
        let count = sysctl_value("hw.logicalcpu")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or_else(available_cpus);
        let kernel = sysctl_value("kern.osrelease").unwrap_or_else(|| "unreported".to_owned());
        (brand, count, kernel)
    } else if cfg!(windows) {
        let brand = windows_cpu_brand().unwrap_or_else(|| std::env::consts::ARCH.to_owned());
        let count = available_cpus();
        let kernel = windows_os_release().unwrap_or_else(|| "unreported".to_owned());
        (brand, count, kernel)
    } else {
        let (brand, count) = fs::read_to_string("/proc/cpuinfo")
            .map(|text| parse_linux_cpuinfo(&text))
            .unwrap_or((None, 0));
        let brand = brand.unwrap_or_else(|| std::env::consts::ARCH.to_owned());
        let count = if count > 0 { count } else { available_cpus() };
        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unreported".to_owned());
        (brand, count, kernel)
    };

    assert!(
        cpu_count > 0,
        "the operating system must report at least one logical CPU"
    );

    (
        cpu_type,
        cpu_count,
        format_os_type(std::env::consts::OS, &kernel),
    )
}

fn machine_metadata() -> MachineMetadata {
    let (cpu_type, cpu_count, os_type) = host_cpu_and_kernel();

    MachineMetadata {
        timestamp: utc_timestamp(),
        cpu_type,
        cpu_count,
        os_type,
        cpu_identity: cpu_identity(),
        idle_states: idle_states(),
        effective_idle_states: effective_idle_states(),
        idle_control: "not used by this command".to_owned(),
        placements: topology().describe(),
        read_overhead: clocks::read_overhead(),
        load: Vec::new(),
        power: [Power::read(), None],
    }
}

/*
 * The CPU's identity for comparing runs across machines. Linux: the first
 * processor's implementer, variant, part, and revision (a hypervisor may
 * hide the part), its feature list (which pins an ARM core's generation),
 * and the machine model the device tree or DMI names (a VM says so). macOS:
 * the brand string and the core count of each performance level. Empty
 * where neither source exists.
 */
/*
 * The machine's idle states (bench-hashes #106): a call after a pause pays
 * for the depth the core slept at, which Linux's idle governor chooses
 * from recent history. On the i7-12700K a 16 x 64 B batch after 1 ms
 * costs 13.5 ns a message after C1E, 25.8 after C6, 58.2 after C8; the
 * EPYC 9255 runs no cpuidle driver and has no such modes; the Xeon Gold
 * 6330 is 14 times slower than the EPYC in that cell, mostly this. Linux
 * reports the driver and governor, and CPU 0's states as "NAME latency
 * LAT μs residency RES μs" with "disabled" where a state is; "none listed"
 * where no driver runs (the kernel's default idle, the EPYC 9255); other systems report no states ("not reported by this
 * OS"), as the power line does.
 */
fn idle_states() -> String {
    describe_idle_states(&|path| fs::read_to_string(path).ok())
}

/// The idle states a core enters in fact under the after-pause cells'
/// pauses: at the run's start this thread sleeps the brief pause and the
/// long one, each many times over, and its core's hardware residency
/// counters say what share of each it spent in each C-state (Linux,
/// Intel's `cstate_core` events; bench-hashes #117 and #128: a Xeon Gold
/// 6330 enters its C6 for 66% of a long idle and seldom within 1 ms,
/// and the i7-12700K's deep pauses sit in core C7, which no software
/// counter shows). Elsewhere, "not measured".
fn effective_idle_states() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Some(text) = effective_idle_states_linux() {
            return text;
        }
    }
    "not measured (no cstate_core counters readable here)".to_owned()
}

/// A pause as the headings name it: "20 μs", "5 ms".
#[cfg(target_os = "linux")]
fn describe_pause(ns: u64) -> String {
    if ns % 1_000_000 == 0 {
        format!("{} ms", ns / 1_000_000)
    } else {
        format!("{} μs", ns / 1_000)
    }
}

/// The pauses the line measures, each repeated to about 100 ms of sleep.
#[cfg(target_os = "linux")]
const EFFECTIVE_IDLE_PAUSES: [(u64, u32); 2] = [(BRIEF_PAUSE_NS, 1000), (LONG_PAUSE_NS, 20)];

#[cfg(target_os = "linux")]
fn effective_idle_states_linux() -> Option<String> {
    use std::ffi::{c_int, c_long, c_void};
    #[repr(C)]
    struct Attr {
        kind: u32,
        size: u32,
        config: u64,
        sample_period: u64,
        sample_type: u64,
        read_format: u64,
        flags: u64,
        reserved: [u64; 2],
    }
    unsafe extern "C" {
        fn syscall(number: c_long, ...) -> c_long;
        fn read(fd: c_int, buffer: *mut c_void, size: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn sched_getcpu() -> c_int;
    }
    let dir = "/sys/bus/event_source/devices/cstate_core";
    let kind: u32 = fs::read_to_string(format!("{dir}/type"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let cpu = unsafe { sched_getcpu() };
    if cpu < 0 {
        return None;
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(format!("{dir}/events")).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(state) = name.strip_suffix("-residency") {
            let spec = fs::read_to_string(entry.path()).ok()?;
            let config = u64::from_str_radix(spec.trim().strip_prefix("event=0x")?, 16).ok()?;
            names.push((state.to_uppercase(), config));
        }
    }
    names.sort();
    // A counter of each state on this CPU, system-wide (the core's time
    // in the state, whoever idles it).
    let mut fds = Vec::new();
    for &(_, config) in &names {
        let attr = Attr {
            kind,
            size: 64,
            config,
            sample_period: 0,
            sample_type: 0,
            read_format: 0,
            flags: 0,
            reserved: [0; 2],
        };
        // Sound: perf_event_open reads the attr given; any pid, this CPU, no group, CLOEXEC.
        let fd = unsafe {
            syscall(
                298,
                &attr as *const Attr,
                -1 as c_long,
                c_long::from(cpu),
                -1 as c_long,
                8 as c_long,
            )
        } as c_int;
        if fd < 0 {
            for fd in fds {
                unsafe { close(fd) };
            }
            return None;
        }
        fds.push(fd);
    }
    let read_all = |fds: &[c_int]| -> Vec<u64> {
        fds.iter()
            .map(|&fd| {
                let mut v = 0u64;
                // Sound: reads 8 bytes into v.
                unsafe { read(fd, &mut v as *mut u64 as *mut c_void, 8) };
                v
            })
            .collect()
    };
    // Each pause as the cells take it (clocks::Gap::Idle: a sleep of its
    // length), repeated; the counters read around the whole.
    let mut measured = Vec::new();
    for (pause_ns, repeats) in EFFECTIVE_IDLE_PAUSES {
        let before = read_all(&fds);
        let started = clocks::now();
        for _ in 0..repeats {
            std::thread::sleep(std::time::Duration::from_nanos(pause_ns));
        }
        let elapsed_ns = clocks::since_ns(started);
        let after = read_all(&fds);
        let ticks: Vec<u64> = before
            .iter()
            .zip(&after)
            .map(|(b, a)| a.saturating_sub(*b))
            .collect();
        measured.push((pause_ns, repeats, elapsed_ns, ticks));
    }
    for fd in fds {
        unsafe { close(fd) };
    }
    // The counters tick at the TSC's rate: the pause in ticks from the
    // machine's rate where it says it (tsc_freq_khz, or the model name's
    // GHz), else from the states' sum, a core idle all along.
    let tsc_hz: Option<u64> = fs::read_to_string("/sys/devices/system/cpu/cpu0/tsc_freq_khz")
        .ok()
        .and_then(|k| k.trim().parse::<u64>().ok())
        .map(|k| k * 1000)
        .or_else(|| {
            fs::read_to_string("/proc/cpuinfo").ok().and_then(|info| {
                info.lines()
                    .find(|l| l.starts_with("model name"))
                    .and_then(|l| {
                        let ghz = l
                            .rsplit('@')
                            .next()?
                            .trim()
                            .strip_suffix("GHz")?
                            .trim()
                            .parse::<f64>()
                            .ok()?;
                        Some((ghz * 1e9) as u64)
                    })
            })
        });
    let names: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
    let lines: Vec<String> = measured
        .iter()
        .map(|(pause_ns, repeats, elapsed_ns, ticks)| {
            let total: u128 = ticks.iter().map(|&t| u128::from(t)).sum();
            let pause_ticks = tsc_hz.map_or(total, |hz| {
                u128::from(hz) * u128::from(*elapsed_ns) / 1_000_000_000
            });
            format!(
                "over {repeats} x {}: {}",
                describe_pause(*pause_ns),
                describe_effective_idle_states(&names, ticks, pause_ticks)
            )
        })
        .collect();
    Some(lines.join("; "))
}

/// The line: each state's share of the pause's ticks (the TSC's), and the
/// rest, which the core spent awake or in a state no counter names:
/// "C1 5%, C6 95%, C7 0%, awake or unnamed 0%".
#[cfg(any(target_os = "linux", test))]
fn describe_effective_idle_states(names: &[&str], ticks: &[u64], pause_ticks: u128) -> String {
    let total: u128 = ticks.iter().map(|&t| u128::from(t)).sum();
    let pause_ticks = pause_ticks.max(total).max(1);
    let share = |t: u128| (t * 100 + pause_ticks / 2) / pause_ticks;
    let mut parts: Vec<String> = names
        .iter()
        .zip(ticks)
        .map(|(n, &t)| format!("{n} {}%", share(u128::from(t))))
        .collect();
    parts.push(format!("awake or unnamed {}%", share(pause_ticks - total)));
    parts.join(", ")
}

/// The machine's idle states under the bench's control (bench-hashes #117,
/// Sam Shackleton's protocol): where every cpuidle `disable` file is
/// writable (the bench runs as root), the after-pause cells run once
/// more (the ControlledIdle* use cases) with every state but POLL and C1
/// switched off, so a call meets the core awake and the cell measures
/// the library alone; the shipped block, what users meet, stays the
/// first. The states are chosen by name: POLL and C1 kept, or POLL alone
/// where the machine has no plain C1 (the i7-12700K: C1E, C6, C8, C10).
/// Applied as a guard that writes each file's old value back when it
/// drops, so a run that ends early leaves the machine as it found it (a
/// run killed outright cannot; the header names the files).
struct IdleControl {
    /// Each state's `disable` file, with the value it held and whether
    /// the block keeps the state.
    files: Vec<(std::path::PathBuf, String, bool)>,
    /// Whether the machine has a plain C1 (kept beside POLL).
    has_c1: bool,
}

fn pattern_has_selected_work(
    roster: &Roster,
    point_orders: &[Vec<Vec<usize>>],
    pattern: &str,
) -> bool {
    roster.points.iter().any(|&point_index| {
        POINTS[point_index].use_case.pattern_key() == pattern
            && !point_orders[point_index].is_empty()
    })
}

fn restore_idle_entries(entries: &[(&std::path::Path, &str)]) -> Result<(), String> {
    let mut errors = Vec::new();
    for (path, held) in entries {
        if let Err(e) = fs::write(path, format!("{held}\n")) {
            errors.push(format!("{}: {e}", path.display()));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

impl IdleControl {
    /// The control for the cpuidle tree at `root` (`/sys/devices/system/cpu`):
    /// None where there are no states, or any `disable` file is not
    /// writable.
    fn detect(root: &std::path::Path) -> Option<IdleControl> {
        let mut files = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        for cpu in fs::read_dir(root).ok()?.flatten() {
            let name = cpu.file_name().to_string_lossy().into_owned();
            let Some(number) = name.strip_prefix("cpu") else {
                continue;
            };
            if number.parse::<u32>().is_err() {
                continue;
            }
            let Ok(states) = fs::read_dir(cpu.path().join("cpuidle")) else {
                continue;
            };
            for state in states.flatten() {
                let state_name = fs::read_to_string(state.path().join("name"))
                    .ok()?
                    .trim()
                    .to_owned();
                let disable = state.path().join("disable");
                let held = fs::read_to_string(&disable).ok()?.trim().to_owned();
                // Writable: open for writing succeeds (nothing written).
                fs::OpenOptions::new().write(true).open(&disable).ok()?;
                let keep = state_name == "POLL" || state_name == "C1";
                names.insert(state_name);
                files.push((disable, held, keep));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let has_c1 = names.contains("C1");
        (!files.is_empty() && files.iter().any(|(_, _, keep)| !keep))
            .then_some(IdleControl { files, has_c1 })
    }

    /// The states the block keeps, "POLL and C1" or "POLL alone".
    fn kept(&self) -> &'static str {
        if self.has_c1 {
            "POLL and C1"
        } else {
            "POLL alone"
        }
    }

    /// Switch every currently-enabled non-kept state off; on any write failure,
    /// roll back every file already changed before returning the error.
    fn try_apply(&self) -> Result<IdleControlGuard<'_>, String> {
        let mut changed: Vec<(&std::path::Path, &str)> = Vec::new();
        for (path, held, keep) in &self.files {
            if !keep && held != "1" {
                if let Err(e) = fs::write(path, "1\n") {
                    let rollback = restore_idle_entries(&changed);
                    let mut msg = format!("switching off {}: {e}", path.display());
                    if let Err(re) = rollback {
                        msg.push_str(&format!("; rollback also failed: {re}"));
                    }
                    return Err(msg);
                }
                changed.push((path.as_path(), held.as_str()));
            }
        }
        Ok(IdleControlGuard {
            changed,
            restored: false,
        })
    }

    /// Switch every other state off, until the guard restores them.
    fn apply(&self) -> IdleControlGuard<'_> {
        self.try_apply().unwrap_or_else(|e| panic!("{e}"))
    }

    /// The header's line: what the controlled cells keep, or why there
    /// are none.
    fn describe(control: Option<&IdleControl>) -> String {
        match control {
            Some(control) => format!(
                "the controlled cells keep {} and switch the other states off; run as root",
                control.kept()
            ),
            None => "none (no cpuidle states the bench can switch off: run as root for the controlled cells)".to_owned(),
        }
    }
}

struct IdleControlGuard<'a> {
    changed: Vec<(&'a std::path::Path, &'a str)>,
    restored: bool,
}

impl IdleControlGuard<'_> {
    /// Restore every file `apply()` changed, attempting all of them and
    /// surfacing any write failure.
    fn restore(mut self) -> Result<(), String> {
        self.restored = true;
        restore_idle_entries(&self.changed)
    }
}

impl Drop for IdleControlGuard<'_> {
    fn drop(&mut self) {
        if !self.restored {
            if let Err(e) = restore_idle_entries(&self.changed) {
                eprintln!("bench-hashes: restoring cpuidle states on drop failed: {e}");
            }
        }
    }
}

fn describe_idle_states(read: &dyn Fn(&str) -> Option<String>) -> String {
    let dir = "/sys/devices/system/cpu";
    let Some(driver) = read(&format!("{dir}/cpuidle/current_driver")) else {
        return "not reported by this OS".to_owned();
    };
    let driver = driver.trim();
    if driver == "none" {
        return "none listed (no cpuidle driver; the kernel's default idle)".to_owned();
    }
    let governor = read(&format!("{dir}/cpuidle/current_governor"))
        .map_or("?".to_owned(), |g| g.trim().to_owned());
    let mut states = Vec::new();
    for i in 0.. {
        let state = format!("{dir}/cpu0/cpuidle/state{i}");
        let Some(name) = read(&format!("{state}/name")) else {
            break;
        };
        let field =
            |f: &str| read(&format!("{state}/{f}")).map_or("?".to_owned(), |v| v.trim().to_owned());
        states.push(format!(
            "{} latency {} μs residency {} μs{}",
            name.trim(),
            field("latency"),
            field("residency"),
            if field("disable") == "1" {
                " disabled"
            } else {
                ""
            }
        ));
    }
    format!(
        "driver {driver}, governor {governor}; {}",
        states.join(", ")
    )
}

fn cpu_identity() -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") {
        let first = cpuinfo.split("\n\n").next().unwrap_or("");
        for key in [
            "CPU implementer",
            "CPU variant",
            "CPU part",
            "CPU revision",
            "model name",
            "microcode",
            "Features",
            "flags",
        ] {
            if let Some(line) = first
                .lines()
                .find(|line| line.split(':').next().is_some_and(|k| k.trim() == key))
            {
                parts.push(format!("{key}: {}", line.split_once(':').unwrap().1.trim()));
            }
        }
        for path in [
            "/sys/firmware/devicetree/base/compatible",
            "/sys/class/dmi/id/product_name",
        ] {
            if let Ok(model) = fs::read(path) {
                let model = String::from_utf8_lossy(&model)
                    .replace('\0', " ")
                    .trim()
                    .to_owned();
                if !model.is_empty() {
                    parts.push(format!("machine: {model}"));
                }
            }
        }
    }
    if cfg!(target_os = "macos") {
        for key in [
            "machdep.cpu.brand_string",
            "hw.perflevel0.physicalcpu",
            "hw.perflevel1.physicalcpu",
        ] {
            if let Some(value) = sysctl_value(key) {
                parts.push(format!("{key}: {value}"));
            }
        }
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        if let Some(brand) = windows_cpu_brand() {
            parts.push(format!("model name: {brand}"));
        }
        let sig = core::arch::x86_64::__cpuid(1).eax;
        let stepping = sig & 0xf;
        let base_model = (sig >> 4) & 0xf;
        let base_family = (sig >> 8) & 0xf;
        let ext_model = (sig >> 16) & 0xf;
        let ext_family = (sig >> 20) & 0xff;
        let family = if base_family == 0xf {
            base_family + ext_family
        } else {
            base_family
        };
        let model = if base_family == 0x6 || base_family == 0xf {
            (ext_model << 4) | base_model
        } else {
            base_model
        };
        parts.push(format!(
            "cpuid: family {family} model {model} stepping {stepping}"
        ));
    }
    parts.join(" · ")
}

fn utc_timestamp() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must be after the Unix epoch");

    assert!(
        duration.as_secs() <= i64::MAX as u64,
        "system time must fit in the Gregorian conversion"
    );

    let total_seconds = duration.as_secs() as i64;
    let days = total_seconds.div_euclid(86_400);
    let seconds_in_day = total_seconds.rem_euclid(86_400);

    let hour = seconds_in_day / 3600;
    let minute = (seconds_in_day % 3600) / 60;
    let second = seconds_in_day % 60;

    let (year, month, day) = civil_date_from_unix_days(days);

    format!(
        "{year:04}-{month:02}-{day:02} \
         {hour:02}:{minute:02}:{second:02} UTC"
    )
}

fn civil_date_from_unix_days(unix_days: i64) -> (i64, i64, i64) {
    let shifted = unix_days + 719_468;

    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;

    let day_of_era = shifted - era * 146_097;

    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;

    let mut year = year_of_era + era * 400;

    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);

    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;

    let month = month_prime + if month_prime < 10 { 3 } else { -9 };

    if month <= 2 {
        year += 1;
    }

    (year, month, day)
}

fn sanitize_alphanumeric(input: &str) -> String {
    let sanitized: String = input.chars().filter(char::is_ascii_alphanumeric).collect();

    assert!(
        !sanitized.is_empty(),
        "sanitized identifier must not be empty; input was {input:?}"
    );

    sanitized
}

fn output_directory(machine: &MachineMetadata) -> std::path::PathBuf {
    let cpu = sanitize_alphanumeric(&machine.cpu_type);
    let os = sanitize_alphanumeric(&machine.os_type);

    std::path::PathBuf::from("benchmark-results").join(format!("{cpu}.{os}"))
}

/* Provenance that describes the run as a whole. */

/* Provenance that belongs to one contender and hides with it: the
implementation and its mode. */

fn xml_escape(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());

    for character in input.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }

    escaped
}

mod b3sum;
mod beside;
mod chart;
mod check;
mod diag_alloc;
#[cfg(test)]
mod harness_tests;
mod samecode;
#[cfg(test)]
mod require_nextest {
    include!("../tools/require_nextest.rs");
}
mod crowd;
mod map;
mod overview;

#[cfg(test)]
mod correctness_tests {
    /// No std map with its per-process random seed: each draw would lay a
    /// run's heap out its own way (bench-hashes #65 found the main
    /// thread's kept buffers at a new offset in every process).
    #[test]
    fn every_map_is_seeded() {
        for (name, source) in [
            ("main.rs", include_str!("main.rs")),
            ("b3sum.rs", include_str!("b3sum.rs")),
        ] {
            let std_maps = source
                .lines()
                .filter(|l| {
                    l.contains(concat!("std::collections::", "HashMap"))
                        || l.contains(concat!("std::collections::", "HashSet"))
                })
                .count();
            assert_eq!(
                std_maps,
                if name == "main.rs" { 2 } else { 0 },
                "{name}: a std map outside the Map and Set aliases"
            );
        }
    }

    use super::*;

    /// pmset's outputs on an M4 Max (fork runner jobs 350 and 351, September 27, 2026).
    #[test]
    fn power_from_pmset() {
        let settings = "System-wide power settings:\nCurrently in use:\n standby              1\n sleep                1 (sleep prevented by powerd)\n powermode            2\n womp                 0\n";
        let battery = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=35389539)\t47%; discharging; 2:36 remaining present: true\n";
        let power = Power::parse_pmset(battery, settings).unwrap();
        assert!(power.on_battery && power.slowing());
        assert_eq!(
            power.describe(),
            "battery power (47% charged), High Power mode"
        );
        let mains = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=35389539)\t48%; charging; 1:10 remaining present: true\n";
        let power = Power::parse_pmset(
            mains,
            &settings.replace("powermode            2", "lowpowermode         1"),
        )
        .unwrap();
        assert!(!power.on_battery && power.low_power);
        assert_eq!(power.describe(), "mains power, Low Power Mode");
        // Linux: a desktop with no battery and no platform profile reports
        // its CPU frequency policy; a laptop its battery; "power" is low power.
        let (gov, epp) = (vec!["powersave".to_owned()], vec!["performance".to_owned()]);
        let linux = Power::parse_linux(&[], None, &gov, &epp).unwrap();
        assert_eq!(linux.describe(), "mains power, no battery, CPU frequency governor powersave, energy-performance preference performance");
        assert!(!linux.slowing());
        let laptop = Power::parse_linux(
            &[
                (
                    "Battery".to_owned(),
                    Some("Discharging".to_owned()),
                    Some(61),
                ),
                ("Mains".to_owned(), None, None),
            ],
            Some("balanced"),
            &[],
            &["power".to_owned()],
        )
        .unwrap();
        assert_eq!(laptop.describe(), "battery power (61% charged), platform profile balanced, energy-performance preference power");
        assert!(laptop.slowing());
        assert!(Power::parse_linux(&[], None, &[], &[]).is_none());
        let desktop = Power::parse_pmset("Now drawing from 'AC Power'\n", "").unwrap();
        assert!(!desktop.slowing());
        assert_eq!(desktop.describe(), "mains power");
    }

    /// Fixed and Measured: the one division rounds half up at 2^-64, and the
    /// display rounds once, with three significant digits at every size.
    /// Expected answers worked by hand.
    #[test]
    fn fixed_point_rounds_once_and_late() {
        let t = |ns, units| Fixed(clocks::summary::mean([(ns, units)]));
        assert_eq!(t(3, 1), Fixed(3 << 64));
        assert_eq!(t(1, 3), Fixed(((1u128 << 64) + 1) / 3)); // 2^64 / 3 rounds up
        assert_eq!(t(2, 3), Fixed(((2u128 << 64) + 1) / 3));
        for (ns, units, shown) in [
            (437, 1000, "0.437"),
            (3114, 100_000, "0.0311"),
            (311, 100_000, "0.00311"),
            (121_362, 1000, "121.362"),
            (1, 3, "0.333"),
            (2, 3, "0.667"),
            (1, 30, "0.0333"),
            (99_995, 1_000_000, "0.1000"), // 0.099995 keeps four decimals, rounds up
            (1_000_000, 1_000_000_000, "0.00100"),
            (1, 1_000_000, "0.000001"),
        ] {
            assert_eq!(t(ns, units).format_ns(), shown, "{ns}/{units}");
        }
    }

    fn point(label: &str, use_case: UseCase) -> usize {
        POINTS
            .iter()
            .position(|point| point.label == label && point.use_case == use_case)
            .unwrap()
    }

    /// Results and samples for two contenders over `rounds` rounds: each
    /// cell's sample in round r is `value(contender, point, r)` ns over one
    /// unit, solo and both shared copies alike (the shared ones for the
    /// nonstop use cases alone), summarised as measure_all does.
    fn run(
        roster: &Roster,
        rounds: usize,
        value: impl Fn(usize, usize, usize) -> u64,
    ) -> (Results, RunSamples) {
        let empty = || -> Samples { vec![vec![Vec::new(); POINT_COUNT]; roster.len()] };
        let mut samples = RunSamples {
            solo: empty(),
            shared: std::array::from_fn(|_| empty()),
            solo_started_ns: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
            shared_started_ns: std::array::from_fn(|_| {
                vec![vec![Vec::new(); POINT_COUNT]; roster.len()]
            }),
            solo_cpu_ns: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
            solo_energy_nj: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
            solo_counts: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
            shared_counts: std::array::from_fn(|_| {
                vec![vec![Vec::new(); POINT_COUNT]; roster.len()]
            }),
            solo_cpu: vec![vec![Vec::new(); POINT_COUNT]; roster.len()],
            shared_cpu: std::array::from_fn(|_| vec![vec![Vec::new(); POINT_COUNT]; roster.len()]),
        };
        let mut results: Results = vec![vec![None; POINT_COUNT]; roster.len()];
        for a in 0..roster.len() {
            for &p in &roster.points {
                for r in 0..rounds {
                    let v = Measured::new(value(a, p, r), 1);
                    samples.solo[a][p].push(v);
                    for pl in Placement::ALL {
                        if Scenario::Shared(pl).measures(roster.algorithms[a], POINTS[p].use_case) {
                            let i = pl.index();
                            samples.shared[i][a][p].extend([v, v]);
                            // Separate starts cross load-window boundaries, and
                            // distinguish the two copies from one another.
                            samples.shared_started_ns[i][a][p].extend([
                                10_000_000 + r as u64 * 1_000_000,
                                11_000_000 + r as u64 * 1_000_000,
                            ]);
                            // Copy 0 on CPU 2, copy 1 on CPU 5.
                            samples.shared_cpu[i][a][p].extend([Some(2), Some(5)]);
                        }
                    }
                    samples.solo_started_ns[a][p].push(r as u64 * 1_000_000);
                    samples.solo_cpu[a][p].push(Some(3));
                    samples.solo_cpu_ns[a][p].push(Some(2 * value(a, p, r)));
                    samples.solo_energy_nj[a][p].push(Some(3 * value(a, p, r)));
                    let v = value(a, p, r);
                    samples.solo_counts[a][p].push(Some(clocks::Counts {
                        p: clocks::Level {
                            cycles: 4 * v,
                            instructions: 5 * v,
                            cache_references: 6 * v,
                            cache_misses: 7 * v,
                            time_ns: v,
                        },
                        e: clocks::Level::default(),
                    }));
                }
                results[a][p] = Some(Cell {
                    solo: Mean::of(&samples.solo[a][p]),
                    shared: Placement::ALL.map(|pl| {
                        Scenario::Shared(pl)
                            .measures(roster.algorithms[a], POINTS[p].use_case)
                            .then(|| Mean::of(&samples.shared[pl.index()][a][p]))
                    }),
                });
            }
        }
        (results, samples)
    }

    include!("fingerprint.rs");

    /// The fingerprint build.rs writes, on a fixed hash: BLAKE3 of the empty
    /// input in 64 lowercase hex characters.
    #[test]
    fn a_fingerprint_is_the_hex_of_the_hash() {
        let hash = *blake3::hash(b"").as_bytes();
        assert_eq!(
            fingerprint(&hash),
            "dirty-af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
    }

    /// This build's own status: `clean`, or a fingerprint (above) that
    /// decodes to 32 bytes.
    /// A source line names both commits and both trees' states. Matching
    /// labels leave build and run settings to their recorded provenance.
    #[test]
    fn each_side_names_its_builds() {
        let (bench, servil) = (
            "1c1958de1234567890abcdef1234567890abcdef",
            "68fd3e57d4a805dff77981d5ac223b309c97989f",
        );
        let info = |status: &str| {
            format!("blake3-servil 0.8.0 (local checkout); source ..; branch HEAD; commit {servil}; {status}")
        };
        let clean = provenance(bench, "clean", &info("clean"));
        assert_eq!(clean, "bench 1c1958de1234 clean; servil 68fd3e57d4a8 clean");
        let dirty = provenance(bench, "clean", &info("dirty-ᕖᣇጎ"));
        assert_eq!(
            dirty,
            "bench 1c1958de1234 clean; servil 68fd3e57d4a8 dirty-ᕖᣇጎ"
        );
        assert_eq!(
            provenance(bench, "clean", ""),
            "bench 1c1958de1234 clean; no servil"
        );
        let one = sides("compare", &[clean.clone()], &[clean.clone()]);
        assert!(one.ends_with(
            "compare: both sides report the same sources; build and run settings may differ\n"
        ));
        let multiple = sides(
            "compare",
            &[clean.clone(), dirty.clone()],
            &[clean.clone(), dirty.clone()],
        );
        assert!(multiple.ends_with(
            "compare: both sides report the same sources; build and run settings may differ\n"
        ));
        let two = sides("compare", &[clean.clone()], &[dirty.clone()]);
        assert_eq!(
            two,
            format!("compare: old side: {clean}\ncompare: new side: {dirty}\n")
        );
    }

    #[test]
    fn a_dirty_status_is_hex_of_its_hash() {
        if let Some(hex) = GIT_CLEAN_STATUS.strip_prefix("dirty-") {
            assert_eq!(hex.len(), 64, "{GIT_CLEAN_STATUS}");
            assert!(
                hex.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{GIT_CLEAN_STATUS}"
            );
        } else {
            assert_eq!(GIT_CLEAN_STATUS, "clean");
        }
    }

    #[test]
    fn seeded_hasher_is_deterministic_and_sensitive() {
        use std::hash::{BuildHasher, Hasher};
        let hash_of = |parts: &[&[u8]]| {
            let mut h = Seeded.build_hasher();
            for p in parts {
                h.write(p);
            }
            h.finish()
        };
        assert_eq!(hash_of(&[b"blake3-servil"]), hash_of(&[b"blake3-servil"]));
        assert_ne!(hash_of(&[b"a"]), hash_of(&[b"a\0"]));
        assert_ne!(hash_of(&[b"ab", b"c"]), hash_of(&[b"a", b"bc"]));
        assert_ne!(
            hash_of(&[b"0123456789abcdef"]),
            hash_of(&[b"0123456789abcdee"])
        );
    }

    #[test]
    fn parse_linux_cpuinfo_and_os_type_match_hosts() {
        let x86 = "processor\t: 0\nmodel name\t: AMD EPYC 9255 24-Core Processor\n\nprocessor\t: 1\nmodel name\t: AMD EPYC 9255 24-Core Processor\n";
        assert_eq!(
            parse_linux_cpuinfo(x86),
            (Some("AMD EPYC 9255 24-Core Processor".to_owned()), 2)
        );
        let arm =
            "processor\t: 0\nCPU implementer\t: 0xc0\n\nprocessor\t: 1\nCPU implementer\t: 0xc0\n";
        assert_eq!(parse_linux_cpuinfo(arm), (None, 2));
        assert_eq!(format_os_type("macos", "25.4.0"), "darwin25");
        assert_eq!(
            format_os_type("linux", "7.0.0-43-generic"),
            "linux7.0.0-43-generic"
        );
        let (cpu, count, os) = host_cpu_and_kernel();
        assert!(!cpu.is_empty());
        assert!(count > 0);
        if cfg!(target_os = "macos") {
            assert!(os.starts_with("darwin"), "{os}");
        } else if cfg!(target_os = "linux") {
            assert!(
                os.starts_with("linux") && !os.ends_with("unreported"),
                "{os}"
            );
        }
    }

    #[test]
    fn expect_servil_takes_only_the_named_clean_commit() {
        let c = "934dee8902889186e3da9b62edf43699dd1c6305";
        let patched = format!("blake3-servil (local checkout); source https://github.com/johnservil/BLAKE3; branch HEAD; commit {c}; clean; single-threaded");
        expect_servil(c, &patched);
        let pin = "blake3-servil 0.3.0+2e4f; source https://github.com/johnservil/BLAKE3; commit 49b43b1d317305dbd25e1aa93d56f307430a1205; clean";
        let dirty = patched.replace("; clean;", "; dirty-00ab;");
        for (expected, info) in [(c, pin), (c, dirty.as_str()), (&c[..12], patched.as_str())] {
            let r = std::panic::catch_unwind(|| expect_servil(expected, info));
            assert!(r.is_err(), "{expected} accepted {info}");
        }
    }

    /// A judged cell's line says how far its pairs spread, beside their
    /// mean and before the pairs themselves: each pair is a link layout of
    /// its own, so the spread is what a layout and a run move the cell.
    #[test]
    fn a_judged_line_says_how_far_its_pairs_spread() {
        assert_eq!(
            super::judged_line("SLOWER", "blake3-servil-mt|solo|MerkleTree|16384", 1206, &[2946, 730, 1599, 1000]),
            "  SLOWER blake3-servil-mt|solo|MerkleTree|16384: +20.6% (the pairs' geometric mean; 4 pairs, from -27.0% to +194.6%: +194.6% -27.0% +59.9% +0.0%)"
        );
    }

    #[test]
    fn cell_counters_and_counter_note_summarize_hardware_counts() {
        let key = "blake3-servil-mt|solo|ContinuousMessages|4 KiB".to_owned();
        let file = SamplesFile {
            headers: Vec::new(),
            load: "quiet".to_owned(),
            power: "mains".to_owned(),
            cells: vec![(
                key.clone(),
                vec![Measured::new(100, 10), Measured::new(100, 10)],
            )],
            cpu: Vec::new(),
            energy: Vec::new(),
            cores: vec![(
                key.clone(),
                vec![
                    [100, 400, 800, 50, 10, 50, 200, 400, 25, 10],
                    [100, 600, 1200, 50, 20, 50, 200, 400, 25, 0],
                ],
            )],
            cpus: Vec::new(),
        };
        let counters = super::cell_counters(&file);
        let c = counters[&key];
        assert_eq!(c.cycles, Some((1400u128 << 64) / 20));
        assert_eq!(c.instructions, Some((2800u128 << 64) / 20));
        assert_eq!(c.cache_misses, Some((40u128 << 64) / 20));

        assert_eq!(super::counter_note(&[], &[], &[], 3), "");
        let cycles = [(1000u128 << 64, 1050u128 << 64); 3];
        let ins = [(2000u128 << 64, 2020u128 << 64); 3];
        let misses = [(100u128 << 64, 90u128 << 64); 2]; // incomplete pair count omitted
        assert_eq!(
            super::counter_note(&cycles, &ins, &misses, 3),
            " [cycles +5.0%, instructions +1.0%]"
        );
    }

    #[test]
    fn regress_merges_the_sides_sizes() {
        let old =
            format!("{SIZES_VERSION}\nsha256\t64 B\t40\nblake3-servil-mt\tcontinuous 64 B\t9\n");
        let new = format!("{SIZES_VERSION}\nsha256\t64 B\t44\nblake3-servil-mt\tcontinuous 64 B\t7\nblake3-servil-mt\tcontinuous batch 16\t3\n");
        assert_eq!(merge_sizes(&old, &new), format!("{SIZES_VERSION}\nsha256\t64 B\t40\nblake3-servil-mt\tcontinuous 64 B\t9\nblake3-servil-mt\tcontinuous batch 16\t3\n"));
    }

    #[test]
    fn kept_results_require_a_new_or_empty_directory() {
        let dir = std::env::temp_dir().join(format!("bench-keep-directory-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let kept = dir.join("new/records");
        prepare_keep_dir(&kept);
        assert!(kept.is_dir());
        prepare_keep_dir(&kept);
        let sample = kept.join("run-001-old.tsv");
        fs::write(&sample, "earlier evidence").unwrap();
        let refused = std::panic::catch_unwind(|| prepare_keep_dir(&kept));
        assert_eq!(fs::read_to_string(&sample).unwrap(), "earlier evidence");
        assert!(
            refused.is_err(),
            "reuse must stop before overwriting or mixing records"
        );
        // Both command boundaries stop here, before a checkout, build, clock
        // or child process. This also checks that they share the precondition.
        let commands: [fn(&[String]) -> i32; 2] = [crate::check::command, regress_command];
        let args = ["--keep".to_owned(), kept.display().to_string()];
        for command in commands {
            let error = std::panic::catch_unwind(|| command(&args))
                .expect_err("the occupied record directory must stop this command");
            assert_eq!(
                error.downcast_ref::<String>().unwrap(),
                &format!(
                    "--keep {} must be new or empty; existing records are preserved",
                    kept.display()
                )
            );
            assert_eq!(fs::read_to_string(&sample).unwrap(), "earlier evidence");
        }
        let file = dir.join("a-file");
        fs::write(&file, "also preserved").unwrap();
        assert!(std::panic::catch_unwind(|| prepare_keep_dir(&file)).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "also preserved");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retried_pairs_are_kept_outside_the_probe_comparison() {
        let dir = std::env::temp_dir().join(format!("bench-retried-pair-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("run-001-old.tsv"), dir.join("run-002-new.tsv"));
        fs::write(&old, "old: quiet").unwrap();
        fs::write(&new, "new: busy").unwrap();
        keep_retried_pair(Some(&old), Some(&new));
        assert!(
            !old.exists() && !new.exists(),
            "both sides of an abandoned pair leave the comparison"
        );
        assert_eq!(
            fs::read_to_string(dir.join("retried/run-001-old.tsv")).unwrap(),
            "old: quiet"
        );
        assert_eq!(
            fs::read_to_string(dir.join("retried/run-002-new.tsv")).unwrap(),
            "new: busy"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// Every point hashes a prefix of one buffer: the input of each size is
    /// the first bytes of every larger one.
    #[test]
    fn inputs_are_prefixes_of_the_largest() {
        let largest = make_input_seeded(1 << 20, 1);
        for bytes in [0, 1, 63, 64, 4096, 4470, 1 << 20] {
            assert_eq!(
                make_input_seeded(bytes, 1),
                largest[..bytes],
                "{bytes} bytes"
            );
        }
    }

    /// The benchmark asks of BLAKE3-Servil exactly what FROZEN.md says it does.
    #[test]
    fn frozen_contract_matches_frozen_md() {
        let manifest = include_str!("../FROZEN.md");
        let start = manifest
            .find("```frozen\n")
            .expect("FROZEN.md has a frozen block")
            + "```frozen\n".len();
        let end = start
            + manifest[start..]
                .find("```")
                .expect("the frozen block ends");
        assert_eq!(
            &manifest[start..end],
            frozen_contract(),
            "the benchmark's contract with BLAKE3-Servil changed: update FROZEN.md under its decision rules and record the reason"
        );
    }

    #[test]
    fn mean_is_the_shared_rule_every_sample_counted() {
        // 99 samples of 1000 ns and one of 1,000,000 over one unit each: the
        // slow one counts in full, 10,990 ns a unit, as clocks::summary says
        // (a rule that set it aside would read 1000: bench #60, October 23).
        let mut samples = vec![Measured::new(1000, 1); 99];
        samples.push(Measured::new(1_000_000, 1));
        assert_eq!(
            clocks::summary::mean(samples.iter().map(|m| (m.ns, m.units))),
            10_990u128 << 64
        );
        assert_eq!(Mean::of(&samples).fixed().0, 10_990u128 << 64);
        assert_eq!(Mean::of(&samples).format_ns(1), "10990.000");
    }

    #[test]
    fn repeated_runs_and_repeated_arguments_keep_their_path_count() {
        let paths: Vec<String> = (0..16).map(|i| format!("program-{i}")).collect();
        let repeated: Vec<String> = paths.iter().cycle().take(64).cloned().collect();
        assert_eq!(executable_paths_used(&repeated, 64), 16);
        assert_eq!(executable_paths_used(&paths, 64), 16);
        assert_eq!(
            executable_paths_used(&paths, 3),
            3,
            "unused arguments stay out"
        );
        assert_eq!(
            executable_paths_used(&["a".into(), "a".into(), "b".into()], 2),
            1
        );
        assert_eq!(executable_paths_used(&[], 0), 0);
    }

    #[test]
    fn means_at_decimal_halfways_round_the_original_measurement_once() {
        // Independently established rational values: 2135/400 = 5.3375,
        // 20555/400 = 51.3875; half-up decimal rounding gives these anchors.
        for (ns, expected) in [(2135, "5.338"), (20555, "51.388")] {
            let measured = [Measured::new(ns, 400), Measured::new(ns, 400)];
            let statistics = Mean::of(&measured);
            assert_eq!(statistics.format_ns(1), expected);
            assert_eq!(statistics.format_ns(400), format!("{ns}.000"));
        }
        // Total time over total work: 4000 ns over 800 units, 5 ns a unit.
        assert_eq!(
            Mean::of(&[Measured::new(3000, 400), Measured::new(1000, 400)]).format_ns(1),
            "5.000"
        );
    }

    #[test]
    fn prepared_samples_select_the_promised_api_and_keep_digest_space() {
        blake3_servil::initialize();
        CALLS.with(|calls| calls.borrow_mut().clear());
        let input = make_input(MESSAGE_LEN);
        take_sample(
            Algorithm::Blake3ServilSt,
            &input,
            Point::one("", MESSAGE_LEN),
            2,
        );
        take_sample(Algorithm::Blake3ServilSt, &input, Point::many("", 1), 3);
        /* One untimed call before each sample's timed ones (clocks: each timed call follows the same call). */
        assert_eq!(
            CALLS.with(|calls| calls.borrow().clone()),
            [
                "hash",
                "hash",
                "hash",
                "hash_many",
                "hash_many",
                "hash_many",
                "hash_many"
            ]
        );
    }

    /// compare's quantity to judge by (bench-hashes #127): a file whose
    /// cell took the same wall time and cycles a unit as another's but
    /// more instructions reads level by wall and by cycles and slower by
    /// instructions; a cell without counts is judged by wall alone.
    /// A level solo cell of a single-threaded contender whose instructions
    /// moved beyond the margin the same way in every pair is named (either
    /// way, the larger move first); one at the margin in any pair, counted
    /// in fewer pairs than the run had, multithreaded, or shared, is not.
    /// A cell's visits spread over the rounds: `visits` of `rounds` slots
    /// take a sample, evenly, and a slot past the rounds (the round plus
    /// the point's offset) wraps; visits at or past the rounds take every
    /// slot.
    #[test]
    fn cell_visits_spread_over_the_rounds() {
        let taken = |rounds: usize, visits: usize| -> Vec<usize> {
            (0..rounds)
                .filter(|&slot| cell_wants_sample(slot, rounds, visits))
                .collect()
        };
        assert_eq!(taken(12, 4), vec![0, 3, 6, 9]);
        assert_eq!(taken(12, 5), vec![0, 3, 5, 8, 10]);
        assert_eq!(taken(12, 12).len(), 12);
        assert_eq!(taken(12, 40).len(), 12);
        assert_eq!(taken(7, 1), vec![0]);
        for slot in 0..36 {
            assert_eq!(
                cell_wants_sample(slot, 12, 5),
                cell_wants_sample(slot % 12, 12, 5),
                "slot {slot} wraps"
            );
        }
    }

    /// The sizes cache's context names the power source and mode, and
    /// leaves the battery's charge out: it changes by the minute and sizes
    /// nothing.
    #[test]
    fn the_sizes_context_ignores_the_batterys_charge() {
        let roster = Roster::new(
            vec![Algorithm::Sha256],
            true,
            None,
            Some(1),
            &TO_MEASURE_SPEED,
            None,
        );
        let mut machine = machine_metadata();
        let power = |percent| {
            Some(Power {
                on_battery: true,
                battery_percent: percent,
                mode: Some("Low Power Mode".to_owned()),
                low_power: true,
            })
        };
        machine.power = [power(Some(80)), None];
        let at_80 = sizes_context(&roster, &machine, None);
        machine.power = [power(Some(35)), None];
        let at_35 = sizes_context(&roster, &machine, None);
        assert_eq!(at_80, at_35, "the charge sizes nothing");
        let power_line = |context: &[(String, String)]| {
            context
                .iter()
                .find(|(k, _)| k == "power")
                .unwrap()
                .1
                .clone()
        };
        assert_eq!(power_line(&at_80), "battery power, Low Power Mode");
        machine.power = [
            power(Some(80)).map(|p| Power {
                on_battery: false,
                ..p
            }),
            None,
        ];
        assert_ne!(
            power_line(&sizes_context(&roster, &machine, None)),
            power_line(&at_80),
            "the source sizes"
        );
    }

    /// The second stage's eight places go to the two kinds of suspect in
    /// turn. The case is bench-hashes #166's: 17 level cells with moved
    /// counts and two cells slower beyond the margin; both slower cells
    /// keep a place.
    #[test]
    fn a_slower_cell_keeps_a_place_among_many_moved_counts() {
        let moved: Vec<String> = (0..17).map(|i| format!("st|solo|moved {i}")).collect();
        let moved: Vec<&str> = moved.iter().map(String::as_str).collect();
        let slower = [
            "mt|shared-one-cache|ContinuousMessages|4 MiB",
            "mt|shared-one-cache|ContinuousMessages|16 MiB",
        ];
        let suspects = suspects_in_turn(&moved, &slower);
        assert_eq!(
            suspects,
            [moved[0], slower[0], moved[1], slower[1], moved[2], moved[3], moved[4], moved[5]],
            "in turn, a moved count first; the moved counts fill what the slower cells leave"
        );
        // Either kind alone takes the places in its own order.
        assert_eq!(suspects_in_turn(&moved, &[]), moved[..REGRESS_SUSPECTS]);
        assert_eq!(suspects_in_turn(&[], &slower), slower);
        // Many of both: four places each.
        let many: Vec<String> = (0..9).map(|i| format!("mt|shared|slower {i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(
            suspects_in_turn(&moved, &many),
            [moved[0], many[0], moved[1], many[1], moved[2], many[2], moved[3], many[3]]
        );
    }

    #[test]
    fn instructions_moved_names_cells_beyond_the_margin_in_every_pair() {
        let ratios: std::collections::BTreeMap<String, Vec<u64>> = [
            (
                "blake3-servil-st|solo|OneMessage|3839 B",
                vec![1012, 1011, 1013, 1012],
            ),
            (
                "blake3-servil-st|solo|OneMessage|64 B",
                vec![990, 991, 989, 990],
            ),
            (
                "blake3-servil-st|solo|OneMessage|1 KiB",
                vec![1005, 1005, 1005, 1005],
            ),
            (
                "blake3-servil-st|solo|OneMessage|2 KiB",
                vec![1000, 1000, 1000, 1300],
            ),
            // Beyond in the median, at the margin in one pair: a count that
            // moves with the layout, no change in the code.
            (
                "blake3-servil-st|solo|InterleavedTurn|256",
                vec![1012, 1011, 1004, 1013],
            ),
            (
                "blake3-servil-st|solo|OneMessage|4 KiB",
                vec![1012, 1012, 1012],
            ),
            // A pool's caller spins while it waits: its count is no evidence.
            (
                "blake3-servil-mt|solo|OneMessage|1 MiB",
                vec![1030, 1040, 1050, 1060],
            ),
            (
                "blake3-servil-st|shared-one-cache|LentMessages|64 B",
                vec![1030, 1040, 1050, 1060],
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        assert_eq!(
            instructions_moved(&ratios, 4),
            vec![
                ("blake3-servil-st|solo|OneMessage|3839 B".to_owned(), 1012),
                ("blake3-servil-st|solo|OneMessage|64 B".to_owned(), 990),
            ],
            "beyond the margin the same way in every pair, the larger move first; st solo cells alone"
        );
        assert!(instructions_moved(&Default::default(), 4).is_empty());
    }

    /// A cell's instructions a unit sum both kinds of core over every
    /// sample, over the units; a cell without counts has none; the wall
    /// mean is the samples' regardless.
    #[test]
    fn cell_instructions_sum_both_kinds_over_the_units() {
        let dir =
            std::env::temp_dir().join(format!("bench-cell-instructions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, instructions: u64, counts: bool| -> String {
            let core = if counts {
                (0..3)
                    .map(|i| {
                        // P and E both counted: the reader sums the kinds.
                        format!(
                            "{}:{}:{}:7:1:{}:{}:{}:2:1",
                            1000 + i,
                            4000 + 4 * i,
                            instructions + i,
                            500 + i,
                            1000 + 2 * i,
                            instructions / 10
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                "-".to_owned()
            };
            let text = format!(
                "{SAMPLES_VERSION}\n# bench-hashes version: test\n# load: quiet\n# power: mains power\n{SAMPLES_COLUMNS}\nblake3-servil-st\tsolo\tOneMessage\t64 B\tB\t1000/64,1001/64,1002/64\t0,1,2\t-\t-\t{core}\t3,3,3\n"
            );
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            path.to_str().unwrap().to_owned()
        };
        let key = "blake3-servil-st|solo|OneMessage|64 B";
        let (old, new) = (
            read_samples(&write("old.tsv", 20_000, true)),
            read_samples(&write("new.tsv", 21_000, true)),
        );
        let (o, n) = (
            cell_counters(&old)[key].instructions.unwrap(),
            cell_counters(&new)[key].instructions.unwrap(),
        );
        assert!(
            n > o && (49..=51).contains(&((n - o) * 1000 / o)),
            "5% more instructions a unit: {o} to {n}"
        );
        // P (20000 + 20001 + 20002) + E (3 x 2000), over 192 B.
        assert_eq!(o >> 64, (60_003 + 6_000) / 192);
        assert_eq!(
            cell_means(old)[0].wall,
            cell_means(new)[0].wall,
            "the same wall time"
        );
        let none = read_samples(&write("none.tsv", 0, false));
        assert!(cell_counters(&none).is_empty(), "no counts: none");
        // Counts present and all zero: an older bench where it read none
        // (the Mac's check against 0.8 stopped dividing by them,
        // bench-hashes #173).
        let zeros = format!(
            "{SAMPLES_VERSION}\n# bench-hashes version: test\n# load: quiet\n# power: mains power\n{SAMPLES_COLUMNS}\nblake3-servil-st\tsolo\tOneMessage\t64 B\tB\t100/64,100/64,100/64\t1,2,3\t-\t-\t1000:4000:0:7:1:0:0:0:2:1,1000:4000:0:7:1:0:0:0:2:1,1000:4000:0:7:1:0:0:0:2:1\t0,0,0\n"
        );
        let path = dir.join("zero-counts.tsv");
        std::fs::write(&path, zeros).unwrap();
        assert!(
            cell_counters(&read_samples(path.to_str().unwrap()))[key]
                .instructions
                .is_none(),
            "instructions of zero: none"
        );
        assert_eq!(cell_means(none).len(), 1);
        // A CPU-time column of zeros (a platform that counts none writes
        // "-", but a zero is the same absence) reads as none.
        let zero_cpu = format!(
            "{SAMPLES_VERSION}\n# bench-hashes version: test\n# load: quiet\n# power: mains power\n{SAMPLES_COLUMNS}\nblake3-servil-st\tsolo\tOneMessage\t64 B\tB\t1000/64,1001/64,1002/64\t0,1,2\t0,0,0\t-\t-\t3,3,3\n"
        );
        let path = dir.join("zero-cpu.tsv");
        std::fs::write(&path, zero_cpu).unwrap();
        let summary = cell_means(read_samples(path.to_str().unwrap())).remove(0);
        assert_eq!(
            (summary.cpu, summary.energy),
            (None, None),
            "zero CPU time a unit: none"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn samples_file_places_each_sample_in_the_load_windows() {
        // A machine with one cache (the i7's table), so the shared rows read
        // the same on every machine CI runs (a Mac offers no pair).
        set_topology_for_tests(Topology::from_tables(
            (0..20)
                .map(|c| if c < 16 { c / 2 * 2 } else { c })
                .collect(),
            vec![0; 20],
            vec![0; 20],
            (0..16).collect(),
        ));
        blake3_servil::initialize();
        let roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt],
            true,
            Some(vec![
                point("64 B", UseCase::OneMessage),
                point("128 B", UseCase::OneMessage),
                point("64 B", UseCase::LentMessages),
                point("256 B", UseCase::LentMessages),
            ]),
            Some(3),
            &TO_CHECK_FOR_REGRESSIONS,
            None,
        );
        let (_, samples) = run(&roster, 3, |_, _, r| 10_000 + r as u64);
        let mut machine = machine_metadata();
        machine.load = vec![
            clocks::load::Window {
                start_ns: 0,
                end_ns: 1_500_000,
                other_milli_cpus: 1200,
                steal_milli_cpus: 0,
            },
            clocks::load::Window {
                start_ns: 1_500_000,
                end_ns: 3_000_000,
                other_milli_cpus: 100,
                steal_milli_cpus: 7,
            },
        ];
        let tsv = generate_samples_tsv(&roster, &samples, &machine, "test");
        assert!(tsv.starts_with("# bench-hashes samples v10\n"));
        // The main run's own file carries the shared provenance first.
        assert_eq!(
            &harness_tests::header_keys(&tsv)[..harness_tests::PROVENANCE.len()],
            harness_tests::PROVENANCE,
            "{tsv}"
        );
        assert!(tsv.contains("\n# load: busy: "), "{tsv}");
        assert!(tsv.contains("\n# load windows (start ms-end ms:other milli-CPUs:steal milli-CPUs): 0-1:1200:0,1-3:100:7\n"), "{tsv}");
        assert!(tsv.contains("\ncontender\tscenario\tuse_case\tpoint\tunit\tns/units\tstart ms\tcpu ns\tenergy nJ\tcore counts\tcpu\n"));
        assert!(tsv.contains("\nblake3-servil-st\tsolo\tOneMessage\t64 B\tB\t10000/1,10001/1,10002/1\t0,1,2\t20000,20002,20004\t30000,30003,30006\t10000:40000:50000:60000:70000:0:0:0:0:0,10001:40004:50005:60006:70007:0:0:0:0:0,10002:40008:50010:60012:70014:0:0:0:0:0\t3,3,3\n"), "{tsv}");
        // The multithreaded contender's shared rows, the two copies in turn,
        // each sample's CPU with it; a single-threaded contender has none.
        assert!(tsv.contains("\nblake3-servil-mt\tshared-one-cache\tLentMessages\t64 B\tB\t10000/1,10000/1,10001/1,10001/1,10002/1,10002/1\t10,11,11,12,12,13\t-\t-\t-\t2,5,2,5,2,5\n"), "{tsv}");
        // The second placement where the machine has two caches alone.
        assert_eq!(
            tsv.contains("\tshared-two-caches\t"),
            topology().pair(Placement::TwoCaches).is_some(),
            "{tsv}"
        );
        assert!(
            !tsv.contains("\nblake3-servil-st\tshared")
                && !tsv.contains("\tshared-one-cache\tOneMessage\t"),
            "the single-threaded contender, and every call after a gap, run alone: {tsv}"
        );
    }

    /// Rows whose means agree in every pair are one measurement: judged
    /// once, each given its verdict, the first row holding it named.
    #[test]
    fn identical_measurements_are_judged_once() {
        let q = |x: u128| x << 64;
        let slower: Vec<(u128, u128)> = [110, 111, 109, 112]
            .iter()
            .map(|&n| (q(100), q(n)))
            .collect();
        let level: Vec<(u128, u128)> = [100, 101, 99, 100]
            .iter()
            .map(|&n| (q(100), q(n)))
            .collect();
        let (judged, first) = judge_once(&[slower.clone(), level, slower]);
        assert_eq!(first, vec![0, 1, 0]);
        assert_eq!(judged[0], judged[2]);
        assert_eq!(judged[0].verdict, clocks::summary::Verdict::Slower);
        assert_eq!(judged[1].verdict, clocks::summary::Verdict::Level);
    }

    /// The pairs a placement takes on three machines (#116): the i7-12700K
    /// (8 P cores of 2 threads, 4 E cores, one L3: CPUs 0 and 2, and no
    /// two-caches pair), an EPYC 9255 cut to two L3 domains of 6 cores
    /// with SMT (0 and 1 under one, 0 and 6 under two), and one core alone
    /// (no pair at all).
    /// A comparison's pairs pin their measuring thread one CPU a core, the
    /// fast cores alone, alternating the core's parity (its place among
    /// the cores) and turning through the cache domains (bench-hashes #69),
    /// on the tables above; within the CPUs this process may use; and
    /// nowhere where the machine names no cores (macOS).
    #[test]
    fn a_comparisons_pairs_alternate_core_parity_over_the_cache_domains() {
        let epyc = Topology::from_tables(
            (0..24).map(|c| c % 12).collect(),
            (0..24).map(|c| (c % 12) / 6 * 6).collect(),
            vec![0; 24],
            (0..24).collect(),
        );
        let all = |_: usize| true;
        let seq = |t: &Topology, allowed: &dyn Fn(usize) -> bool, n: usize| -> Vec<Option<usize>> {
            (0..n).map(|pair| t.measuring_cpu(pair, allowed)).collect()
        };
        // Even cores in one domain, odd there, then the other domain's.
        assert_eq!(
            seq(&epyc, &all, 14),
            [0, 1, 6, 7, 2, 3, 8, 9, 4, 5, 10, 11, 0, 1].map(Some)
        );
        // Its hardware threads' second CPUs alone: each core by them.
        let siblings = |cpu: usize| cpu >= 12;
        assert_eq!(seq(&epyc, &siblings, 4), [12, 13, 18, 19].map(Some));
        // The i7: its P cores (CPUs 0-15, two a core), never an E core.
        let i7 = Topology::from_tables(
            (0..20)
                .map(|c| if c < 16 { c / 2 * 2 } else { c })
                .collect(),
            vec![0; 20],
            vec![0; 20],
            (0..16).collect(),
        );
        assert_eq!(seq(&i7, &all, 9), [0, 2, 4, 6, 8, 10, 12, 14, 0].map(Some));
        // One core: both parities take it.
        let one_core = Topology::from_tables(vec![0, 0], vec![0, 0], vec![0, 0], vec![0, 1]);
        assert_eq!(seq(&one_core, &all, 2), [Some(0), Some(0)]);
        let mac = Topology::from_tables(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        assert_eq!(seq(&mac, &all, 2), [None, None]);
    }

    #[test]
    fn placements_take_two_cores_never_a_hardware_thread_pair() {
        let i7 = Topology::from_tables(
            (0..20)
                .map(|c| if c < 16 { c / 2 * 2 } else { c })
                .collect(),
            vec![0; 20],
            vec![0; 20],
            (0..16).collect(),
        );
        assert_eq!(i7.nodes(), 1);
        assert_eq!(i7.pair(Placement::OneCache), Some([0, 2]));
        assert_eq!(i7.pair(Placement::TwoCaches), None);
        assert_eq!(i7.describe(), "one cache: CPUs 0 and 2; two caches: none");
        // 24 CPUs: cores 0-11, thread c and c + 12 a core; L3s of cores 0-5 and 6-11.
        let epyc = Topology::from_tables(
            (0..24).map(|c| c % 12).collect(),
            (0..24).map(|c| (c % 12) / 6 * 6).collect(),
            vec![0; 24],
            (0..24).collect(),
        );
        assert_eq!(epyc.pair(Placement::OneCache), Some([0, 1]));
        assert_eq!(epyc.pair(Placement::TwoCaches), Some([0, 6]));
        let one_core = Topology::from_tables(vec![0, 0], vec![0, 0], vec![0, 0], vec![0, 1]);
        assert_eq!(one_core.pair(Placement::OneCache), None);
        // Where the machine offers no pair (one core here; macOS, whose
        // table is empty), the OS places the copies, a layer of its own;
        // where it offers one, that layer is never measured.
        let mac = Topology::from_tables(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for no_pair in [&one_core, &mac] {
            assert_eq!(no_pair.cpus(Placement::Os), Some(None));
            assert_eq!(no_pair.cpus(Placement::OneCache), None);
            assert_eq!(no_pair.cpus(Placement::TwoCaches), None);
        }
        assert_eq!(
            mac.describe(),
            "one cache: none; two caches: none; the OS places the copies"
        );
        for pairs in [&i7, &epyc] {
            assert_eq!(pairs.cpus(Placement::Os), None);
        }
        assert_eq!(i7.cpus(Placement::OneCache), Some(Some([0, 2])));
        // Two sockets of two cores, a memory node and a cache each: the run
        // keeps to the node of its lowest allowed CPU, which has one cache,
        // and the line names the node.
        let tables = || {
            (
                vec![0, 1, 2, 3],
                vec![0, 0, 2, 2],
                vec![0, 0, 1, 1],
                vec![0, 1, 2, 3],
            )
        };
        let (core, cache, node, fast) = tables();
        let xeon = Topology::from_tables(core, cache, node, fast);
        assert_eq!(xeon.nodes(), 2);
        assert_eq!(xeon.pair(Placement::OneCache), Some([0, 1]));
        assert_eq!(xeon.pair(Placement::TwoCaches), None);
        assert_eq!(
            xeon.describe(),
            "one cache: CPUs 0 and 1; two caches: none; the run keeps to memory node 0 of 2"
        );
        assert_eq!(xeon.measuring_cpu(1, |_| true), Some(1));
        // Started on the other socket's CPUs, it keeps to that node.
        let (core, cache, node, fast) = tables();
        let other = Topology::from_tables_allowing(core, cache, node, fast, 2);
        assert_eq!(other.pair(Placement::OneCache), Some([2, 3]));
        assert_eq!(
            other.describe(),
            "one cache: CPUs 2 and 3; two caches: none; the run keeps to memory node 1 of 2"
        );
    }

    /// The idle control on a faked cpuidle tree: every state but POLL and
    /// C1 switched off while the guard lives, every file's value back when
    /// it drops; none where a file is read-only, or no state is there to
    /// switch off.
    #[test]
    fn idle_control_switches_the_deep_states_off_and_back() {
        let root = std::env::temp_dir().join(format!("bench-cpuidle-{}", std::process::id()));
        let make = |cpu: usize, states: &[(&str, &str)]| {
            for (i, (name, disable)) in states.iter().enumerate() {
                let dir = root.join(format!("cpu{cpu}/cpuidle/state{i}"));
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("name"), format!("{name}\n")).unwrap();
                fs::write(dir.join("disable"), format!("{disable}\n")).unwrap();
            }
        };
        // The i7's ladder on two CPUs (no plain C1), C6 already off on cpu1.
        make(0, &[("POLL", "0"), ("C1E", "0"), ("C6", "0"), ("C8", "0")]);
        make(1, &[("POLL", "0"), ("C1E", "0"), ("C6", "1"), ("C8", "0")]);
        fs::create_dir_all(root.join("cpufreq")).unwrap(); // a sibling that is no CPU
        let control = IdleControl::detect(&root).expect("writable states");
        assert_eq!(control.kept(), "POLL alone");
        let read = |cpu: usize, state: usize| {
            fs::read_to_string(root.join(format!("cpu{cpu}/cpuidle/state{state}/disable")))
                .unwrap()
                .trim()
                .to_owned()
        };
        {
            let _guard = control.apply();
            assert_eq!(
                [read(0, 0), read(0, 1), read(0, 2), read(0, 3)],
                ["0", "1", "1", "1"],
                "POLL kept, the rest off"
            );
            assert_eq!([read(1, 1), read(1, 2)], ["1", "1"]);
        }
        assert_eq!(
            [read(0, 0), read(0, 1), read(0, 2), read(0, 3)],
            ["0", "0", "0", "0"],
            "back as found"
        );
        assert_eq!(read(1, 2), "1", "cpu1's C6 was off before, and is again");
        // A machine with a plain C1 keeps it.
        let root2 = root.join("with-c1");
        for (i, name) in ["POLL", "C1", "C6"].iter().enumerate() {
            let dir = root2.join(format!("cpu0/cpuidle/state{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("name"), format!("{name}\n")).unwrap();
            fs::write(dir.join("disable"), "0\n").unwrap();
        }
        let control2 = IdleControl::detect(&root2).expect("writable states");
        assert_eq!(control2.kept(), "POLL and C1");
        {
            let _guard = control2.apply();
            let read2 = |state: usize| {
                fs::read_to_string(root2.join(format!("cpu0/cpuidle/state{state}/disable")))
                    .unwrap()
                    .trim()
                    .to_owned()
            };
            assert_eq!([read2(0), read2(1), read2(2)], ["0", "0", "1"]);
        }
        // A read-only disable file: no control (the bench lacks root). Root
        // writes a read-only file anyway, so under root (Sam's machines,
        // the switch's only user) the file stays writable and detect
        // rightly finds control; the check holds where the mode binds.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = root.join("cpu0/cpuidle/state2/disable");
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
            let mode_binds = fs::OpenOptions::new().write(true).open(&locked).is_err();
            assert_eq!(
                IdleControl::detect(&root).is_none(),
                mode_binds,
                "a file the bench cannot write: no control"
            );
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
        }
        // No cpuidle at all: no control.
        assert!(IdleControl::detect(&root.join("nowhere")).is_none());
        // Only the states the block keeps: nothing to switch off, no control.
        let shallow = root.join("shallow");
        for (i, name) in ["POLL", "C1"].iter().enumerate() {
            let dir = shallow.join(format!("cpu0/cpuidle/state{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("name"), format!("{name}\n")).unwrap();
            fs::write(dir.join("disable"), "0\n").unwrap();
        }
        assert!(
            IdleControl::detect(&shallow).is_none(),
            "POLL and C1 alone: nothing to switch off"
        );
        // The header's line, with the switch and without.
        assert_eq!(
            IdleControl::describe(Some(&control2)),
            "the controlled cells keep POLL and C1 and switch the other states off; run as root"
        );
        assert_eq!(
            IdleControl::describe(Some(&control)),
            "the controlled cells keep POLL alone and switch the other states off; run as root"
        );
        assert_eq!(
            IdleControl::describe(None),
            "none (no cpuidle states the bench can switch off: run as root for the controlled cells)"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// The effective idle states' line: each state's share of the pause's
    /// ticks, and the rest awake or unnamed; a sum past the pause (a
    /// rate read low) is the whole.
    #[test]
    fn effective_idle_states_line_shares_the_pause() {
        assert_eq!(
            describe_effective_idle_states(&["C1", "C6", "C7"], &[5, 95, 0], 100),
            "C1 5%, C6 95%, C7 0%, awake or unnamed 0%"
        );
        assert_eq!(
            describe_effective_idle_states(&["C1", "C6"], &[20, 30], 100),
            "C1 20%, C6 30%, awake or unnamed 50%"
        );
        assert_eq!(
            describe_effective_idle_states(&["C1"], &[120], 100),
            "C1 100%, awake or unnamed 0%"
        );
        // Rounded to the nearest percent: 1 of 200 is 1%, 199 of 200 is 100%.
        assert_eq!(
            describe_effective_idle_states(&["C1"], &[1], 200),
            "C1 1%, awake or unnamed 100%"
        );
    }

    /// The idle-states line from the three kinds of machine (#106): Linux
    /// with a driver (the i7), Linux with none (the EPYC 9255), and a
    /// system without cpuidle (the Mac).
    #[test]
    fn idle_states_line_from_each_kind_of_machine() {
        let i7 = |path: &str| -> Option<String> {
            let f = path.rsplit('/').next().unwrap();
            if path.ends_with("cpuidle/current_driver") {
                return Some("intel_idle\n".into());
            }
            if path.ends_with("cpuidle/current_governor") {
                return Some("menu\n".into());
            }
            let states = [
                ("POLL", "0", "0", "0"),
                ("C1E", "2", "4", "0"),
                ("C6", "220", "600", "1"),
            ];
            let n: usize = path
                .split("state")
                .nth(1)?
                .split('/')
                .next()?
                .parse()
                .ok()?;
            let (name, lat, res, dis) = states.get(n)?;
            Some(
                match f {
                    "name" => name,
                    "latency" => lat,
                    "residency" => res,
                    "disable" => dis,
                    _ => return None,
                }
                .to_string()
                    + "\n",
            )
        };
        assert_eq!(
            describe_idle_states(&i7),
            "driver intel_idle, governor menu; POLL latency 0 μs residency 0 μs, C1E latency 2 μs residency 4 μs, C6 latency 220 μs residency 600 μs disabled"
        );
        let epyc = |path: &str| -> Option<String> {
            path.ends_with("current_driver")
                .then(|| "none\n".to_owned())
        };
        assert_eq!(
            describe_idle_states(&epyc),
            "none listed (no cpuidle driver; the kernel's default idle)"
        );
        let mac = |_: &str| -> Option<String> { None };
        assert_eq!(describe_idle_states(&mac), "not reported by this OS");
    }

    /// The calibration cache gives back a file's sizes for its very
    /// context, and nothing for another; each context names its own file.
    #[test]
    fn cached_sizes_serve_only_their_context() {
        let roster = Roster::new(
            vec![Algorithm::Sha256],
            true,
            Some(vec![point("64 B", UseCase::OneMessage)]),
            Some(2),
            &TO_MEASURE_SPEED,
            None,
        );
        let context = vec![
            ("machine".to_owned(), "this one".to_owned()),
            ("power".to_owned(), "mains power".to_owned()),
        ];
        let mut other = context.clone();
        other[1].1 = "battery power".to_owned();
        assert_ne!(sizes_cache_path(&context), sizes_cache_path(&other));
        let path = std::env::temp_dir().join(format!(
            "bench-hashes-cache-test-{}.tsv",
            std::process::id()
        ));
        let mut iterations = vec![vec![0; POINT_COUNT]];
        iterations[0][point("64 B", UseCase::OneMessage)] = 7;
        Sizes::write(&path, &context, &roster, &iterations);
        let Some((Sizes::From(given), _)) = cached_sizes(&path, &context) else {
            panic!("its own context's sizes")
        };
        assert_eq!(
            given.get(&("sha256".to_owned(), point("64 B", UseCase::OneMessage))),
            Some(&7)
        );
        assert!(
            cached_sizes(&path, &other).is_none(),
            "another context's file serves nothing"
        );
        fs::remove_file(&path).unwrap();
    }

    /// An owned cell measured as its lent twin takes the twin's sample size
    /// (twins_take_their_sizes), which the sizes file then holds: servil st's
    /// continuous 4 KiB beside its lent 4 KiB; a cell with no twin in the run
    /// (servil mt's stream; servil st's continuous 64 B, its lent cell not
    /// measured) keeps its own.
    #[test]
    fn owned_cells_measured_as_twins_take_the_twins_sizes() {
        let mut points = vec![
            point("4 KiB", UseCase::ContinuousMessages),
            point("4 KiB", UseCase::LentMessages),
            point("64 B", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::LentMessages),
        ];
        points.sort_unstable();
        let roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt],
            true,
            Some(points),
            Some(2),
            &TO_MEASURE_SPEED,
            None,
        );
        let (owned, lent, small, long_owned, long_lent) = (
            point("4 KiB", UseCase::ContinuousMessages),
            point("4 KiB", UseCase::LentMessages),
            point("64 B", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::LentMessages),
        );
        let mut sizes = vec![vec![1usize; POINT_COUNT]; 2];
        for (a, row) in sizes.iter_mut().enumerate() {
            row[owned] = 1;
            row[lent] = 1000 + a;
            row[small] = 77;
            row[long_owned] = 5;
            row[long_lent] = 2000 + a;
        }
        twins_take_their_sizes(&roster, &mut sizes);
        assert_eq!(
            sizes[0][owned], 1000,
            "servil st's owned 4 KiB is its lent twin: the twin's size"
        );
        assert_eq!(
            sizes[1][owned], 1,
            "servil mt's Pipeline owned cell keeps its independently calibrated size"
        );
        assert_eq!(
            (sizes[0][long_owned], sizes[1][long_owned]),
            (5, 5),
            "above 64 KiB an owned message is fed in pieces, measured on its own: its own size"
        );
        assert_eq!(sizes[0][small], 77, "no twin in the run: its own size");
        let path = std::env::temp_dir().join(format!("twin-sizes-{}.tsv", std::process::id()));
        Sizes::write(&path, &[], &roster, &sizes);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(
            text.lines()
                .any(|l| l == "blake3-servil-st\tcontinuous 4 KiB\t1000"),
            "the sizes file holds the twin's size:\n{text}"
        );
    }

    /// An owned cell whose calls are its lent twin's (owned_runs_lent) is
    /// measured once, as the twin: its samples are the twin's; a message
    /// above 64 KiB, whose owned calls differ (fed in pieces), is measured
    /// on its own.
    #[test]
    fn owned_cells_with_lent_calls_take_the_lent_samples() {
        blake3_servil::initialize();
        let mut points = vec![
            point("4 KiB", UseCase::ContinuousMessages),
            point("4 KiB", UseCase::LentMessages),
            point("1 MiB", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::LentMessages),
        ];
        points.sort_unstable();
        let mut roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt],
            true,
            Some(points),
            Some(2),
            &TO_MEASURE_SPEED,
            None,
        );
        blake3_servil::initialize_multithreaded(None);
        roster.train = Train {
            warm_ns: 1_000_000,
            samples: 2,
        };
        let (_, samples, _, _) = measure_all(&roster, &Sizes::Calibrate);
        let (owned, lent) = (
            point("4 KiB", UseCase::ContinuousMessages),
            point("4 KiB", UseCase::LentMessages),
        );
        let ns = |v: &Vec<Measured>| v.iter().map(|m| (m.ns, m.units)).collect::<Vec<_>>();
        assert_eq!(
            ns(&samples.solo[0][owned]),
            ns(&samples.solo[0][lent]),
            "servil st: the owned cell is the lent cell"
        );
        assert_ne!(
            ns(&samples.solo[1][owned]),
            ns(&samples.solo[1][lent]),
            "servil mt's Pipeline and synchronous calls are measured independently"
        );
        let (long_owned, long_lent) = (
            point("1 MiB", UseCase::ContinuousMessages),
            point("1 MiB", UseCase::LentMessages),
        );
        for contender in 0..2 {
            assert_ne!(
                ns(&samples.solo[contender][long_owned]),
                ns(&samples.solo[contender][long_lent]),
                "above 64 KiB the owned message is measured on its own"
            );
        }
    }

    /// Every shared sample is taken under contention (#105): over many
    /// duo jobs of short calls, where one copy is often a call or more
    /// ahead, each copy's last sample began before the other's work
    /// ended. Control: with the finishing copy's tail loop removed from
    /// Duo::worker, this failed 10 of 10 runs (November 2).
    #[test]
    fn shared_samples_are_all_contended() {
        blake3_servil::initialize_multithreaded(None);
        let duo = Duo::new();
        // The first placement this machine measures: a pair, or the OS's.
        let cpus = Placement::ALL
            .into_iter()
            .find_map(|p| topology().cpus(p))
            .expect("some placement is measured");
        let point = POINTS[point("64 B", UseCase::ContinuousMessages)];
        let (input, other) = (make_input_seeded(64, 0), make_input_seeded(64, 1));
        let train = Train {
            warm_ns: 100_000,
            samples: 200,
        };
        for _ in 0..30 {
            let [first, second] = duo.run(
                Algorithm::Blake3ServilMt,
                &input,
                &other,
                point,
                1,
                train,
                cpus,
            );
            assert_eq!(first.samples.len(), 200);
            assert!(
                both_contended(&first, &second),
                "copy 0's last sample began at {}, copy 1's at {}; work ended at {} and {}",
                first.samples.last().unwrap().started_ns,
                second.samples.last().unwrap().started_ns,
                first.worked_until_ns,
                second.worked_until_ns
            );
        }
    }

    /// A machine that offers no pair (a Mac's empty table, set here on any
    /// machine) measures the shared cells of its multithreaded contenders
    /// in the OS's layer alone: servil mt's own stream, and official mt's
    /// owned stream as its lent twin. 0.20.2 stopped twice on a Mac here
    /// (runner jobs 1847 and 1848): the second input was sized for the
    /// one-cache layer, and the lent twin's samples copied two layers.
    #[test]
    fn a_machine_with_no_pair_measures_the_os_layer() {
        set_topology_for_tests(Topology::from_tables(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ));
        blake3_servil::initialize_multithreaded(None);
        let algorithms = vec![Algorithm::Blake3ServilMt, Algorithm::Blake3Rayon];
        let mut points = vec![
            point("64 KiB", UseCase::ContinuousMessages),
            point("64 KiB", UseCase::LentMessages),
        ];
        points.sort_unstable();
        let mut roster = Roster::new(
            algorithms,
            true,
            Some(points),
            Some(2),
            &TO_MEASURE_SPEED,
            None,
        );
        roster.train = Train {
            warm_ns: 1_000_000,
            samples: 2,
        };
        let (results, samples, _, _) = measure_all(&roster, &Sizes::Calibrate);
        for a in 0..roster.len() {
            for p in [
                point("64 KiB", UseCase::ContinuousMessages),
                point("64 KiB", UseCase::LentMessages),
            ] {
                assert!(results[a][p].as_ref().unwrap().shared[Placement::Os.index()].is_some());
                assert_eq!(
                    samples.shared[Placement::Os.index()][a][p].len(),
                    2 * 2 * 2,
                    "two copies' trains of two, two rounds"
                );
                for pinned in [Placement::OneCache, Placement::TwoCaches] {
                    assert!(samples.shared[pinned.index()][a][p].is_empty());
                }
            }
        }
    }

    /// The controlled cells are measured where the bench holds the cpuidle
    /// switch (a faked tree here): a run without it leaves them out, and
    /// stops when --points names one; a run with it measures them with the
    /// deep states off during their rounds and every file back after.
    #[test]
    fn controlled_cells_need_the_cpuidle_switch() {
        let root = std::env::temp_dir().join(format!("bench-cpuidle-run-{}", std::process::id()));
        for (i, name) in ["POLL", "C1E", "C6"].iter().enumerate() {
            let dir = root.join(format!("cpu0/cpuidle/state{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("name"), format!("{name}\n")).unwrap();
            // No newline: the guard's restore writes one, so the file's
            // bytes say whether the switch was thrown and put back.
            fs::write(dir.join("disable"), "0").unwrap();
        }
        let read = |state: usize| {
            fs::read_to_string(root.join(format!("cpu0/cpuidle/state{state}/disable"))).unwrap()
        };
        let plain = point("64 B", UseCase::OneMessage);
        let controlled = point("64 B", UseCase::ControlledIdleOneMessage);

        let without = Roster::new(
            vec![Algorithm::Sha256],
            false,
            None,
            Some(1),
            &TO_MEASURE_SPEED,
            None,
        );
        assert!(without.measures(plain));
        assert!(
            !without.measures(controlled),
            "no switch: no controlled cells"
        );
        let named = std::panic::catch_unwind(|| {
            Roster::new(
                vec![Algorithm::Sha256],
                true,
                Some(vec![controlled]),
                Some(1),
                &TO_MEASURE_SPEED,
                None,
            )
        });
        assert!(
            named.is_err(),
            "a controlled point named without the switch stops the run"
        );

        let control = IdleControl::detect(&root).expect("a writable tree");
        let mut roster = Roster::new(
            vec![Algorithm::Sha256],
            true,
            Some(vec![plain, controlled]),
            Some(1),
            &TO_MEASURE_SPEED,
            Some(control),
        );
        roster.train = Train {
            warm_ns: 1_000_000,
            samples: 2,
        };
        assert!(roster.measures(controlled));
        let (results, samples, _, _) = measure_all(&roster, &Sizes::Calibrate);
        assert!(results[0][controlled].is_some());
        assert_eq!(
            samples.solo[0][controlled].len(),
            1,
            "one sample in its one round"
        );
        assert_eq!(
            [read(0), read(1), read(2)],
            ["0", "0\n", "0\n"],
            "POLL stayed untouched; the deep states were switched off and put back"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// A failed mid-apply rolls back every file already changed, and a failed
    /// restore still attempts every other changed file and surfaces the error.
    #[test]
    fn idle_control_rolls_back_partial_apply_and_reports_failed_restore() {
        let root = std::env::temp_dir().join(format!("bench-cpuidle-err-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let make = |states: &[(&str, &str)]| {
            for (i, (name, disable)) in states.iter().enumerate() {
                let dir = root.join(format!("cpu0/cpuidle/state{i}"));
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("name"), format!("{name}\n")).unwrap();
                fs::write(dir.join("disable"), format!("{disable}\n")).unwrap();
            }
        };
        make(&[("POLL", "0"), ("C1E", "0"), ("C6", "0"), ("C8", "1")]);
        let state = |i: usize| root.join(format!("cpu0/cpuidle/state{i}/disable"));
        let read = |i: usize| fs::read_to_string(state(i)).unwrap().trim().to_owned();

        let control = IdleControl::detect(&root).expect("writable states");

        // Sabotage state2/disable into a directory so write fails even as root:
        // state1 (changed before state2) must be rolled back to "0".
        fs::remove_file(state(2)).unwrap();
        fs::create_dir(state(2)).unwrap();
        let err = control
            .try_apply()
            .err()
            .expect("partial apply must report failure");
        assert!(
            err.replace('\\', "/").contains("state2/disable"),
            "error names failed file: {err}"
        );
        assert_eq!(read(1), "0", "state1 rolled back after state2 failed");
        assert_eq!(read(3), "1", "already-disabled state3 stayed untouched");

        // Restore state2 as a normal file, apply cleanly, then sabotage state1
        // before restore(): restore must surface state1's error AND still put
        // state2 back to "0".
        fs::remove_dir(state(2)).unwrap();
        fs::write(state(2), "0\n").unwrap();
        let guard = control.try_apply().expect("clean apply");
        assert_eq!([read(0), read(1), read(2), read(3)], ["0", "1", "1", "1"]);
        fs::remove_file(state(1)).unwrap();
        fs::create_dir(state(1)).unwrap();
        let err = guard.restore().expect_err("failed restore must be visible");
        assert!(
            err.replace('\\', "/").contains("state1/disable"),
            "error names failed restore: {err}"
        );
        assert_eq!(
            read(2),
            "0",
            "other changed states are still restored after one failure"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// Running without any selected controlled point never touches cpuidle
    /// sysfs files even when `IdleControl` is present.
    #[test]
    fn unselected_controlled_phase_never_touches_cpuidle_states() {
        let root = std::env::temp_dir().join(format!("bench-cpuidle-skip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (i, name) in ["POLL", "C1E", "C6"].iter().enumerate() {
            let dir = root.join(format!("cpu0/cpuidle/state{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("name"), format!("{name}\n")).unwrap();
            fs::write(dir.join("disable"), "0\n").unwrap();
        }
        let control = IdleControl::detect(&root).expect("a writable tree");
        // Sabotage state1/disable after detect: any attempt to write it panics.
        let s1 = root.join("cpu0/cpuidle/state1/disable");
        fs::remove_file(&s1).unwrap();
        fs::create_dir(&s1).unwrap();

        let plain = POINTS
            .iter()
            .position(|p| p.use_case == UseCase::OneMessage && p.label == "64 B")
            .unwrap();
        let mut roster = Roster::new(
            vec![Algorithm::Sha256],
            true,
            Some(vec![plain]),
            Some(1),
            &TO_MEASURE_SPEED,
            Some(control),
        );
        roster.train = Train {
            warm_ns: 1_000_000,
            samples: 1,
        };
        let (results, _, _, _) = measure_all(&roster, &Sizes::Calibrate);
        assert!(results[0][plain].is_some());
        assert_eq!(
            fs::read_to_string(root.join("cpu0/cpuidle/state2/disable")).unwrap(),
            "0\n"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// A nonstop cell's visit is a train (Train): its warm-up, then its
    /// samples back to back, solo and in the two shared copies; a call
    /// after a gap stays one sample a visit.
    #[test]
    fn nonstop_visits_take_trains() {
        blake3_servil::initialize_multithreaded(None);
        let mut roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt],
            true,
            Some({
                let mut points = vec![
                    point("64 KiB", UseCase::ContinuousMessages),
                    point("64 B", UseCase::OneMessage),
                ];
                points.sort_unstable();
                points
            }),
            Some(2),
            &TO_MEASURE_SPEED,
            None,
        );
        roster.train = Train {
            warm_ns: 2_000_000,
            samples: 3,
        };
        let (_, samples, _, _) = measure_all(&roster, &Sizes::Calibrate);
        let nonstop = point("64 KiB", UseCase::ContinuousMessages);
        let gap = point("64 B", UseCase::OneMessage);
        for a in 0..roster.len() {
            // Two rounds, a visit each: two trains of three.
            assert_eq!(samples.solo[a][nonstop].len(), 2 * 3);
            // Two copies' trains for the multithreaded contender, none for
            // the single-threaded one.
            let copies = if roster.algorithms[a].multithreaded() {
                2
            } else {
                0
            };
            for pl in Placement::ALL {
                let has = topology().cpus(pl).is_some();
                assert_eq!(
                    samples.shared[pl.index()][a][nonstop].len(),
                    if has { copies * 2 * 3 } else { 0 }
                );
            }
            assert_eq!(samples.solo[a][gap].len(), 2);
            // Within a train, each sample starts after the one before.
            let starts = &samples.solo_started_ns[a][nonstop];
            assert!(
                starts[..3].windows(2).all(|w| w[0] <= w[1])
                    && starts[3..].windows(2).all(|w| w[0] <= w[1])
            );
        }
    }

    /// The samples file reads back into the figures the report prints:
    /// every cell (read_samples, as `compare` reads it).
    #[test]
    fn samples_file_reads_back_into_the_reports_figures() {
        blake3_servil::initialize();
        let roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Sha256Ring],
            true,
            Some(vec![
                point("64 B", UseCase::OneMessage),
                point("64 B", UseCase::LentMessages),
                point("16", UseCase::LentBatches),
                point("saturated", UseCase::ReceivingMessage),
            ]),
            Some(20),
            &TO_CHECK_FOR_REGRESSIONS,
            None,
        );
        // Contender 0's one-message cell has one slow outlier among 20
        // samples of 1000 ns a unit, which the mean counts in full
        // (independently fixed: (19 * 1000 + 1_000_000) / 20 = 50,950).
        // Contender 1's lent cells have a slower mode: 3 rounds in 10 twice
        // as slow.
        let (_, samples) = run(&roster, 20, |a, p, r| {
            if a == 0 && POINTS[p].use_case == UseCase::OneMessage {
                if r == 19 {
                    1_000_000
                } else {
                    1000
                }
            } else if a == 1 && POINTS[p].use_case != UseCase::OneMessage && r % 10 < 3 {
                20_000 + r as u64
            } else {
                10_000 + 7 * r as u64
            }
        });
        let tsv = generate_samples_tsv(&roster, &samples, &machine_metadata(), "test");
        let path =
            std::env::temp_dir().join(format!("bench-hashes-readback-{}.tsv", std::process::id()));
        fs::write(&path, &tsv).unwrap();
        let read = read_samples(path.to_str().unwrap());
        assert!(
            read.headers
                .iter()
                .any(|(key, value)| key == "receive trace" && *value == receive::description()),
            "the samples retain their actual arrival trace"
        );
        fs::remove_file(&path).unwrap();
        let figures = |cell: &[Measured]| Mean::of(cell).format_ns(1);
        let mut checked = 0;
        for (a, algorithm) in roster.algorithms.iter().enumerate() {
            for &p in &roster.points {
                let layers =
                    std::iter::once(("solo", &samples.solo[a][p], &samples.solo_cpu[a][p])).chain(
                        Placement::ALL.map(|pl| {
                            (
                                Scenario::Shared(pl).key(),
                                &samples.shared[pl.index()][a][p],
                                &samples.shared_cpu[pl.index()][a][p],
                            )
                        }),
                    );
                for (scenario, cell, cell_cpus) in layers {
                    if cell.is_empty() {
                        continue;
                    }
                    let key = format!(
                        "{}|{scenario}|{:?}|{}",
                        algorithm.key(),
                        POINTS[p].use_case,
                        POINTS[p].label
                    );
                    let (_, back) = read
                        .cells
                        .iter()
                        .find(|(k, _)| *k == key)
                        .unwrap_or_else(|| panic!("{key} read back"));
                    assert_eq!(figures(back), figures(cell), "{key}");
                    if a == 0 && POINTS[p].use_case == UseCase::OneMessage {
                        assert_eq!(
                            figures(back),
                            "50950.000",
                            "{key}'s independent anchor: every sample counted"
                        );
                    }
                    // CPU time: each solo sample's, none for shared ones.
                    let cpu = read
                        .cpu
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, ns)| ns.clone());
                    let wanted = (scenario == "solo").then(|| {
                        samples.solo_cpu_ns[a][p]
                            .iter()
                            .map(|ns| ns.unwrap())
                            .collect::<Vec<u64>>()
                    });
                    assert_eq!(cpu, wanted, "{key}'s CPU time");
                    // Energy alike.
                    let energy = read
                        .energy
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, nj)| nj.clone());
                    let wanted = (scenario == "solo").then(|| {
                        samples.solo_energy_nj[a][p]
                            .iter()
                            .map(|nj| nj.unwrap())
                            .collect::<Vec<u64>>()
                    });
                    assert_eq!(energy, wanted, "{key}'s energy");
                    // Core counts alike (the helper gives solo samples counts, shared none).
                    let cores = read
                        .cores
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, c)| c.clone());
                    let wanted = (scenario == "solo").then(|| {
                        samples.solo_counts[a][p]
                            .iter()
                            .map(|c| {
                                let c = c.unwrap();
                                [
                                    c.p.time_ns,
                                    c.p.cycles,
                                    c.p.instructions,
                                    c.p.cache_references,
                                    c.p.cache_misses,
                                    c.e.time_ns,
                                    c.e.cycles,
                                    c.e.instructions,
                                    c.e.cache_references,
                                    c.e.cache_misses,
                                ]
                            })
                            .collect::<Vec<[u64; LEVEL_FIELDS * 2]>>()
                    });
                    assert_eq!(cores, wanted, "{key}'s core counts");
                    // The CPU each sample ended on, solo and shared alike.
                    let cpus = read
                        .cpus
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, c)| c.clone());
                    let wanted: Vec<u32> = cell_cpus.iter().map(|c| c.unwrap()).collect();
                    assert_eq!(cpus, Some(wanted), "{key}'s CPUs");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, read.cells.len(), "every cell read back, none more");
    }

    #[test]
    fn continuous_lent_messages_match_blake3_hash_and_lifecycle_probe() {
        blake3_servil::initialize_multithreaded(None);
        for &point in &POINTS[UseCase::ContinuousLentMessages.points()] {
            let input = make_input(point.bytes);
            let (buf, at) = block_copy(&input);
            let blocks = &buf[at..][..point.bytes.next_multiple_of(BLOCK_LEN)];
            let want = *blake3::hash(&input).as_bytes();
            let count = if point.bytes <= 4096 { 1030 } else { 4 };
            for algorithm in Algorithm::ALL {
                if !algorithm.takes_part(UseCase::ContinuousLentMessages) {
                    continue;
                }
                let mut got = Vec::new();
                hash_batch(algorithm, blocks, point, count, |d| {
                    got.push(<[u8; 32]>::try_from(d).unwrap())
                });
                assert_eq!(got.len(), count);
                assert!(
                    got.iter().all(|d| *d == want),
                    "{} ContinuousLentMessages {}",
                    algorithm.key(),
                    point.label
                );
            }
        }
        pipeline::cold_lifecycle_probe();
    }

    #[test]
    fn continuous_keyed_messages_match_blake3_keyed_hash() {
        blake3_servil::initialize_multithreaded(None);
        for &point in &POINTS[UseCase::ContinuousKeyedMessages.points()] {
            let input = make_input(point.bytes);
            let (buf, at) = block_copy(&input);
            let blocks = &buf[at..][..point.bytes.next_multiple_of(BLOCK_LEN)];
            let want: Vec<[u8; 32]> = (0..4)
                .map(|i| *blake3::keyed_hash(&PER_MESSAGE_KEYS[i & 1], &input).as_bytes())
                .collect();
            for algorithm in Algorithm::ALL {
                if !algorithm.takes_part(UseCase::ContinuousKeyedMessages) {
                    continue;
                }
                let mut got = Vec::new();
                hash_batch(algorithm, blocks, point, 4, |d| {
                    got.push(<[u8; 32]>::try_from(d).unwrap())
                });
                assert_eq!(
                    got,
                    want,
                    "{} ContinuousKeyedMessages {}",
                    algorithm.key(),
                    point.label
                );
            }
        }
    }

    #[test]
    fn continuous_keyed_calibration_sizes_complete_key_pairs() {
        blake3_servil::initialize();
        assert_eq!(
            round_calibrated_iterations(UseCase::ContinuousKeyedMessages, 1),
            2
        );
        assert_eq!(
            round_calibrated_iterations(UseCase::ContinuousKeyedMessages, 3),
            4
        );
        assert_eq!(
            round_calibrated_iterations(UseCase::ContinuousKeyedMessages, 4),
            4
        );
        assert_eq!(
            round_calibrated_iterations(UseCase::ContinuousMessages, 3),
            3
        );
        // Back-to-back calibrated batches preserve alternation across the boundary.
        let input = make_input(64);
        let (buf, at) = block_copy(&input);
        let blocks = &buf[at..][..BLOCK_LEN];
        let point = POINTS[UseCase::ContinuousKeyedMessages.points()][0];
        let batch_size = round_calibrated_iterations(point.use_case, 3);
        let mut combined = Vec::new();
        for _ in 0..2 {
            hash_batch(Algorithm::Blake3ServilSt, blocks, point, batch_size, |d| {
                combined.push(<[u8; 32]>::try_from(d).unwrap())
            });
        }
        assert_eq!(combined.len(), 8);
        for (i, got) in combined.iter().enumerate() {
            assert_eq!(
                got,
                blake3::keyed_hash(&PER_MESSAGE_KEYS[i & 1], &input).as_bytes(),
                "message {i}"
            );
        }
    }

    #[test]
    fn servil_blocks_accepts_empty_and_aligned_whole_blocks() {
        assert!(servil_blocks(&[]).is_empty());
        let (buf, at) = block_copy(&make_input(100));
        let padded = &buf[at..][..2 * BLOCK_LEN];
        assert_eq!(servil_blocks(padded).len(), 2);
    }

    #[test]
    #[should_panic(expected = "an input in blocks starts at a 64-byte boundary")]
    fn servil_blocks_rejects_unaligned_slice() {
        let (buf, at) = block_copy(&make_input(2 * BLOCK_LEN));
        let _ = servil_blocks(&buf[at + 1..][..BLOCK_LEN]);
    }

    #[test]
    #[should_panic(expected = "whole 64-byte blocks")]
    fn servil_blocks_rejects_partial_block_length() {
        let (buf, at) = block_copy(&make_input(2 * BLOCK_LEN));
        let _ = servil_blocks(&buf[at..][..BLOCK_LEN + 1]);
    }

    #[test]
    fn use_case_axes_are_contiguous_and_cover_every_point() {
        assert_eq!(UseCase::OneMessage.points(), 0..INPUT_COUNT);
        assert_eq!(
            UseCase::ManyMessages.points(),
            INPUT_COUNT..INPUT_COUNT + BATCH_COUNT
        );
        assert_eq!(
            UseCase::ManyLongMessages.points(),
            INPUT_COUNT + BATCH_COUNT..INPUT_COUNT + BATCH_COUNT + LONG_BATCH_COUNT
        );
        let idle = INPUT_COUNT + BATCH_COUNT + LONG_BATCH_COUNT;
        let brief = idle + INPUT_COUNT + BATCH_COUNT;
        let controlled = brief + INPUT_COUNT + BATCH_COUNT;
        for (use_case, offset) in [
            (UseCase::IdleOneMessage, idle),
            (UseCase::IdleManyMessages, idle),
            (UseCase::BriefIdleOneMessage, brief),
            (UseCase::BriefIdleManyMessages, brief),
            (UseCase::ControlledIdleOneMessage, controlled),
            (UseCase::ControlledIdleManyMessages, controlled),
        ] {
            let (twin, mine) = (use_case.call().points(), use_case.points());
            assert_eq!(
                mine,
                // The idle axes follow the axes after other work and the
                // long batches, which have no idle twin; the brief ones
                // follow the idle ones.
                twin.start + offset..twin.end + offset,
                "each idle axis follows its twin's pattern"
            );
            for (a, b) in POINTS[twin].iter().zip(&POINTS[mine]) {
                assert_eq!(
                    (a.label, a.bytes, a.messages),
                    (b.label, b.bytes, b.messages),
                    "an idle axis repeats its twin's points"
                );
            }
        }
        let continuous = controlled + INPUT_COUNT + BATCH_COUNT;
        assert_eq!(
            UseCase::ContinuousMessages.points(),
            continuous..continuous + CONTINUOUS_MESSAGE_COUNT
        );
        assert_eq!(
            UseCase::ContinuousBatches.points(),
            continuous + CONTINUOUS_MESSAGE_COUNT
                ..continuous + CONTINUOUS_MESSAGE_COUNT + CONTINUOUS_BATCH_COUNT
        );
        let lent = continuous + CONTINUOUS_MESSAGE_COUNT + CONTINUOUS_BATCH_COUNT;
        assert_eq!(
            UseCase::LentMessages.points(),
            lent..lent + CONTINUOUS_MESSAGE_COUNT
        );
        let interleaved = lent + CONTINUOUS_MESSAGE_COUNT;
        assert_eq!(
            UseCase::Interleaved.points(),
            interleaved..interleaved + INTERLEAVED_COUNT
        );
        let collection = interleaved + INTERLEAVED_COUNT;
        assert_eq!(
            UseCase::Collection.points(),
            collection..collection + COLLECTION_COUNT
        );
        let lent_batches = collection + COLLECTION_COUNT;
        assert_eq!(
            UseCase::LentBatches.points(),
            lent_batches..lent_batches + CONTINUOUS_BATCH_COUNT
        );
        let continuous_collection = lent_batches + CONTINUOUS_BATCH_COUNT;
        assert_eq!(
            UseCase::ContinuousCollection.points(),
            continuous_collection..continuous_collection + COLLECTION_COUNT
        );
        let merkle = continuous_collection + COLLECTION_COUNT;
        assert_eq!(UseCase::MerkleTree.points(), merkle..merkle + MERKLE_COUNT);
        let turn = merkle + MERKLE_COUNT;
        assert_eq!(UseCase::InterleavedTurn.points(), turn..turn + TURN_COUNT);
        assert_eq!(
            UseCase::IdleInterleavedTurn.points(),
            turn + TURN_COUNT..turn + 2 * TURN_COUNT
        );
        assert_eq!(
            UseCase::BriefIdleInterleavedTurn.points(),
            turn + 2 * TURN_COUNT..turn + 3 * TURN_COUNT
        );
        assert_eq!(
            UseCase::ControlledIdleInterleavedTurn.points(),
            turn + 3 * TURN_COUNT..turn + 4 * TURN_COUNT
        );
        for (k, point) in POINTS[UseCase::ContinuousCollection.points()]
            .iter()
            .enumerate()
        {
            assert_eq!(
                (point.label, point.bytes),
                (
                    POINTS[UseCase::Collection.points()][k].label,
                    POINTS[UseCase::Collection.points()][k].bytes
                ),
                "the pipelined collections are the collections"
            );
        }
        for (k, point) in POINTS[UseCase::Collection.points()].iter().enumerate() {
            assert_eq!(
                (point.label, point.messages),
                (COLLECTIONS[k].0, 2048),
                "each collection is 2048 items"
            );
        }
        assert_eq!(
            UseCase::ReceivingMessage.points(),
            turn + 4 * TURN_COUNT..turn + 4 * TURN_COUNT + 3
        );
        let covered: Vec<_> = UseCase::ALL.into_iter().flat_map(UseCase::points).collect();
        assert_eq!(covered, (0..POINT_COUNT).collect::<Vec<_>>());
        for (owned, lent) in POINTS[UseCase::ContinuousMessages.points()]
            .iter()
            .zip(&POINTS[UseCase::LentMessages.points()])
        {
            assert_eq!((owned.label, owned.bytes), (lent.label, lent.bytes));
        }
        let many = POINTS[UseCase::Interleaved.points()][0];
        assert!(
            many.bytes == INTERLEAVED.chunk && many.label == "256" && INTERLEAVED.open == 256,
            "many messages at once: 256 messages open, a unit of INTERLEAVED.chunk bytes"
        );
        assert_eq!(
            POINTS[UseCase::ContinuousMessages.points()]
                .iter()
                .map(|p| p.bytes)
                .collect::<Vec<_>>(),
            [32, 64, 100, 128, 256, 512, 1024, 1500, 3839]
                .into_iter()
                .chain((3..11).map(|k| 64 << (2 * k)))
                .collect::<Vec<_>>(),
            "the continuous messages: 32 B, 64 B, 100 B, every member kernel's length to 1 KiB, 1500 B and 3839 B partial chunks, then factors of four"
        );
        for (k, point) in POINTS[UseCase::ContinuousBatches.points()]
            .iter()
            .enumerate()
        {
            assert_eq!(
                point.messages,
                16 << (2 * k),
                "the continuous batches go up by factors of four from 16"
            );
        }
        for use_case in [UseCase::ManyMessages, UseCase::ContinuousBatches] {
            assert!(POINTS[use_case.points()]
                .iter()
                .all(|p| p.bytes == p.messages * MESSAGE_LEN));
        }
    }

    #[test]
    fn batch_observes_every_digest_and_matches_empty_vectors() {
        for (algorithm, expected) in [
            (
                Algorithm::Blake3,
                "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            ),
            (
                Algorithm::Sha256,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                Algorithm::Sha1Dc,
                "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            ),
            (
                Algorithm::Sha3_256,
                "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a",
            ),
            (
                Algorithm::Sha256Vg,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                Algorithm::Sha3_256Vg,
                "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a",
            ),
            (
                Algorithm::Blake3CommonwareSt,
                "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            ),
            (
                Algorithm::Blake3CommonwareMt,
                "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            ),
            (
                Algorithm::Sha256Commonware,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                Algorithm::Sha3_256Commonware,
                "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a",
            ),
        ] {
            let mut calls = 0;
            hash_batch(algorithm, &[], Point::one("", 0), 3, |digest| {
                let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(hex, expected);
                calls += 1;
            });
            assert_eq!(calls, 3);
        }
    }

    #[test]
    fn commonware_contenders_match_reference_across_one_shot_batches_and_collections() {
        let (b64_buf, b64_at) = block_copy(&make_input(32 * 64));
        let batch64_input = &b64_buf[b64_at..];
        let p_b64 = Point::many("32", 32);
        let p_b4k = *POINTS
            .iter()
            .find(|p| p.use_case == UseCase::ManyLongMessages)
            .expect("ManyLongMessages point exists");
        let (b4k_buf, b4k_at) = block_copy(&make_input(p_b4k.bytes));
        let batch4k_input = &b4k_buf[b4k_at..];
        let p_col = *POINTS
            .iter()
            .find(|p| p.use_case == UseCase::Collection)
            .expect("Collection point exists");
        let (col_buf, col_at) = block_copy(&make_input(input_len(p_col)));
        let col_input = &col_buf[col_at..];

        let collect = |alg: Algorithm, input: &[u8], pt: Point| -> Vec<u8> {
            let mut out = Vec::new();
            hash_batch(alg, input, pt, 1, |d| out.extend_from_slice(d));
            out
        };

        for (cw, reference) in [
            (Algorithm::Blake3CommonwareSt, Algorithm::Blake3),
            (Algorithm::Blake3CommonwareMt, Algorithm::Blake3),
            (Algorithm::Sha256Commonware, Algorithm::Sha256),
            (Algorithm::Sha3_256Commonware, Algorithm::Sha3_256),
        ] {
            for len in [0usize, 32, 64, 1024, 4096, 65_536] {
                let (buf, at) = block_copy(&make_input(len));
                let input = &buf[at..];
                let pt = Point::one("", len);
                assert_eq!(
                    collect(cw, input, pt),
                    collect(reference, input, pt),
                    "{} one-shot {len} B",
                    cw.key()
                );
            }
            assert_eq!(
                collect(cw, &batch64_input, p_b64),
                collect(reference, &batch64_input, p_b64),
                "{} ManyMessages 32x64 B",
                cw.key()
            );
            assert_eq!(
                collect(cw, &batch4k_input, p_b4k),
                collect(reference, &batch4k_input, p_b4k),
                "{} ManyLongMessages 12x4096 B",
                cw.key()
            );
            assert_eq!(
                collect(cw, &col_input, p_col),
                collect(reference, &col_input, p_col),
                "{} Collection",
                cw.key()
            );
        }
    }

    /// Every contender taking part hands `consume` a digest for every
    /// message or batch on the continuous axes, BLAKE3-Servil's queues
    /// included (one buffer per message, pieces, and batches), with fewer,
    /// as many, and more messages or batches than it keeps in flight. What
    /// the digests are is the contenders' tests' business (AGENTS.md,
    /// "Correctness tests").
    /// Every input in blocks (UseCase::in_blocks), batch or message,
    /// reaches a contender at a 64-byte boundary, from a source 16 bytes
    /// into a line as glibc places one: the kept buffers of the after-gap,
    /// continuous, lent and Merkle cells realign it, and the door
    /// (assert_blocks_aligned) would stop the run otherwise.
    #[test]
    fn every_batch_reaches_the_contenders_on_a_64_byte_boundary() {
        blake3_servil::initialize_multithreaded(None);
        let room = make_input(64 * 256 + 128);
        let off = 16 + room.as_ptr().align_offset(64);
        let source = |len: usize| &room[off..][..len];
        assert_eq!(source(1).as_ptr() as usize % 64, 16);
        let cases = [
            Point::many("", 16),
            Point::lent_batch("", 16),
            Point::continuous_batch("", 16),
            Point::merkle("", 64),
            Point::one("", 1000),
            Point::one("", 1000).idle(),
            Point::lent("", 1000),
            Point::continuous("", 1000),
        ];
        for algorithm in Algorithm::ALL
            .into_iter()
            .filter(|algorithm| algorithm.availability().is_ok())
        {
            for point in cases {
                if algorithm.takes_part(point.use_case) {
                    take_sample(algorithm, source(input_len(point)), point, 2);
                }
            }
        }
    }

    /// The door's control: an input in blocks 16 bytes into a line stops
    /// the run, a batch and a message alike.
    #[test]
    #[should_panic(expected = "an input in blocks starts at a 64-byte boundary")]
    fn a_batch_off_its_boundary_stops_the_run() {
        let (copy, at) = block_copy(&make_input(16 * MESSAGE_LEN + 16));
        hash_in_memory(
            Algorithm::Sha256,
            &copy[at + 16..][..16 * MESSAGE_LEN],
            Point::many("", 16),
            1,
            |_| {},
        );
    }

    #[test]
    #[should_panic(expected = "an input in blocks starts at a 64-byte boundary")]
    fn a_message_off_its_boundary_stops_the_run() {
        let (copy, at) = block_copy(&make_input(1000 + 16));
        hash_in_memory(
            Algorithm::Sha256,
            &copy[at + 16..][..1000],
            Point::one("", 1000),
            1,
            |_| {},
        );
    }

    #[test]
    fn continuous_use_cases_observe_every_digest() {
        blake3_servil::initialize_multithreaded(None);
        let long = make_input(PIECE_LEN * 3 + 1000);
        let batch = make_input(16 * MESSAGE_LEN);
        let cases = [
            (Point::lent("", 1000), make_input(1000)),
            (Point::lent("", long.len()), long.clone()),
            (Point::lent_batch("", 16), batch.clone()),
            (Point::continuous("", 1000), make_input(1000)),
            (Point::continuous("", long.len()), long),
            (Point::continuous_batch("", 16), batch),
        ];
        for algorithm in Algorithm::ALL
            .into_iter()
            .filter(|algorithm| algorithm.availability().is_ok())
        {
            for (point, input) in &cases {
                if !algorithm.takes_part(point.use_case) {
                    continue;
                }
                let mut once = 0;
                hash_batch(algorithm, input, *point, 1, |_| once += 1);
                assert!(once >= 1, "{} {:?}", algorithm.key(), point.use_case);
                let count = in_flight(if point.use_case.batch() {
                    input.len()
                } else {
                    input.len().min(PIECE_LEN)
                });
                for iterations in [1, count, 3 * count + 1] {
                    let mut seen = 0;
                    hash_batch(algorithm, input, *point, iterations, |_| seen += 1);
                    assert_eq!(
                        seen,
                        iterations * once,
                        "{} {:?}",
                        algorithm.key(),
                        point.use_case
                    );
                }
            }
        }
    }

    /// A call of the small-arrival turn cell is one whole cycle: every one
    /// of its 1,024 messages of 1 KiB finished, each the same digest from
    /// every BLAKE3 contender (bench-hashes #156).
    #[test]
    fn a_small_arrival_turn_finishes_every_message_once_a_call() {
        blake3_servil::initialize_multithreaded(None);
        let point = Point::interleaved_turn(&SMALL_ARRIVALS);
        let input = make_input(point.bytes + 4096);
        let mut official = Vec::new();
        for algorithm in [
            Algorithm::Blake3,
            Algorithm::Blake3ServilSt,
            Algorithm::Blake3ServilMt,
        ] {
            assert!(algorithm.takes_part(point.use_case));
            for call in 0..2 {
                let mut digests = Vec::new();
                hash_batch(algorithm, &input, point, 1, |d| digests.push(d.to_vec()));
                assert_eq!(digests.len(), 1024, "{} call {call}", algorithm.key());
                if algorithm == Algorithm::Blake3 {
                    official.push(digests);
                } else {
                    assert_eq!(digests, official[call], "{} call {call}", algorithm.key());
                }
            }
        }
        let first = &official[0][0];
        assert!(
            official[0].iter().any(|d| d != first),
            "the messages differ"
        );
    }

    /// A sample of a synchronous use case makes its calls after the gap and
    /// times only the calls: at least a gap per call in wall time, well
    /// under that in the sample.
    #[test]
    fn samples_after_the_gap_leave_the_gaps_out() {
        blake3_servil::initialize();
        let point = Point::one("", 64);
        let input = make_input(64);
        let started = clocks::now();
        let sample = take_sample(Algorithm::Blake3ServilSt, &input, point, 3);
        assert!(clocks::since_ns(started) >= 3 * GAP_NS);
        assert!(sample.elapsed_ns < GAP_NS, "{}", sample.elapsed_ns);
    }

    #[test]
    fn parse_cells_narrows_roster_orders_and_lent_twins() {
        let p64 = point_named("64 B");
        let p1024 = point_named("1024");
        let p_cont64 = point_named("continuous 64 B");
        let p_lent64 = point_named("lent 64 B");

        let (algorithms, points, cell_set) = parse_cells(
            "blake3-servil-mt|1024;blake3-servil-st|64 B;blake3-servil-st|continuous 64 B;blake3-servil-mt|lent 64 B",
        );
        assert_eq!(
            algorithms,
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt]
        );
        assert_eq!(points.len(), 4);
        let mut roster = Roster::new(
            algorithms,
            false,
            Some(points),
            Some(2),
            &TO_CHECK_FOR_REGRESSIONS,
            None,
        );
        roster.cells = Some(cell_set);

        assert!(roster.measures_cell(Algorithm::Blake3ServilSt, p64));
        assert!(!roster.measures_cell(Algorithm::Blake3ServilMt, p64));
        assert!(!roster.measures_cell(Algorithm::Blake3ServilSt, p1024));
        assert!(roster.measures_cell(Algorithm::Blake3ServilMt, p1024));

        // Only st participates at 64 B; only mt participates at 1024.
        assert_eq!(participating_orders_for(&roster, p64), vec![vec![0]]);
        assert_eq!(participating_orders_for(&roster, p1024), vec![vec![1]]);

        // Even though `lent 64 B` is measured for mt, it is NOT measured for st,
        // so st's `continuous 64 B` must measure itself rather than copy an empty twin.
        assert_eq!(
            lent_twin(&roster, Algorithm::Blake3ServilSt, p_cont64),
            None
        );

        // Once st also includes `lent 64 B`, its twin resolves cleanly.
        roster
            .cells
            .as_mut()
            .unwrap()
            .insert((Algorithm::Blake3ServilSt, p_lent64));
        assert_eq!(
            lent_twin(&roster, Algorithm::Blake3ServilSt, p_cont64),
            Some(p_lent64)
        );

        // Sparse `append_table`: st measured at 64 B, mt measured at 128 B
        // (same use case, disjoint contenders per point) renders "-" for
        // unmeasured cells without panicking.
        let p128 = point_named("128 B");
        let mut sparse_cells = std::collections::BTreeSet::new();
        sparse_cells.insert((Algorithm::Blake3ServilSt, p64));
        sparse_cells.insert((Algorithm::Blake3ServilMt, p128));
        let mut sparse_roster = Roster::new(
            vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt],
            false,
            Some(vec![p64, p128]),
            Some(1),
            &TO_CHECK_FOR_REGRESSIONS,
            None,
        );
        sparse_roster.cells = Some(sparse_cells);
        let sample = Measured::new(100, 64);
        let cell_val = Cell {
            solo: Mean::of(&[sample]),
            shared: Placement::ALL.map(|_| None),
        };
        let mut results: Results = vec![vec![None; POINT_COUNT]; 2];
        results[0][p64] = Some(cell_val);
        results[1][p128] = Some(cell_val);
        let mut out = String::new();
        append_table(
            &mut out,
            &sparse_roster,
            &results,
            Scenario::Solo,
            UseCase::OneMessage,
        );
        assert!(out.contains("64 B") && out.contains("128 B") && out.contains(" - "));

        let scope = RegressScope::Cells("blake3-servil-st|64 B;blake3-servil-mt|128 B".to_owned());
        assert_eq!(
            scope.arguments(12),
            vec![
                "--cells",
                "blake3-servil-st|64 B;blake3-servil-mt|128 B",
                "--for-regression-check",
                "--rounds",
                "12",
            ]
        );
    }

    #[test]
    fn parse_layout_slot_and_visit_partition() {
        assert_eq!(parse_layout_slot("0/4"), (0, 4));
        assert_eq!(parse_layout_slot("3/4"), (3, 4));
        // Partitioning 12 after-gap visits across any divisor of 12 covers 0..12
        // with zero overlap, zero gaps, and identical per-layout visit count.
        for total in [2usize, 3, 4, 6, 12] {
            let mut seen = Vec::new();
            for slot in 0..total {
                let mut per_slot = 0usize;
                for v in 0..12 {
                    if layout_slot_takes_visit(Some((slot, total)), true, v) {
                        seen.push(v);
                        per_slot += 1;
                    }
                    assert!(layout_slot_takes_visit(Some((slot, total)), false, v));
                    assert_eq!(layout_slot_order_index(Some((slot, total)), true, v), v);
                    assert_eq!(
                        layout_slot_order_index(Some((slot, total)), false, v),
                        v + slot
                    );
                }
                assert_eq!(per_slot, 12 / total);
            }
            seen.sort_unstable();
            assert_eq!(seen, (0..12).collect::<Vec<_>>());
        }
    }

    #[test]
    fn partial_tail_collection_and_100b_points_cover_unaligned_tails() {
        let (label, classes) = COLLECTIONS[2];
        assert_eq!(label, "mixed files (partial tails)");
        let items = collection_items(classes);
        assert_eq!(items.len(), 2048);
        assert!(
            items.iter().all(|&(_, len)| len % BLOCK_LEN != 0),
            "every item in the partial-tail collection must exercise a non-zero partial tail"
        );
        assert!(POINTS[UseCase::OneMessage.points()]
            .iter()
            .any(|p| p.label == "100 B" && p.bytes == 100));
        assert!(POINTS[UseCase::ContinuousMessages.points()]
            .iter()
            .any(|p| p.label == "100 B" && p.bytes == 100));
        assert!(POINTS[UseCase::LentMessages.points()]
            .iter()
            .any(|p| p.label == "100 B" && p.bytes == 100));
    }
}
