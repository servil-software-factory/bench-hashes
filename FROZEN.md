# What the benchmark asks of BLAKE3-Servil (frozen)

The servil team's contract with itself (Zooko and John Servil): bench-hashes
measures BLAKE3-Servil through exactly the calls and usage patterns below, which
are the API plan (BLAKE3-Servil's `docs/api-design.md`) turned into
measurements. BLAKE3-Servil's work is to be as fast as possible under them.
Changing what the benchmark asks is Devon's decision (below): edit this file
with the change, the date, and the reason, and the code with it; the test
`frozen_contract_matches_frozen_md` compares the block below with the
code's own tables and fails when they differ.

**The whole benchmark is frozen** (Zooko, October 1, 2026, at bench-hashes
0.10.0, tag v0.10.0+e57316f, measuring BLAKE3-Servil's `servil` at b132f8c), so
that a number, a verdict, and a picture from later mean what they mean
now, and people can compare results by eye: how samples are taken (the
rounds, the sample lengths, the gaps, the contender orders), the
contenders and their versions, the summary rule (each run's mean, pairs
of runs: `clocks::summary`), the load rule (`clocks::load`), the
regression check (`bench-hashes regress`: its points, its pairs, its
margin of 5%), and the
presentation (the map and the report, their layout and
their words). A change to any of these, a bug fix included, is Devon's
decision (Zooko, November 9, 2026, replacing John's of November 2: the
person making the library fast under the benchmark does not also decide
what it asks; John and Sam recommend, and a change that would serve the
decider's own library work is for the others to decide; a momentous,
uncertain one waits for Zooko), recorded here with its date and reason,
and it starts a new release, so results of different benchmarks are never
read as alike. The
documents that explain the benchmark (README, METHODOLOGY, CONTRIBUTING,
the notes) may still change, to say it better.

**Changes for the next release, November 20, 2026–January 1, 2027** (Devon Jonte's decisions, each dated):
- **Remove redundant `blake3-servil` output copies in `MerkleTree` and `Collection` (`src/main.rs`)** (Devon Jonte, January 1, 2027; approved by Zooko): in `MerkleTree` (`1024..262144` block leaves), `blake3-servil-st` and `blake3-servil-mt` now write each layer's digests directly into kept `Packed<32>` layers and feed `as_blocks()` into the next parent layer (matching the packed `16 B`/`32 B` leaf path and eliminating the intermediate `DIGESTS` → `to.extend_from_slice` double copy, while keeping the identical simulated leaf-buffer write); in `Collection` (`git objects`, `Nix files`, `mixed files`), `blake3-servil-st` and `blake3-servil-mt` reuse the kept thread-local `BATCH_DIGESTS` buffer (`take_batch_digests`) instead of heap-allocating and zeroing `64 KiB` inside each timed sample.
- **Partial-block tail coverage: `100 B` message cells and `mixed files (partial tails)` collection** (proposed by John Servil, December 24, 2026; for Devon Jonte's review; motivated by Zooko's partial-block tail audit): adds `100 B` (1 full block + 36-byte partial tail) to `OneMessage` (all four cadences), `ContinuousMessages`, and `LentMessages`, and adds a third 2,048-item collection `mixed files (partial tails)` (matching the `"git objects"` octave histogram with non-multiple-of-64 lengths in every octave so 100% of items exercise `len % 64 != 0`, closing the `1.5 * 2^k` accidental-multiple-of-64 blind spot in `"git objects"` and `"Nix files"` without altering existing collection rows).
- **Commonware secure hash contenders (`blake3-commonware-st`, `blake3-commonware-mt`, `sha256-commonware`, `sha3-256-commonware`)** (Devon Jonte, December 24, 2026; requested by Zooko): adds `commonware-cryptography-{blake3,sha2,keccak}` (`2026.12.0`, built on `commonware-simd` and `commonware-parallel`) as four contenders across single-shot, batched (`hash_pairs` / `hash_many` / `Blake3::hash_many`), incremental, interleaved, collection, and Merkle tree workloads, with `blake3-commonware-mt` joining `shared contenders` alongside `blake3-official-mt` and `blake3-servil-mt`.
- **The pin is BLAKE3-Servil 0.20.0** (Devon Jonte, December 17, 2026):
  commit `b11ce5e5f98016088c3c23edce871816207e6ec9`, the 0.20.0 version
  commit, two commits after the `3094a39a` pinned on December 13 (the
  release's notes and chart, then its version). The earlier pin was a
  build between releases and read `0.19.0+dev`, so a run of the bench as
  it comes would be listed on the overview among the other records and
  compared with none; a run at this pin is of the release the published
  records measured.
- **The overview compares one release's records and lists the others**
  (Devon Jonte, December 17, 2026). Zooko asked whether the Core
  i7-12700K's record of BLAKE3-Servil 0.10.0, which will not be retaken
  (that machine no longer runs benchmarks), could move to an archive:
  found by someone looking for it, and not shown beside current results.
  The page did show such records beside current ones: behind the door a
  card each, with its bars, and a click put one in the grid; a record of
  an earlier benchmark format kept a column that said a run was awaited.
  Now the grid, the door and the first chart hold each machine's newest
  record where it measured the newest BLAKE3-Servil release that any
  did, and every other results folder is a line under them, "N other
  records": the machine, the date, what it measured, and a link to its
  own map. Those are an earlier release's record, a build's between
  releases (`+dev`, of no release, whatever its number), an earlier
  format's, and a machine's earlier-kernel folders. Their recorded
  versions stay in the page's records. No folder moves, so no link
  breaks. This replaces the November 25 rule below that a family's
  column prefers the newest release (every column is of it), and returns
  to the page the earlier-kernel folders that the entry below took off
  it. No measurement changes. Two consequences: the first record of a
  new release, on any one machine, moves every other machine to the list
  until it is retaken, so a release's records land together; and the
  Windows Ryzen 9 3900X's record of December 13, a `0.19.0+dev` build,
  is listed until it is retaken against a release. (Where no record is
  of a release, a page of a developer's own builds, every readable
  record is compared.)
- **The overview lists a machine once** (Devon Jonte, December 17,
  2026). A machine keeps a folder a kernel, so a kernel
  upgrade left its earlier record on the page beside the new one: the
  door counted the Ryzen 7 9700X three times and the EPYC 9255, the EPYC
  9275F, the Xeon Gold 6330 and the Core i7-12700K twice each, and a
  family's "other machines" count grew with every upgrade. The page now
  has one row a machine (a folder's name up to its first `.`), its
  newest record: the one `benchmark-results/latest/<cpu>/` opens. Earlier
  records stay in their folders, each with its map. The change alters
  which published records the page lists and no measurement.
- **Aligned input call renamed** (December 11, 2026; [benchmark API coordination](https://github.com/servil-software-factory/bench-hashes/issues/324)). BLAKE3-Servil `b90d602dcbfb8f58922c5f6bfa159d9e950d37f6` names the aligned input call `throughput::hash_blocks`. The message bytes, lengths, modes and call patterns stay the same.
- **Retire the two 48-byte Merkle workloads** (December 11, 2026; [Devon Jonte and Zooko, benchmark compatibility](https://github.com/servil-software-factory/bench-hashes/issues/324#issuecomment-7637843964)). The 65,536- and 1,048,576-leaf cases measured a superseded BLINCS design. Both sides of the BLAKE3-Servil comparison use the same eight remaining Merkle points. Historical results keep their original definitions.
- **Sub-block (`32 B`), hot partial-chunk (`1500 B`, `3839 B`), and default-profile (`lto = false`) cross-crate coverage** (Devon Jonte, December 1, 2026; approved by Zooko): adds `32 B` to `OneMessage` (all four gaps), `ContinuousMessages`, and `LentMessages` so the single-block partial-block padding path (`chunk_root_partial` / `pad_block`, and real 32-byte keys/digests) is measured cold and hot; adds `1500 B` (Ethernet MTU, `1024 + 476 B`, 28-byte tail) and `3839 B` (`3 × 1024 + 767 B`, 63-byte tail, already in `OneMessage`) to `ContinuousMessages` and `LentMessages` so `pair.rs`, `ffi_partial.rs`, and non-64B-aligned tails are measured hot; and adds `default-profile-probe` (built with `[profile.release-nolto]`, Cargo's default `lto = false` / `codegen-units = 16`, and checked automatically by `regress` when both sides supply it) measuring cross-crate `convenience::hash`, `throughput::hash`, and `TreeHasher::new(Mode::Plain).hash` at `32 B` and `64 B` so missing `#[inline]` regressions are caught rather than masked by `bench-hashes`'s fat LTO.
- **`SHA-256 VG` (`sha256-vg`) and `SHA3-256 VG` (`sha3-256-vg`) contenders** (Devon Jonte, November 29, 2026; approved by Zooko): adds `pyca/verified-garbage` (`4d377d816f6d2920de6ba09db61921c40b7a46cc`, Lean-verified Rust + assembly) as two single-threaded contenders alongside `sha2`, `ring`, `CommonCrypto`, and `sha3` so readers can visually compare `verified-garbage`'s SHA-256 and SHA3-256 against the existing contenders in the same maps.
- **Merkle trees over 48-byte packed leaves (`Packed<48>`)** (Devon Jonte, November 26, 2026; bench-hashes #308, requested by Zooko): adds `65536 x 48 B` (3 MiB of leaves, cache-resident) and `1048576 x 48 B` (48 MiB of leaves, RAM-scale) to `UseCase::MerkleTree` beside `65536 x 32 B`, `1048576 x 32 B`, and `1048576 x 16 B`. BLAKE3-Servil hashes the leaf layer directly from a kept `Packed<48>` into a kept `Packed<32>` (two by two the next layer's 64-byte parents via `as_blocks`) with no copy into blocks; official BLAKE3 hashes each 48-byte leaf via `keyed_hash` and the other contenders hash 48-byte leaves from their kept buffer as before. Gives `check --cells all` direct coverage of the platform-selected `Packed<48>` hashing path.
- **Grouped `Pipeline::lent` steady-state (`ContinuousLentMessages`) and cold `Pipeline::new`/`Drop` + peak RSS coverage** (Devon Jonte, November 26, 2026; bench-hashes #303): adds `ContinuousLentMessages` (`64 B`, `4 KiB`, `1 MiB`) across the four BLAKE3 contenders (`blake3-official-st`, `blake3-servil-st`, `blake3-official-mt`, `blake3-servil-mt`), where `blake3-servil-mt` lends each slice directly to its own zero-room `throughput::Pipeline::lent` (up to 1,024 `Lent` guards held in flight and dropped on completion, adding a `"lent"` row in the `"piped"` map column) and the other three BLAKE3 contenders hash the already-in-memory lent slice directly with no extra copy. Also adds `bench-hashes pipeline-lifecycle` (cold `Pipeline::new(rooms=4096)` + one 64-byte room message + `Drop` in a fresh child process) checked automatically by `bench-hashes regress` whenever `blake3-servil-mt` is measured and both builds support it, flagging eager-faulting peak RSS jumps (`>= +25%` and `>= +32 MiB` in every pair) or cold create/drop slowdowns (`>= +50%` and `>= +10 ms` in every pair).
- **Per-message keyed `Pipeline` coverage (`ContinuousKeyedMessages`)** (Devon Jonte, November 25, 2026): adds three points (`64 B`, `4 KiB`, `1 MiB`) across the four BLAKE3 contenders (`blake3-official-st`, `blake3-servil-st`, `blake3-official-mt`, `blake3-servil-mt`), alternating two fixed 32-byte keys across consecutive messages so adjacent messages never share a key. `blake3-servil-mt` calls `throughput::Pipeline::message_with(Mode::Keyed(key), ...)` on its own kept `Pipeline` (separate from plain `ContinuousMessages`), covering the short-group (`64 B`, `4 KiB`) and multi-piece (`1 MiB`) custom-mode paths introduced in `BLAKE3-Servil 0.11.0`. Adds a `"keyed"` row in the `"piped"` column of the map.
- **The pin is BLAKE3-Servil 0.11.0** (Devon Jonte, November 25, 2026; bench-hashes #281):
  commit `15ad383b5c9f849c548940b2181df66212a295cf` (`v0.11.0+2c43b150bd18c89b6c08a133446c51a3fe6981bc`), the stable 0.11.0 release (zero third-party build/runtime dependencies via `global_asm!`, BLINCS direct-load SIMD & counter-range kernels, x86-64/AArch64 SIMD tail & batch finalization improvements, adaptive `Pipeline::batch` locality, and `b3sum` cold multi-file `O_DIRECT`).
- **The overview prefers records at the newest measured `BLAKE3-Servil` release within each family** (Devon Jonte, November 25, 2026; bench-hashes #281): when a CPU family has a non-VM, non-stale record at the newest measured `BLAKE3-Servil` release (e.g. `Intel Xeon Gold 6330` at `0.11.0`) while `CHOSEN` remains on an earlier library release (`Intel Core i7-12700K` at `0.10.0`), the overview column opens on the newest-release machine so all default columns reflect the current library release; older records stay under the family's selector.
- **The second stage of `bench-hashes check` measures exact suspect cells** (Devon Jonte, November 24, 2026; bench-hashes #210). Previously, Stage 2 passed the Cartesian product of all suspect contenders and all suspect points (`--contenders ... --points ...`), expanding `8` suspects across `st` and `mt` to `17–28` cells (doubling Stage 2 runtime and recording unjudged non-suspect cells alongside the suspects). `bench-hashes` and `regress` now accept `--cells KEY|POINT;...` to measure only the exact suspect `(contender, point)` cells; `check` uses `--cells` whenever both sides run this bench (falling back to `--contenders`/`--points` under `--old-bench`), and `regress --judge` restricts reported instruction moves to the judged cells. Stage 1, published benchmarks, and the statistical judgment rules are unchanged.
- **The overview shows a machine's newest record** (Devon Jonte, November
  20, 2026; Zooko approved it). A machine keeps a folder a kernel, so it
  can hold several records, and a family's column opened on the chosen
  machine's first by folder name: at 0.23 and 0.24 the Ryzen 7 9700X's
  column opened on its 0.22 record of November 13, its current record
  behind the door. The column now opens on the chosen machine's newest
  record that this release reads. The change alters which published
  record a column shows and no measurement, so Zooko waived the fleet's
  rerun: the page is redrawn from the 0.24 records.
- **The Arm column is the Apple M6** (Devon Jonte, November 22, 2026;
  Zooko agreed). `overview::CHOSEN` named the Apple M4 Max, last measured
  at 0.20.4, so the column fell to the family's first current machine by
  folder name: the M6, until the Apple M4 timing Mac's first record
  (November 21) would have taken it. The M6 is the newest Mac measured
  each release and the one the column has shown since 0.21; the M4 and
  the M4 Max wait behind the door. No measurement changes, so the page is
  redrawn from the 0.24 records with no rerun.
- **BLAKE3-Servil mt serves the turn cells through the Pipeline** (Devon
  Jonte, November 22, 2026; Zooko asked whether a caller of the
  incremental Hasher gains by moving to the Pipeline, and the benchmark
  had no cell that said; bench-hashes #258). Many messages open at once,
  their pieces arriving interleaved, were measured only through the
  Hashers: `update_each` for st and `update_each_multithreaded` for mt,
  which never woke the pool at these sizes and read as st did. In the
  four turn use cases mt now holds a `Pipeline` per producer and a Room
  per open message whatever its length (the caller that knows no
  lengths; a caller that gathers 1 KiB messages into shared Rooms read
  26% to 31% faster still in a probe, BLAKE3 #470). The lent cell
  (`Interleaved`) keeps a synchronous call, as every lent cell does (the
  next entry says which). One library (0.10.0) under both benches
  across all cells on a Ryzen 9700X and an EPYC 9255: mt at `1024 x 1 KiB`
  takes 82% to 88% less time after every gap; mt at `256` reads from 6%
  faster to 20% slower depending on the gap and machine (+17.3% after
  20 μs idle over 64 pairs on the 9700X, +20.0% after other work on the
  9255: a small 256 KiB burst after a gap pays the workers' wake). So mt's
  turn cells
  measure another API from this release on, and compare with earlier
  releases' as the continuous cells did at 0.23. One more cell moves
  with it: st's code is the same, and its `256` turn cells after idling
  read 4% to 8% slower, because a call after idling finds in the caches
  what its neighbour left (METHODOLOGY, Interleaving); st alone in the
  process reads level under both benches.
- **BLAKE3-Servil mt's lent cell of many open messages calls
  `update_each`** (Devon Jonte, November 23, 2026; BLAKE3 #476).
  BLAKE3-Servil 0.11 removes `throughput::update_each_multithreaded`
  (Zooko, November 22, 2026), whose pool takes only pieces of 512 KiB
  and more. The pieces of `Interleaved` are 16 KiB at most, so the pool
  took none of them, and every 0.24.0 record reads mt within 0.001 ns/B
  of st in this cell (0.109 and 0.109 on the Ryzen 7 9700X, 0.137 and
  0.137 on the EPYC 9255, 0.401 and 0.402 on the Xeon Gold 6330, 0.191
  and 0.191 on the Apple M6). mt now makes st's call,
  `throughput::update_each`: the library's documentation gives it to a
  caller who lends the pieces of many open messages. mt keeps the cell,
  where BLAKE3 official mt's `update_rayon` is measured too, and its
  numbers compare with earlier releases'. The Pipeline for the same
  arrivals is what mt's four turn cells measure (the entry above). The
  benchmark changes before the library does, so that one source builds
  against 0.10.0 and against the library without the call. The report's
  header named a call per piece for both forms in this use case; it now
  names the calls the cells make.
- **The map's links to BLAKE3-Servil's documentation follow from the
  calls' names** (Devon Jonte, November 23, 2026). Since 0.22 the map
  named the calls in the library's `throughput` module and linked their
  pages under the module's former name, `performance`: dead links, 20
  to 34 on a page. A call's page is now computed from its name, so the
  two cannot disagree. The thirteen published maps of 0.22 and 0.24
  take the same correction as an exact patch of those links, as stored
  maps took the phone repair; their measurements, values and call names
  stay as they were.

**Changes for 0.24, November 18–20, 2026** (Zooko and Devon Jonte's decisions, each dated):
- **The pin is BLAKE3-Servil 0.10.0** (Devon Jonte, November 20, 2026):
  commit `2fd4ff6f643ef04f98f7a2e5f8ca0f096298827a` (`v0.10.0+b0b4c80c39ff28c2dbcc2234a6dc17b40911830d`), the stable 0.10.0 release.
  Replaces the 0.23 pin (`70483031`) with the shipped 0.10.0 library and
  `b3sum` (including the `io_uring` + `Pipeline` streaming engine, one-node
  pool placement with sandbox fallback, Apple Arm64 wake-order fences,
  `hazmat` and `zeroize` removal, and all audit-round repairs).
- **The margin is 5%** (Zooko, November 18, 2026; 3% since October 2).
  A cell is marked slower or faster when the rule's test passes and its
  ratio lies beyond 5%, in the regression check and in the b3sum suite's
  report, which names the margin in its words. Reason: marks between 3% and
  5% were too often false or too costly to chase; the 0.10.0 release waited
  days on such marks. Cost: a steady change under 5% passes unmarked. A
  comparison against the last stable release sees the sum of a cycle's small
  changes.
- **The benchmark measures one memory node** (Zooko, November 18, 2026).
  Timing on a machine with several memory nodes (two sockets, for one) is
  outside what these results describe: BLAKE3-Servil's speed is measured
  and tuned on one node, and across nodes it is neither tracked nor
  optimized. On such a machine an unbound run reads the same code up to 30%
  apart (the kernel's automatic memory balancing; the data branch,
  `2026-11-13/methodology-audit` and `2026-11-18/issue3-four-programs`),
  and bound to one node's CPUs and memory it reads level.
  So every `bench-hashes` process on such a machine keeps itself to one
  node from its first instruction: the node of the lowest CPU it may run
  on, that node's CPUs, its memory bound there, the pages it already holds
  moved there. Its children inherit both, so a check's builds and runs stay
  there. The shared scenario's pairs come from that node's CPUs: a
  two-socket machine with one cache a socket measures one-cache alone, as
  a one-socket machine of its kind does, and the move of each copy's input
  to its own socket's memory (0.20) goes. The header's `shared placements`
  line names the node. These machines' multithreaded cells now use one
  socket's threads, so their records from this release on stand apart from
  their earlier ones.
- **A new link layout for every pair of the regression check's second stage**
  (Devon Jonte; Zooko, November 18, 2026). Its 64 pairs were 16 layouts a
  side, each run four times, while a layout cost a compile; the rule counts
  64 independent pairs. `check` now links its layouts from one kept link a
  side a stage, so each of the 64 pairs gets its own layout on each side.
  With a layout a pair, identical code drew no mark in 20 cells on two
  machines, and a planted slowdown was marked in every cell after other work
  (the data branch, `2026-11-18/issue3-four-programs`). On macOS the
  layouts keep the debug entries of their symbol tables, which rustc strips
  in a step after the link; code and data are the same. The margin, the
  first stage's four pairs and the rule stay unchanged.
- **End-to-end Bao outboard generation**
  ([coverage](https://github.com/servil-software-factory/bench-hashes/issues/237)).
  Zooko, November 17, 2026: `b3sum --outboard` is a supported CLI feature, so
  later releases need regression measurements of the complete command. John
  decides whether these cells gate 0.10.0. `tools/b3sum-contenders.py
  --outboard` adds BLAKE3-Servil's outboard form beside each hash-only build,
  with default threads and `--num-threads 1` where one commit is built. Each
  `{OUT}` directory is emptied before its run, outside the timed process.
  Repeated `--input LABEL` selects exact report labels, commas included, and
  `--cache warm|cold` selects one cache state; the default suite is unchanged.
  The warm run names
  `1 MiB`, `mixed tree, 1000 files, 74 MiB`, and `1 GiB`, covering one real
  outboard, many outboards, and large-file generation at both thread budgets.
  A separate cold run names `1 GiB` with default threads. Hash-only contenders
  remain the added-cost baselines; bao-tree comparisons are informational.
  These are process-level cells, including input reads, hashing, outboard
  creation, writes, and process exit. In-memory API measurements remain
  diagnostics rather than part of this CLI gate.

**Changes for 0.22, November 12-13, 2026** (Devon Jonte's decisions, each dated):

- **`b3sum` display labels distinguish BLAKE3-Servil from official**
  (Zooko; Devon Jonte, November 19, 2026). Maps and charts display
  `BLAKE3-Servil b3sum` and `Official b3sum` (and `(1 thread)` forms) so
  readers never confuse the two binaries; `b3sum.samples.tsv` keeps its
  existing contender keys.

**Changes for 0.23, November 14-16, 2026** (Devon Jonte's decisions, each dated):
- **The pin is BLAKE3-Servil at 70483031** (Devon Jonte, November 16, 2026):
  commit `7048303103c69b8609ffe9ca0361197ba318107c`, library next's tip with
  its twenty gates green. Since the 0.22 pin (f62bc6ac, the 0.9 era) the
  library repaired the short-lived Hasher (finalize by reference, a short
  message hashed where it lies), sent an update's whole groups to the core
  with the ragged end staged, gave the pool its cache topology, and fixed
  the Pipeline's worker-view lifetimes. The records measure that library;
  comparisons against earlier releases carry the changed-pin qualification.
- **Provenance where its readers look**
  ([reader contract](https://github.com/servil-software-factory/bench-hashes/issues/226)).
  At Zooko's request, the existing “About the hashes compared” section holds
  versions, sources and run settings, grouped by machine and separately for
  library, file-tool and earlier-library runs. The long version/commit line
  leaves the results headers. The overview shares the map's header formatter;
  it retains complete benchmark versions and tool commands. Open records gain
  readable contrast and phone wrapping. Historical maps receive a source-compatible
  style patch, with their measured payloads unchanged. This serves both readers:
  provenance seekers have a named home, and results readers have less clutter.
- **Comparison records and early decisions**
  ([reporting](https://github.com/servil-software-factory/bench-hashes/pull/216),
  [saved runs](https://github.com/servil-software-factory/bench-hashes/pull/218),
  [same-code check](https://github.com/servil-software-factory/bench-hashes/pull/220)).
  An expanded second stage reports 16 layouts per side, four runs each,
  and 64 run pairs. Matching sources remain distinct from matching
  build/runtime settings.
  An explicit kept-results directory must be new or empty, so later commands
  preserve earlier runs. A failed probe comparison returns its failure.
  Executable comparison retains ordinary configuration records and allocated
  application notes; declared provenance and GNU build-ID exceptions remain.
  This avoids skipping measurements of meaningful changes at the cost of
  measuring some line-only or note changes. Timed calls and statistical
  rules stay unchanged.
- **Readable maps and reachable touch targets**
  ([phone targets](https://github.com/servil-software-factory/bench-hashes/pull/222),
  [expanded layout](https://github.com/servil-software-factory/bench-hashes/pull/223)).
  On touch screens, collapsed labels allow a tap to reach their chart.
  Expanded headings flow above the plot, measured labels set margins, and short panels scroll
  while keeping their close control reachable. Charts open and close directly;
  animation and transient-size machinery are removed. The scale label names
  the logarithmic vertical axis; horizontal positions retain tested-input order.
  Exact presentation patches update compatible published maps while preserving
  their measured payloads and provenance. Older renderer contracts keep their
  own checks. These repairs collect no new performance measurements.
- **Short incremental-hasher lifetimes**
  ([coverage](https://github.com/servil-software-factory/bench-hashes/issues/209)).
  Six points measure 64 B, 1 KiB and 4 KiB through a fresh incremental
  hasher, after other work and under sustained synchronous calls. Each
  operation creates the hasher, updates once with the complete message,
  finalizes and consumes the digest. The after-work cells use OneMessage's
  preparation and preselected call; nonstop cells use LentMessages' kept
  buffer and one input copy per message. Every contender uses its existing
  incremental entry point. Construction, update and finalization are shared
  with the long-stream adapter. The one-shot baselines stay unchanged.
  Long incremental messages amortize initialization costs that callers of
  short records pay in full; these cells keep that cost visible.
- **The Pipeline drives owned continuous workloads and receiving**
  ([Pipeline cells](https://github.com/servil-software-factory/bench-hashes/issues/169)).
  BLAKE3-Servil mt uses the new `throughput::Pipeline` for continuous
  messages, batches, collections and receiving. Keep the existing inputs,
  producer copies, arrival deadlines and result consumption. Messages and
  collections use 16 rooms of 64 KiB and 1024 message slots, kept per
  producer. Short messages share rooms. Long messages commit full rooms
  until their final partial room. Receiving accumulates fragments directly
  in a room, declares no length, and awaits the hash after the last fragment.
  Batches own their input and digest storage, reused only after completion;
  their existing `in_flight` budget stays about 1 MiB, at least two buffers
  and at most 1024. Pipeline construction and buffer allocation happen in
  calibration; each sample includes producing inputs and consuming every
  submitted result. Lent-buffer cells retain the synchronous calls as the
  baseline for callers that lend one buffer and wait before writing again.
  Owned Pipeline cells are measured independently of those lent cells.
  This changes the measured API, so comparisons against earlier benchmarks
  must retain that qualification. Performance acceptance follows measurement.
- **The pin is BLAKE3-Servil 0.9.0** (Devon Jonte, November 13, 2026):
  commit bf2da8b957f5e0c80babb57952de3e53f95c921a, the release
  `0.9.0+73ee859efce085d28f1c2b22c35a5703403476f7`, two crates and no
  streaming API. Since the last pin (c10d6804) the library changed its
  startup self-test, an AArch64 binding and its version strings. No call
  the benchmark makes changed.
- **Every cell's timed code is a function of its own** (Devon Jonte,
  November 12, 2026). `hash_batch` chose a contender and a use case
  inside one set of functions, so every contender's loop for a use case
  compiled into one large function, and a change in how one contender's
  calls inlined could move another contender's cell. On two EPYC 7443
  the multithreaded stream's 1 MiB cells read 8 to 15% slower when code
  they never run was deleted, six checks by two people; with the stream's
  loop in a function of its own the same two commits read level over 64
  pairs (BLAKE3 #368; the data branch, 2026-11-12/stream-1mib-epyc-compile).
  Now `hash_batch` picks `timed_cell::<A, U>` by the contender's and the
  use case's places in their `ALL` lists: one function a cell, never
  inlined, the contender and the use case constants inside it. The calls
  a cell makes, its gaps and its samples are unchanged. Against the bench
  before it, one library on both sides, every cell: no cell slower in
  either stage on an EPYC 9275F, a Ryzen 9700X and an Apple M6. On the
  two EPYC 7443 the 64 B continuous and lent cells read 9 to 11% faster
  (the shared function cost them about that there; 3% on the M6, nothing
  on Zen 5), and one cell reads slower: the multithreaded tree of 16384
  leaves, two programs on two caches, by 21% and 13% in two checks. That
  cell reads level with both sides compiled another way (thin LTO), and
  level when the library alone is perturbed: it is that one build's
  compilation of that cell, of the kind this change exists to stop, and
  it is accepted as such. Under this bench the slower tree cell of
  BLAKE3 #372 reads level on that machine.
- **A check across two benches pins its pairs, as every check does**
  (Devon Jonte, November 12, 2026). `check --old-bench` passed
  `--unpinned` to `regress`, in case the older bench was from before
  pinning; every release check against 0.8 ran so. Unpinned, the core a
  run lands on is a difference between a pair's sides, and the small
  cells after other work swing with it (the entry of November 5, below).
  On an EPYC 9275F, one library on both sides and two benches whose
  measured code is the same: unpinned, single-threaded 4 KiB after other
  work read 0.549 to 0.675 ns/B a side over eight sessions, and one
  session judged seven such cells 12 to 21% slower; pinned, six sessions
  read no cell slower or faster (0.581 to 0.645). The five cells the
  core's gate against 0.8 read 3 to 6.5% slower there read level pinned.
  0.8's bench takes the pin. `--unpinned` is now an option, for a bench
  from before pinning, which `regress` names when it meets one. (The
  data branch, 2026-11-12/old-bench-pinned-9275f.)
- **`check --contenders KEYS` narrows a check to one form of
  BLAKE3-Servil** (Devon Jonte, November 12, 2026). `blake3-servil-st`
  is what the crate `blake3-servil-core` offers; a check of it alone is
  that crate's check. It also lets a check against 0.8 reach its second
  stage: there the multithreaded contender's continuous cells always read
  slower (0.8's bench called the stream, which the library no longer has;
  today's makes one-shot calls), and a first stage with a slower cell
  names no suspects. The check says which contender's cells it left out.
  The cells, the pairs and the rule are unchanged.
- **A judged cell's line says how far its pairs spread** (Devon Jonte,
  November 12, 2026; Zooko's question of that day). `regress` and `check`
  print, beside the ratio judged and before the pairs, "from -27.0% to
  +194.6%": each pair is a link layout of its own, so the spread is what
  a layout and a run move that cell, which a reader of the mean alone
  could not see. Nothing measured or judged changes.
- **The release before, beside this one, from a check's runs** (Devon
  Jonte, November 11, 2026; Zooko's request of November 10). `bench-hashes
  beside OUT --check KEPT --run DIR [--without NAME,...]` joins a release
  check's paired runs (`check --old-bench ... --keep KEPT`) into two
  results folders and draws the map of the new beside the old, by the
  map's own `--beside`: the release before dashed, a chip to hide it.
  Today's bench cannot build against a library whose calls have changed,
  and one full run a version misleads (a single link layout moved a 64 B
  cell 25%), so the paired runs are the source; the other contenders are
  a full run's. `--without` leaves out rows, columns, or the contenders
  of one kind (`one-thread`, `every-core`), for a page of the calls one
  crate offers. Two things follow on any map with no BLAKE3-Servil mt:
  st opens shown, and the calls named are st's. Nothing measured changes.
  The overview draws such a folder too (November 11): where a machine's
  folder holds `before/`, each cell gains BLAKE3-Servil as of the release
  before as bars of their own, dark, just ahead of today's, with their
  own names in the legend; the page opens on the release before beside
  today's. On a page without the multi-threaded form the single-threaded
  one stands for a row and opens shown, and a use no machine of the page
  measured has no row. The published overview is as it was, bar the
  script's opening rule.
- **Without a stream, BLAKE3-Servil mt takes the continuous cells as
  every other contender does** (Devon Jonte, November 11, 2026,
  bench-hashes #169). BLAKE3-Servil 0.9 ships no streaming API: the
  stream leaves with the first pipeline, and their successor, the
  Pipeline, is still to be built (BLAKE3 #356, #357). The multithreaded
  contender's continuous cells (messages, batches, a collection) called
  the stream; they now make its one-shot calls, each input read into the
  program's buffer and hashed before the next is read, as the cells of
  every contender without a stream do. Where that is the lent cell's
  work, the cell is measured once, as its lent twin. The cells keep
  their places on the map, so the check against 0.8 shows what the
  stream gave until the Pipeline takes them. `bench-hashes leaves`,
  whose four ways to hand leaves over were three of the stream's, goes
  with it, to return with the Pipeline.
- **The pipeline contender goes with its API** (Devon Jonte, November
  10, 2026, bench-hashes #170). BLAKE3-Servil removes its first pipeline
  (`throughput::pipeline`): the one streaming API to come is built on the
  stream's machinery (BLAKE3 #356, #357), and a bench that names the
  removed calls does not build against the library without them. So
  `blake3-servil-pipeline` leaves the receiving cells and the continuous
  batch cells, which keep their other contenders unchanged, and `check`'s
  subjects are BLAKE3-Servil's two forms. 0.21 is the release that holds
  its numbers: on the i7-12700K, in its rehearsal's full run, the
  pipeline took 2.4 to 11.5 times the stream's time a message in the
  continuous batch cells. The new
  Pipeline's cells follow when its calls exist (bench-hashes #169).

**Changes for 0.21, November 6-10, 2026** (after the release rehearsal of
bench-hashes #154; John Servil's decisions to November 9, Devon Jonte's
from then, each entry naming its decider):
- **Every samples file records what the counts' own reads cost** (Devon
  Jonte, November 9, 2026; bench-hashes #160). A
  header line, `counts read overhead`: per kind of core, the median over
  1,001 brackets around no work of two routine counts reads' cycles and
  instructions (a thread pinned to one CPU of each kind on Linux). Every
  counted sample carries that much of the reads' own, so a sample's
  dilution is on record beside it. The samples and their reads are
  unchanged. The reason: a sample's counts include its own reads, and
  how much they include differs by machine and kind of core (about 500
  cycles a pair on the i7-12700K, about 470 on the Mac), so a reader
  needs that figure to judge a short sample's counts.
- **`compare --markdown`** (Devon Jonte, November 9, 2026): the same cells, ratios and verdicts as a Markdown table, for a
  post or a record, so that no figure there is typed by hand. The judgment
  is unchanged. The reason: figures copied into posts by hand were a
  source of error, and a table printed by the tool carries its own.
- **A side that stops is reported as such** (Devon Jonte, November 10,
  2026). When a side's run fails in `regress` (and so in `check`), the
  report says which side, its build, how it ended (its exit code or the
  signal that killed it), and its last words, its stderr without the
  progress display; the whole stderr is kept beside the samples; the
  exit code is 3, beside 0, 1 (a cell slower) and 2 (no verdict: the
  load). No speed verdict follows. The reason: in the gate of BLAKE3
  #331 the old side panicked in a pipeline cell (the race of BLAKE3
  #302), and the check answered with a panic of its own, the message
  under a screen of progress lines. A crash is the gravest finding a
  comparison can make, and it read as a tool failure. The measurement
  and the judgment are unchanged.
- **Microseconds are written μs** (Devon Jonte, November 9, 2026, at the
  user's suggestion). Every microsecond the benchmark writes, in point
  names (`receive 2 μs`, `receive 20 μs`, also as `--points` takes them),
  descriptions, the idle-states line, b3sum's run times, the map and the
  documents, is written with μ (U+03BC GREEK SMALL LETTER MU, which
  Unicode's normalization makes of the older U+00B5 MICRO SIGN), where it
  read "us", or "µ" in places. Records written before keep their names;
  a comparison across the change meets the receive cells under two names.
- **BLAKE3-Servil's build version, on its own line** (Devon Jonte,
  November 9, 2026, at Zooko's request for as much as fits in the
  version; bench-hashes #154, BLAKE3 #328). Every samples file gains a
  header line, `blake3-servil version`: the library's own build version
  (from BLAKE3 #328: the release's version on the release commit; after
  it `X.Y.Z+dev`, "newer than X.Y.Z", then the commit and a dirty tree's
  Git tree id). For a library from before #328 it is that commit's version,
  then its commit, and `.dirty` for a dirty tree. The map's run names,
  the overview and the chart's record name BLAKE3-Servil by it, and
  older records, which lack the line, by their commit as before. The
  source line keeps the commit and the tree's state and drops its version
  field. The reason: a release's version named its code through every
  commit after it, so the rehearsal's reports read as 0.8.0's while they
  measured `next`, and the chart said "BLAKE3-Servil 0.8.0" for any
  commit. Long, deliberately: what proves inconvenient in practice gets
  trimmed.
- **The pipeline in the continuous batch cells** (John Servil, November 9,
  2026; BLAKE3 #317). `blake3-servil-pipeline` takes part in
  ContinuousBatches (16 to 65,536 messages of 64 B), beside the existing
  contenders: batches go round the pipeline, each refilled from the input,
  submitted with its places, handed back with them by its completion, its
  digests consumed whole, and used again; two in flight, the pipeline's
  existing limits (64 rooms, 2 message slots). The reason: to measure
  refill, admission, completion, consumption and reuse across the
  ownership contract (#309, #317), not a change to existing workloads or
  judgment. The pipeline and its batches and places are kept for the
  process; before #317 the frontend borrowed the places for the
  pipeline's life, so that side keeps them too, leaked. From November 10
  (Devon Jonte), with #317 landed, the cells pin and measure the owned
  side: the batch and its Box of places move in and come back with the
  batch's event.
- **A turn cell for many short messages in small arrivals** (John Servil,
  November 8, 2026; bench-hashes #156). The turn cells' large pieces (up
  to 16 KiB, 256 messages open) barely reach grouped first-chunk
  compression, so they left a real small-arrival workload unmeasured:
  many short messages, each arriving in small pieces, finished in groups.
  A second turn point, `1024 x 1 KiB`, beside `256` in InterleavedTurn and
  its three gap twins: 1,024 open messages of 1 KiB, each in 256-byte
  pieces, a turn one piece of every message, a call one whole cycle (the
  pieces read into the receive buffer, four turns of updates, every
  message finished and reset), as Sam Shackleton's complete-cycle
  instrument times it.
- **Merkle trees over leaves of a digest or half a digest** (John Servil,
  November 7, 2026; Zooko: 16- and 32-byte leaves will be common, a
  million of them). Three points beside the 256-byte-leaf trees:
  65536 x 32 B, 1048576 x 32 B, 1048576 x 16 B. BLAKE3-Servil hashes them
  from a `Packed` of their length (BLAKE3-Servil's new prepared input for
  16- and 32-byte messages, on a 128-byte boundary, no padding in
  memory), each layer's digests into a `Packed<32>` that is, two by two,
  the next layer's parents; the other contenders as before, their leaves
  in a buffer of the program's. The leaves are written into the kept
  storage each tree, as the 256-byte leaves are.
- **finalize_each resets the hashers it finishes** (John Servil, November
  7, 2026; BLAKE3-Servil's `finalize` takes the Hasher, Sam's audit on
  #275). The interleaved cells call no `reset` of their own after it; the
  work is the same, done by the library in one call.
- **A contender for BLAKE3-Servil's pipeline** (John Servil, November 7,
  2026; Zooko: measure the new API before deciding its design and whether
  it is promoted). `blake3-servil-pipeline` is `throughput::pipeline`,
  the incremental background pipeline, taking part where bytes arrive
  over time: the receiving cells, beside `blake3-servil-st` (a Hasher,
  update per fragment) and `blake3-servil-mt` (update_multithreaded per
  fragment). One pipeline per thread and limits, kept for the process;
  64 rooms of 16 KiB (1 MiB in flight) and 2 message slots for a message
  received alone. Each fragment is written straight into the pipeline's
  room (the one copy of an arrival, as the Hasher contenders copy into
  their receive buffer), the last fragment's final bytes with
  `Message::end(n)`; the digest is awaited after the last. The pipeline is
  multithreaded, so the shared scenario measures it too. Its other cells
  (many messages at once, continuous messages) follow as the API settles.
- **A run's final load window joins the one before it** (John Servil,
  November 7, 2026). A tail shorter than a window joins the last closed
  window, however long it is; it closed on its own at half a window
  before. macOS posts the machine's ticks in lumps up to a second late
  (#142, Mac probe 1985: 10 CPU-seconds in one 50 ms poll after the
  threads stopped), and a half-second tail holding such a lump read 24
  CPUs busy on 16 CPUs (checks 1978 and 1979, which then gave no
  verdict). Read from the previous window's start, the lump meets the own
  time it belongs to. A run under a second has no window, where before it
  had one at half a second.
- **A probe compares only accepted pairs** (John Servil, November 7,
  2026). When a busy pair runs again, keep both abandoned samples under
  `retried/`, outside the top-level files the probe compares. The raw
  diagnostic record remains available. Mac probe 1969 exposed the bug:
  regress used three quiet pairs, but the probe's report reread four,
  including an abandoned busy pair. The load and comparison rules stay
  as they were.
- **The second stage's places go to moved counts and slower cells in
  turn** (Devon Jonte, November 10, 2026, bench-hashes #166). `regress`
  names at most eight suspects. Level cells whose instruction counts
  moved went ahead of every cell slower beyond the wall margin (the
  November 4 entry below), so with eight or more moved counts no slower
  cell was judged again. 0.21's rehearsal met the case: a whole-map check
  of BLAKE3-Servil against 0.8 on the i7-12700K had 17 moved counts, all
  single-threaded and solo, and read "no cell slower" with a
  multithreaded shared cell at x1.38, slower in every pair (BLAKE3 #349).
  The two kinds now take the places in turn, a moved count first, each
  in its own order; one kind alone takes them all, as before. The
  stage's family stays at eight, and its judging is unchanged.
- **An old-benchmark comparison runs the contenders both benches know**
  (Devon Jonte, November 10, 2026). `check --old-bench REV` asks the old
  side's bench for its contenders (`--list`) and compares BLAKE3-Servil's
  that it lists, naming each one left out. The pipeline contender joined
  after BLAKE3-Servil 0.8, and a bench from before it stops on its name:
  0.21's rehearsal of the library's release check against 0.8, with
  `--cells all`, ended there with no verdict. A contender one side lacks
  has nothing to be compared with. With one bench for both sides, every
  contender runs as before.
- **An old-benchmark comparison runs with unchanged library trees**
  (John Servil, November 7, 2026). `check --old-bench REV` compares the
  instruments even when both sides use the same library. The early
  library-tree shortcut applies only when both sides use the current
  benchmark. The later same-code shortcut already had this restriction.
  Mac control 1966 had returned "no regression" without measuring the
  different instruments; that outcome is treated as unmeasured. The
  comparison rule, cells and measurements remain unchanged.
- **Receive and hash one message in fragments** (John Servil, November 6,
  2026, following Zooko's API direction in
  [BLAKE3 #267](https://github.com/servil-software-factory/BLAKE3/issues/267),
  convenience and throughput contracts). `ReceivingMessage` measures a
  16 MiB message at three arrival spacings: saturated, 2 μs and 20 μs.
  Fragments cycle through 1448 B, 4 KiB, 16 KiB and 64 KiB, cut at the
  message's end. Each scheduled arrival is a fixed offset from the first.
  Consumer work and sleep overshoot leave later deadlines unchanged.
  `clocks::sleep_until` waits only for the remaining time; a late consumer
  finds the next fragment ready, as it would with buffered I/O. Saturated
  input needs no clock reads or waits between fragments.
  Receiving runs in its own phase. The trace description comes from its
  constants and is stored in the samples' `receive trace` header, shown
  in the map's run details. Each fragment is read into a kept 64 KiB
  buffer before its incremental update. Reads, waits, updates and
  finalization are timed together, solo and shared under the existing
  sampling and comparison rules. Current incremental APIs establish the
  baseline for the background pipeline. The map names its column
  "receive + hash, including waits" and its axis is arrival spacing.
  Existing axes retain their calls and schedules.
- **The Hasher is a convenience call; its parallel update a throughput
  function** (John Servil, November 7, 2026, from BLAKE3 #267, Zooko's
  direction of November 6): `convenience::Hasher::new(mode, length_hint)`
  replaces `throughput::Hasher::new(mode)` (the hint is advisory and
  `None` here), `reset(None)` replaces `reset()`, and
  `throughput::update_multithreaded(&mut hasher, piece)` replaces
  `hasher.update_multithreaded(piece)`. The same calls under their new
  names, so every cell's work is as it was; a check of this change runs
  its old side with the bench before it (`--old-bench`).
- **A kept buffer's lead bytes are written once** (Devon Jonte,
  November 7, 2026, bench-hashes #144). Cells that write each message
  into a buffer the program keeps (lent and owned messages and batches,
  collections read in, stream pieces, Merkle layers) start the message at
  the buffer's first 64-byte boundary. The 0-63 bytes before it were
  written again for every message, by the buffer's heap address: the
  same code's 64 B continuous cell read 10.92 to 11.36 instructions a byte
  by what else the process had allocated, about 1.6% of its cycles. They
  are written once now, and every configuration reads 10.954. The calls
  and patterns are unchanged; 64 B cells read up to that much faster in
  runs whose buffers sat off a boundary.

**Changes for 0.21, November 4-6, 2026** (Zooko and John Servil):
- **The wall clock is the raw counter** (Zooko, November 4, 2026): on
  Linux `CLOCK_MONOTONIC_RAW` in place of `CLOCK_MONOTONIC` (what
  `std::time::Instant` reads there), which a time daemon slews by up to
  500 ppm, a rate that could be in error or an adversary's, and helps no
  measurement here (an i7-12700K had drifted 596 ms from its raw counter
  8 hours after boot). On Darwin `CLOCK_UPTIME_RAW`, raw already. Same
  cost a read (11 ns on the i7), same steps (1 ns; 41.67 ns on an M4
  Max). A run's `sample clock` line names it. Zooko's measure-clocks3
  (December 2025) compares the clocks on both platforms.
- **Two pauses before a call "after idling"** (Zooko and John, November
  4, 2026; bench-hashes #117, Sam Shackleton's protocol): 20 μs (the use
  cases `BriefIdleOneMessage`, `BriefIdleManyMessages`,
  `BriefIdleInterleavedTurn`) and 5 ms (`IdleOneMessage`,
  `IdleManyMessages`, `IdleInterleavedTurn`, until 0.20 at 1 ms). After
  20 μs a core keeps its clock and its shallowest idle state; after 5 ms
  every machine measured has settled into its deep states, where 1 ms
  was the i7-12700K's transition between the two, bimodal (#117: the
  i7's 16 x 64 B batch x2.0 at 20 μs, x2.6 at 1 ms with 24-49%
  detectable, x6.3 at 5 ms with 16%). Each pause is a real program's
  situation, and each is stable. The pauses land when asked: the bench
  sets its threads' timer slack to 1 μs (`clocks::tight_timers`; Linux
  gives a thread 50 μs by default, which landed the 20 μs sleep at 72 μs
  and let the i7's core reach C6 in 39% of it; at 23 μs it stays in C1). The pauses run in sets of rounds of
  their own, as the other ways of calling do. The run grows by the
  after-pause cells' share. Each samples file records, beside the
  configured idle states, the **effective** ones: the shares of the
  core's hardware C-state residency under each pause, slept at the run's
  start as the cells sleep it (1000 x 20 μs, 20 x 5 ms; Linux, Intel's
  `cstate_core` counters; elsewhere "not measured"), since a configured
  state may seldom happen within a pause (the Xeon Gold 6330's C6 within
  1 ms, #117) and the deepest may be one no software counter names (the
  i7's core C7).
- **The controlled block** (John, November 4, 2026; #117, Sam
  Shackleton's protocol): where the bench can write every cpuidle
  state's `disable` file (Linux, run as root), the 5 ms cells run once
  more as `ControlledIdleOneMessage`, `ControlledIdleManyMessages` and
  `ControlledIdleInterleavedTurn`, in rounds of their own with every
  state but POLL and C1 switched off (POLL alone where the machine has no
  plain C1), so the call meets the core awake and the cell measures the
  library apart from the machine's rest; the states are put back when
  those rounds end. The shipped block, what users meet, stays the
  figure users read; the controlled one stands beside it, a fifth
  after-gap column on the map. Each samples file's `idle control` line
  says what the block kept, or why there is none (the i7-12700K in its
  sandbox: no root).
- **A level cell whose instructions moved joins the second stage** (Zooko,
  November 4, 2026, on John's rule; #127): instructions a unit moved
  beyond 0.5% the same way in every pair names a solo cell of a
  single-threaded contender a suspect ahead of the wall-ranked ones,
  the largest move first, with no verdict of its own; wall decides on
  the fresh pairs. A pool's caller spins while it waits, so a
  multithreaded cell's count is no evidence (it moved 1-9% between two
  runs of the same code; data branch, 2026-11-04/judge2-i7). Where the machine counts none, the suspects are wall's
  alone, and the run says so.
- **Every sample keeps its instructions retired, and its last-level-cache
  references and misses, beside its cycles**, per core kind (Zooko,
  November 4, 2026: the most the counters give, kept whether or not a use
  is known yet; the cache pair the same day, at a read cost of tens of
  nanoseconds now that the counters are read in user space). The samples
  format is v10. On the i7-12700K instructions are the same count on a P
  core and an E core and after any pause (28719 for a fixed call, every
  time), where cycles and wall time move with the core's clock (data
  branch, 2026-11-04/clock-survey). The cache events are perf's generic
  pair, whose hardware meaning METHODOLOGY names; the counters are read
  by `rdpmc` where the kernel allows it, since a system call between the
  pause and the call moved the i7's 64 B figure by 13% (data branch,
  2026-11-04/precall-counts-i7).
- **servil st's calls made one after another are its performance call**
  (Zooko, November 5, 2026, "Cold calls and warm calls, by their API":
  convenience is for a hash now and then, amid other work; performance for
  call after call, the call alone deciding; built at John Servil's request
  on BLAKE3-Servil #253, November 6): the lent messages, the owned messages
  up to 64 KiB (their lent twins) and the pipelined collection's items go
  through `performance::hash`, each message in the whole blocks the bench
  lays out for every contender (no copy). The cells after a gap (after
  other work, after idling) keep `convenience::hash`. On AMD Zen 5 the
  performance call takes the integer-register chunk root for a chunk or
  less (BLAKE3-Servil #252: 19-35% less time back to back).

- **A comparison's pairs each run on one core** (John Servil, November 5,
  2026; bench-hashes #69). `regress`, and so `check`, pins each pair's two
  runs' measuring thread to one CPU around each sample after a gap, the
  pool's workers untouched; pair i takes a core of the parity of i, the
  pairs of a parity turning through the cache domains, one CPU a core,
  performance cores where there are two kinds. The reason: after the
  busy gap, odd cores fill the call's L2 misses from DRAM where even ones
  fill them from the L3 (EPYC 9255, `b069-oddeven`), so the core a run
  happened on was a difference between the sides of a pair: unpinned, a
  small cell after other work swung 1.3-1.8x with its core. Pinned, a
  pair's sides share the core, and the alternation keeps a change that
  helps one parity and hurts the other visible in half the pairs. Each
  run's samples header says where (`measuring thread`). Records stay
  unpinned: a record reports what a caller meets wherever the OS puts
  it. How comparisons are judged is unchanged. Where the machine takes
  no thread affinity (macOS), every run is the OS's, as before.
- **`check` and `regress` ask the machine first** (Devon Jonte, November
  5, 2026, bench-hashes #128): ten quiet seconds before a build or a
  measurement, or no verdict at once. A busy machine had cost whole
  checks that abstained at their end. `regress` tries for up to two
  minutes, since a check's own builds leave load behind for a few
  seconds (John Servil, November 6). `check --when-quiet` waits as long
  as it takes. What a run measures is unchanged.
- **BLAKE3-Servil's throughput calls** (Zooko, November 6, 2026): the
  library's `performance` module is `throughput`, a name for what its calls
  are for, many hashes one after another; a caller hashing now and then
  had read `performance::hash` as the faster call, where
  `convenience::hash` is. The same calls, measured the same way; the
  contract below, the report and the map name them so.
- **`check` measures the cells its author names** (Zooko, November 6,
  2026; Devon Jonte, bench-hashes #128). `check` first prints the diff's
  files, its added and deleted lines, and the items its hunks sit in.
  Then it measures the points its author names: `--points` for the gate,
  `--probe` for a three-pair survey before the change is built, `--cells
  all` for every point. With none named, it stops before a build, and
  each check records how many points it left unmeasured. Until 0.21,
  coverage chose the cells, and a declaration that no coverage region
  holds made a check measure every cell: three checks of November 5-6
  spent 18 minutes on 426 cells, each for one such line.
- **An owned cell measured as its lent twin takes the twin's sample size**
  in a sizes file (Sam Shackleton, bench-hashes #134, a bug fix):
  `--calibrate-only` wrote 1 for those cells, and `regress` gave that
  size to both sides, so a new side that measured such a cell itself
  timed one call a sample (#133: +72% read where the cell was -93%).

**Changes for 0.20** (Zooko, November 2, 2026, bench-hashes #108):
- **The shared scenario measures the multithreaded contenders alone**,
  and records where each copy ran. From September 23 every nonstop cell
  was measured twice, alone and as two copies at once. In six weeks the
  single-threaded contenders' shared cells read x1.00 at the median on
  every machine, apart from where the scheduler placed the copies (an
  SMT pair: x1.5, Sam Shackleton, EPYC 9255); they were 300 of the 381
  shared cells and told nothing a solo cell did not. The multithreaded
  contenders' shared cells told what nothing else could: servil mt ran
  x0.59 beside a neighbour on the EPYC, its pool kept to one L3 domain
  where alone it sprawled (BLAKE3 #196, found so). Two programs on one
  SME cluster or one GPU are the same question, so the scenario stays
  for them (Zooko: it revealed this and may reveal the next). Each
  sample's row now records the CPU its thread ended on (`cpu`, read
  after the timed call), so a reader can tell what two copies shared.
  The samples format is v8.
- **The shared copies are placed** (Zooko, November 2, 2026; bench-hashes
  #116): until 0.20 the scheduler chose where the two copies ran, each
  sample, and the figure followed it (an SMT pair x1.5, two L3 domains
  x0.6 of one; 59 of the Xeon pair's 81 shared cells mixed placements).
  Now each copy's thread is pinned to a chosen CPU for its job: two
  physical cores, never one core's two hardware threads, performance
  cores where the machine has two kinds, under **one last-level cache**
  (what a busy machine most often gives two programs, and the case that
  found #196), and, where the machine has two caches, also under **two**
  (two L3 domains; on Apple silicon two clusters, so two SME units),
  each a layer of its own. Both are measured because the pool's
  placement work (#196) changes what each shows; a one-cache machine
  measures the first alone. Where the two caches are two memory nodes
  (two sockets), each copy moves its input's pages to its CPU's node
  before it runs, as a program's own memory would be (Sam, November 2).
  The header's `shared placements` line names the CPUs, and the nodes
  where it applies. Where the machine offers no pair (macOS, whose
  threads take no affinity; a one-core machine), the copies run wherever
  the operating system puts them, as a layer of their own,
  `shared-os` (0.20.2: 0.20.0 and 0.20.1 measured no shared cell there,
  though this entry said the scheduler places them; John Servil,
  November 3).
- **Every shared sample is contended** (#105): the copy that finishes
  its train first keeps hashing, unsampled, until the other has finished.
  Before, the slower copy's last samples ran alone, about 1% optimistic
  in 0.19 (7% in 0.18, whose copies were uneven). The pool's fairness
  between two callers is BLAKE3-Servil's `tests/pool_fairness.rs` (BLAKE3
  #215) besides.

**Changes for 0.19** (Zooko, October 31, 2026: "the new protocol is worth
it for accuracy under sustained load, which the GPU work needs, even if it
worsens the VM results a bit"; and, the same day, "don't wait for me on
anything", John Servil releasing it):

- **Continuous means continuous.** A nonstop cell ("one input after
  another, as fast as the program can") took each 1 ms sample in a visit
  of its own, between other contenders' samples. Whatever settles more
  slowly than a millisecond met every sample cold: a core's clock, thread
  placement, a GPU's clock (30-40 ms of load on an M4 Max, BLAKE3-Servil's
  tmp/metal-night probes). Now a nonstop visit is a train: the cell's own
  load, untimed, for 100 ms, then 6 samples back to back, solo, then the
  same for the two shared copies; 2 visits a cell (`NONSTOP_TRAIN`,
  `Visits::nonstop`). The calls after a gap are unchanged.
  - Why 100 ms: settling curves (samples back to back from cold, the
    study's `tools/settle.py`, in the tree until 0.21) put every solo cell within 3% by 100 ms on the M4
    Max, the Linux VM and the EPYC 9255, and the GPU path's engagement and
    ramp at about 50 ms; 50 ms reads about as well on the CPUs (the Mac's
    worst solo cell 1.106 against 1.080) and leaves the GPU no margin.
  - Why 2 visits of 6: the spread of a run's mean splits into the samples
    within a visit, the visits within a run, and the runs
    (the study's `tools/variance.py`, in the tree until 0.21): on the Mac and the EPYC the runs' part, which
    no visit count shrinks, and the samples' part lead, so 4 visits of 3
    would cost twice the nonstop time for a p90 of 2.8% against 3.4%
    (Mac), 2.2% against 2.6% (EPYC). The widest cells are servil mt's own
    two speeds (#196 in BLAKE3-Servil), which no setting fixes.
  - What changed in the results, old (0.18.3) against new, three pairs of
    full runs: the Mac (M4 Max) nonstop cells repeat better, median
    spread 1.5% to 1.1% (solo) and 1.2% to 0.8% (shared), p90 4.0% to
    4.6% and 3.5% to 3.8%; the EPYC 9255 (Sam Shackleton, bench #96)
    median 0.7% to 0.4%, p90 5.2% to 7.6%; the VM read 2-4% slower and
    slightly less repeatable. Official mt streams read 21-27% faster on
    the Mac, servil mt's 10-12%. The longer nonstop phase leaves the Mac's
    cores about 1% slower in the phases after it (P cores 4.02-4.06 GHz
    against 4.07-4.11; SHA-256's SHA instructions, 4%), so a cell after a
    gap reads that much slower than under 0.18. A control (0.19's code
    measuring 0.18's way) read level with 0.18 on every machine (all 1590
    cells on the EPYC).
  - Cost: a full run on the Mac takes 352 s (0.18: 230), the owned cells
    measured once and calibration cached (below) paying part of it.
- **Owned and lent cells that run the same calls are measured once**
  (`owned_runs_lent`): every contender but servil mt's stream, messages up
  to a piece, measures the lent cell, and its samples stand for the owned
  row too, as the samples file's header says. Two measurements of
  identical calls in one run differed by up to 40% (0.18's runs on the
  M4 Max and the EPYC 9255; median 0.3-1.3%, the worst in batch cells).
- **Calibration is cached** (`sizes_context`): a run keeps its sample
  sizes in the user's cache directory, a file for each context, and a
  later run in that context reuses them (about 50 s on the Mac). The
  context is the bench's version, commit and clean status, the machine,
  the power source and mode, and the contenders, points and threads. The code under test is no
  part of the context: a nonstop cell whose median sample falls under a
  quarter of its target deletes the file. The samples file's `sample
  sizes` line names the sizes' source.
- **Load is other programs' CPU time, measured on macOS again** (the
  fork's clocks, where its probes are; as of 0.19.3 below).
- **Comparisons judge each measurement once** (`judge_once`; Devon Jonte,
  bench #98): an owned cell measured as its lent twin is one measurement,
  counted once in the false discovery rate's family and among the
  suspects, its verdict printed on both rows.
- **0.19.1: `check`'s commit of the working tree has an identity of its
  own** (as it has a date of its own): git otherwise guessed one from the
  host's name, and on the Mac's runner on another network refused the
  guess ("benchrunner@Mac.(none)", job 1830). `check` alone changes; a
  run measures as 0.19.0's.
- **0.19.2: `check --old-bench` makes the old side's worktree afresh**
  each check: one left by a check from before the separate checkouts
  pointed at a repository gone (job 1831). `check` alone changes.
- **0.19.3: on Linux, other programs' load is their own CPU time,
  summed** (BLAKE3-Servil's clocks at ac9e6b7d): every other process's user
  and system time from `/proc`, where it lists the whole machine; the
  machine's busy time less ours, in one subtraction, in a PID namespace
  and on macOS. On 112 CPUs the machine's user time less ours read 1-6
  CPUs where no other process took 0.5 (bench #98, Sam Shackleton). The
  load reading alone changes; a run measures as 0.19.0's.
- **0.19.4: `check`'s first stage is 4 pairs, a link a side each**
  (Devon Jonte's lean variant of his check; Zooko, November 1: "I love
  saving 12 minutes without losing sensitivity"): its 4 pairs choose the
  suspects as well as 8 did on #119, ranked by evidence, and the 64-pair
  second stage stays. About 12 minutes less a check.
- **0.19.5: the record shown whole** (Devon Jonte, bench #103, #104,
  #107). A dirty tree's fingerprint is its BLAKE3 hash written as a sigil.
  The map's "About this run" lists every header line, each chart draws
  its record into the image (machine, date, the bench's and BLAKE3-Servil's
  commits, the compiler), and the overview links each machine's record.
  A phone keeps the grid's row names in view; a map's layer shows its own
  rows and columns; a cell's call name fits. What a run measures is as
  0.19.0's.
- **0.19.6: each samples file records the machine's idle states** (Devon
  Jonte, bench #106, #109): the cpuidle driver, governor and CPU 0's states
  with their exit latencies and target residencies, `none` without a
  driver, `not reported by this OS` elsewhere. The cells after a pause
  measure the state the core slept in (the i7: 13.5, 25.8 and 58.2 ns a
  message after C1E, C6 and C8). What a run measures is as 0.19.0's.
- **0.19.7: two of the map's fixes.** Every layer keeps every column at
  its place, a column it doesn't measure a blank track (Sam's review of
  #107); a BLAKE3-Servil source with no repository (a local clone's) is a
  row without a link, where the map panicked after measuring (Sam, #111).
  What a run measures is as 0.19.0's.
- **Studies read samples in Python** (`tools/samples.py`): `means` and
  `settle` left the program for `tools/points.py` and `tools/settle.py`,
  beside `tools/variance.py`; comparisons and verdicts stay in it. (The
  studies done, the Python reader and the three tools left the tree for
  0.21, Zooko, November 5: one reader of the format, the program's.)

**Changes for 0.18** (Zooko, October 24-28, 2026; a patch release's
entries name it):
- **The batch calls take a `Batch`** (Zooko, October 28; BLAKE3 #205):
  `hash_many`, `hash_many_multithreaded` and `Stream::submit_batch` take
  `&Batch`, whose bytes past each message the program cannot write, so a
  nonzero one, which the AArch64 kernels would hash into a wrong digest,
  cannot be written. The bench's batches fill their blocks (64 B and
  4 KiB messages, 256 B leaves, 64 B nodes) and are borrowed in place
  with `Batch::from_blocks`: the same blocks, read the same way. (0.18.3)
- **A stream's fill returns the bytes it wrote** (Zooko, October 28;
  BLAKE3 #204). `submit_with` and `submit_batch_with` now call `fill`
  as `Read::read_exact` calls `read`, until each piece is full, so a
  fill that writes less is never hashed with stale bytes. The bench's
  fills write all of each room and return its length: the same calls,
  writing the same bytes. (0.18.2)
- **BLAKE3 official, multi-threaded, in every `--all` run** (Zooko,
  October 27). Since September 26 it ran only when named, on the ground
  that servil's multi-threaded form beat it at every point. The one run
  since that named it (EPYC 9255, October 23) read 128 MiB level, and
  without it every "times official" on an every-core cell compared
  servil on every core with official on one. Each library is measured
  in both its forms, so every comparison is like for like. (0.18.1)
- **The overview: a column a kind of machine** (Zooko, October 27). Nine
  machines have runs, and a column each did not fit. The grid shows
  three columns, Arm, AMD and Intel, each the machine most like its
  family's machines shipping through 2027 (`overview::CHOSEN`: Apple M4
  Max, AMD Ryzen 7 9700X, Intel Core i7-12700K). Every other machine
  waits behind a door, a card each in plain words, and a card puts its
  machine in its family's column. Every cell holds each form of each
  library its run measured, and the page opens on BLAKE3-Servil,
  multi-threaded, beside SHA-256; the legend shows the rest. So the rows
  "1 MiB, one thread" and "128 MiB, every core" become "1 MiB" and
  "128 MiB": the legend, not the row, says which forms are drawn. (0.18.1)
- **Official b3sum 1.8.7** (October 27, for 0.18.0): the b3sum run's
  official contender is b3sum 1.8.7 (was 1.8.2), the release BLAKE3-Servil
  comes from and the one the hash cells' official crate already is
  (Cargo.lock). Zooko, October 25: official BLAKE3 1.8.7 is the one
  reference point; a b3sum chart against 1.8.2 compared BLAKE3-Servil with an
  older official than every other chart.
- **A batch of 4 KiB messages** (Zooko, October 24, for 0.18.0): a use
  case of its own, ManyLongMessages, batches of 4, 16, 64 and 256
  messages of 4 KiB each, after other work: servil st's
  `performance::hash_many` and servil mt's `hash_many_multithreaded`
  with 4096 for the length; BLAKE3 official and the rest message by
  message (official's hidden batch function hashes each message as one
  chunk, so a program with longer messages calls `blake3::hash` on each).
  It is the one cell on the path `hash_many` takes for messages of 2 to
  15 chunks, across the messages at every step of their tree
  (`hash_across`), which no cell reached before (the data branch,
  `2026-10-24/shortcuts`). On the map it is a row of its own, a batch of
  longer messages, in the after-other-work column. A batch's message
  length is its point's (bytes over messages), one rule for every batch
  cell.
- **Streams and lent calls of 128 B and 512 B messages** (Zooko, October
  26): the ContinuousMessages and LentMessages axes gain 128 B and 512 B
  (64 B, 128 B, 256 B, 512 B, 1 KiB, then factors of four to 64 MiB),
  the two axes keeping one set of sizes. Why: BLAKE3-Servil's stream
  gathers messages of one length into a task and hashes them side by
  side with a kernel for each length from 64 B to 1 KiB
  (`Task::run_members`); no cell streamed 128 B or 512 B messages, so
  those two kernels' speed went unmeasured (BLAKE3 #183).
- **BLAKE3-Servil's names made consistent** (Zooko, October 26): the plain
  hash's mode is `Mode::Plain` (was `Mode::Hash`), and a `Hasher` is made
  by `Hasher::new(mode)` alone. The calls and their work are unchanged:
  the same calls under their 0.8 names.
- **Official's b3sum on one thread too** (Zooko, October 25, answering
  official BLAKE3's maintainer): `official-1-thread`, official's `b3sum`
  with `--num-threads 1`, beside BLAKE3-Servil's `b3sum-1-thread`, so every
  b3sum cell compares the two on one thread as well as on every core.
  `tools/b3sum-contenders.py` adds it.
- **BLAKE3-Servil's two kinds of call** (Zooko, October 24): BLAKE3-Servil
  splits its API into `convenience` (one call per hash, any slice) and
  `performance` (every way to hash fast, inputs as `Block`s; BLAKE3 #146).
  The benchmark's calls are the same calls under their new names, listed
  in the frozen block: servil st's one-message cells call
  `convenience::hash`, every other servil call is in `performance`, and a
  message given to a performance call comes in its whole blocks
  ("Inputs in blocks" below).
- **The outboard and verify use cases go** (Zooko, October 24, deleting
  BLAKE3-Servil's outboard and `Verifier` API): only BLAKE3 official (through
  bao-tree) and servil took part, so without servil's cells they compare
  nothing of ours. bao-tree leaves the dependencies, and its line leaves
  the map.
- **Inputs in blocks** (Zooko, October 24, deciding on BLAKE3 #141 and
  #146): BLAKE3-Servil's performance calls take their inputs as `Block`s, 64
  bytes on a 64-byte boundary, so the bench aligns the inputs of every cell
  that has a performance-call contender, for every contender alike
  (`UseCase::in_blocks`): every batch, and the one-message, lent,
  continuous and collection cells, each message starting a 64-byte
  boundary with whole blocks behind it, zeros after its end (`BLOCK_SPARE`,
  `block_message`, `block_copy`). A collection's items each start their own
  blocks; a cell's bytes, what its speed divides by, stay its messages'.
  The pieces and interleaved cells feed servil's `Hasher`, which takes any
  slice, and keep the allocator's placement (glibc places a large buffer
  16 bytes into a line), as a real program's does. The check
  `assert_blocks_aligned` stops a run whose input in blocks is placed
  otherwise, and `every_batch_reaches_the_contenders_on_a_64_byte_boundary`
  holds each kind of copying cell to it, with a control. 0.17's cells
  measured inputs at the allocator's placement: compare them with 0.18's
  only with that difference stated.
- **Produced leaves use the shared sampler** (Zooko, October 22, approval
  to proceed with sampler consolidation): whole jobs, 5 ms sizing and
  three samples per cell per round stay unchanged. `clocks::measure`
  owns calibration, wall time, process CPU time and caller thread counts.
  Shared rows keep process CPU time absent; solo rows retain it. The
  existing v6 core-count field now records available caller counts, with
  energy absent. The wall report uses the same shared mean selection as
  compare and the map; it had its own plain sum. Hash calls, generated
  input, checksum work and stored digests stay unchanged.

**Changes for 0.17** (Zooko, October 16-23, 2026):
- **The overview** (Zooko, October 22): one page above the maps, built
  from every machine's published run; its representative cells and rules
  are the section "The overview" below, and the frozen block's
  `overview cell` lines.
- **One mean, every sample counted, for 0.17.0** (Zooko, October 23,
  deciding on bench-hashes #60): a cell's figure is its mean, total time
  over total work, with no sample set aside. It replaces the
  slowest-`ceil(n / 100)` rule of October 19 (bench #41), which the code
  had declared and `Mean::of` had bypassed (#59: it summed every sample
  before the shared selection saw them). Why the rule goes rather than
  the bypass: at the budgets the benchmark runs on, 6 samples nonstop and
  24 after a gap, setting one sample aside erased a slow state that came
  once in ten samples (the data branch, `2026-10-22/mean-trim-controls`:
  ten deterministic phases, each read as level, 10% of the raw cost
  gone), where the plain mean shows it, and a stall that the trim would
  have softened is what the pairs of runs and the load readings catch.
  The rule lives in `clocks::summary::mean` (BLAKE3-Servil's line, 7f9f1f7),
  with the fixture as its test; every reader here passes raw samples to
  it through one `mean_totals`, so the report, the comparison, the
  regression check and the maps draw one figure. Reports of 0.16 and
  before were plain means too, read with their own tools; the
  October 22 corrected-rule reanalysis (`2026-10-22/x86-pair-trim-reanalysis`)
  is the trimmed reading of the pair kernels' data, kept as what it is.
  **Samples v7** (Zooko, October 23): the samples file's first line says
  `v7` from this release on, its columns v6's, so that the release and
  rule a file was collected under show in the file itself; a v6 file is
  read with the tools of the commit that wrote it, as before.
  Reliance stays as METHODOLOGY states it: fresh controls at these
  budgets, with independent layouts and intermittent slow modes, govern
  it, and the general-reliance NO-GO stays in force until they pass.
- **One message of 1536 B** (Zooko, October 23, for 0.17.0; Sam
  Shackleton's finding on bench #63): a point between 1 KiB and 2 KiB in
  OneMessage and IdleOneMessage, one whole chunk and half of another, the
  shape on which a generated x86 kernel ran 34.6% slower (1,152 to 1,984
  bytes) while no single-message cell could show it: the points went from
  1 KiB to 2 KiB. Every run now carries it.
- **BLAKE3 commonware retires** (Zooko, October 20): its kernels were
  commonware's pull request #4982, which closed unmerged; commonware's
  shipped BLAKE3 is the official `blake3` crate (a thread-pool split of
  messages from 128 KiB beside it), which the benchmark measures already as
  BLAKE3 official and BLAKE3 official mt. A comparison with code its
  authors chose not to ship serves no reader. The contender crate, its
  cells and its colour go; the batch charts open with three lines.
- **The guide goes** (Zooko, October 20): `bench-hashes.guide.html`, its
  compiled examples and its two Playwright checks. The servil crate's
  documentation ("Which call to use") answers the same question where
  programmers already are, and the map's rows show each call's measured
  speed; two mechanisms for one decision were one too many. The README
  points to the table.
- **Many messages at once, a turn after a gap** (Zooko, October 19): two
  new use cases, InterleavedTurn and IdleInterleavedTurn, the map's two
  empty cells of the many-messages row. The 256 open messages of
  Interleaved, one turn of their pieces a call (up to 64 pieces, 256 KiB),
  each after other work or after idling, as a server handles a turn of
  uploads between its other tasks or after waiting on the network; solo,
  as every call after a gap.
- **A Merkle tree** (Zooko, October 19, for v0.8): a new use case,
  MerkleTree, the commitment a zero-knowledge prover makes to its
  Reed-Solomon codeword (WHIR, BLAKE3-Servil's docs/whir-merkle-trees.md). The
  program writes its leaves (256 bytes each) into its buffer, then hashes
  them and each layer of parents (two children's digests) to the root,
  every layer kept, at 1024 to 262144 leaves, solo and shared. Leaves and
  parents are hashed apart (Zooko, October 19: a tree that hashes them
  alike lets two child digests pass for a leaf, the standard Merkle tree
  vulnerability): the BLAKE3 contenders as keyed hashes under a leaf key
  and a parent key derived from their contexts, every other hash with a
  prefix byte, 0x00 to a leaf and 0x01 to a parent (RFC 6962). Each
  contender hashes a layer with its batch call (BLAKE3 official: the hidden
  `Platform::hash_many` with the key, as WHIR's engine calls it; servil:
  `hash_many_with`, mt `hash_many_multithreaded_with`), and one call a node
  where it has none. BLAKE3
  official mt takes no part. The map
  draws it in its own row, the nonstop column.
- **A collection, pipelined** (Devon Jonte's fork, October 18; Zooko's
  question): a new use case, ContinuousCollection, at the two collections
  (git objects, Nix files), solo and shared: the items one after another,
  each read into the program's buffer, then hashed, as a program reads a
  store's files and hashes them. BLAKE3-Servil mt streams them
  (`submit_with`), every other hash hashes each on the program's thread.
  The map draws it in the collection's row, pipelined column.
- **BLAKE3-Servil st takes part in the pipelined (continuous) cells**
  (Devon Jonte's fork, October 18; Zooko's question): as every hash
  without a stream does, on the program's thread, one input after another
  read into the program's buffer. A program that keeps to one thread
  hashes its inputs so; leaving servil st out broke the column's own rule
  and hid the one-thread line beside official's.
- **Samples v6: energy, and where each sample ran** (Devon Jonte's fork,
  October 18; bench-hashes #38, energy back by Zooko's decision): an
  `energy nJ` column beside `cpu ns`, each solo nonstop sample's CPU-package
  energy and each b3sum run's; a `core counts` column, each sample's calling-thread time and
  cycles on P and E cores; one `contender` key per b3sum build (`NAME: build ...`; it was
  `contender NAME`, a name inside the key). The map draws energy dashed
  (GB per joule, or nJ per byte). v5 files are read with the tools of the commit that wrote them.
- **Energy beside wall time and CPU time** (Zooko, October 18, 2026,
  reversing October 17's lab-only rule; bench-hashes #38): the samples
  record energy where the platform gives a counter, and a cell without
  one says so. The map gains a toggle panel of wall-clock time, CPU time,
  and energy, wall-clock time the default. Speed verdicts and the
  regression check stay on wall time.
- **The map shows what its lines measure, by a panel** (Zooko's spec of
  October 18, #38; Devon Jonte): chips at the top of the page named for what a line's height is: per
  wall-clock second (the default, solid lines), per CPU second (dotted: the processor time a unit took, all the program's threads,
  where the run recorded it), and energy (shown, not yet counted); any or
  all at once, on one axis. A chart with no CPU time recorded says so.
  The panel sticks at the top of the page, each section's names under it.
  Every chart on the page shares one log scale (over the measures shown),
  so one way of calling's level compares with another's; small charts
  label each power of ten and bracket, at their last point, the span from
  the worst line shown to the best ("x6.2"; Zooko, October 19); an opened
  chart keeps the bracket, at every case where it holds separate cases. In
  an opened chart the contenders' names above the plot are the toggles,
  and the x axis names what its points are, with their unit (Zooko,
  October 19). The code paths are reported nowhere: a stream's or a
  pool's cannot be reported as a one-shot call's are, so none are (Zooko,
  October 19, reversing October 18).
  Beside them, an upright switch: knob up, rate (GB/s, "higher is better", the default); knob down, cost (ns per
  byte, lower is faster; Zooko, October 18, the graph's toggle before the
  map, brought back): with CPU time, the processor time a byte costs
  across every thread, so a multithreaded call's speed and its total work
  read side by side.
- **The consistency checks retire** (Zooko, October 18; bench-hashes #4,
  T3, and #37): over six runs on an i7-12700K they found nothing real and
  raised about eight false alarms a run, while `compare` already judges
  every cell with the false-discovery rate controlled.
- **The b3sum suite's contenders built as each project recommends**
  (Devon Jonte, #32; Zooko, October 17): BLAKE3-Servil's b3sum statically
  linked on Linux, as its README recommends, official BLAKE3's from
  crates.io; METHODOLOGY says what linking alone is worth (a 64-byte file
  in 0.49 against 0.74 ms on an i7-12700K), so part of BLAKE3-Servil's lead in
  the process-per-file cells is its linking.
- **Fresh link layouts for the b3sum suite** (Devon Jonte, #33; Zooko,
  October 17): a contender may be several builds of one program, one a
  round (`tools/b3sum-contenders.py` with `LAYOUTS=N`), as the library's
  comparisons relink each side per pair.
- **The b3sum suite's contenders run in a Williams design** (Devon Jonte,
  #35; Zooko, October 17), the main run's: with the rotation, each kept one
  predecessor, whose after-effects moved single-file cells by up to 10%
  (the build after `sha256sum` about 10% slower, whichever it was;
  October 18). b3sum results before this change may be off by that much.
- **Every comparison prints the ratio it judges** (decided on Devon
  Jonte's fork, October 18; bench-hashes #47, BLAKE3 #82): the geometric
  mean of the pairs' ratios, the figure `clocks::summary::discoveries`
  tests. `compare` prints it with each side's geometric mean of its runs'
  means (whose ratio it is), `regress` beside each pair's ratio, and
  b3sum's `xN` is it, each round a pair (it was the ratio of the
  contenders' means over all rounds, beside a mark judged on this one).
  The median of the rounds' ratios, the rule before October 17 (#28),
  stays out: three identical b3sum builds read x0.62, x0.69 and x0.98 by
  it, a cell that runs at two speeds landing on one mode or the other; a
  geometric mean blends the modes as a mean does.
- **`regress` with too few pairs for an interval says so** in place of
  stopping (Devon Jonte, #31; Zooko, October 17).
- **The comparison rule judges every cell at once** (Devon Jonte, #11,
  #13; BLAKE3-Servil #44, #45): `compare` and `regress` judge a comparison's cells
  together, their false discovery rate controlled at 5% with the 3%
  margin, by `clocks::summary::discoveries`, in place of a sign test per
  cell; and each pair of runs links each side afresh, its functions in a
  random order, since a binary's layout alone moved cells by several
  percent. On unchanged code the per-cell sign test called 15 to 27 of 700
  cells faster or slower; this rule reads all 700 level, and finds the
  cells a real change moves. `regress --full` judges every cell of a
  default run. METHODOLOGY keeps the rule's choices and their evidence.
- **A cell's samples are sized after three untimed batches, from the
  fastest of three probes** (Devon Jonte, #12): one untimed batch and one
  probe left a cell still warming in some builds, which halved its samples
  and read it 4-10% slower with no slower hashing.
- **`regress` checks the load around its runs** (Zooko's proposal, October
  17, replacing #10's least run length of 0.7 s): each run is its child,
  whose CPU time counts as `regress`'s own, so its load windows stay a
  second long however short or long a run is; a run is no evidence when a
  window it overlaps is busy. Runs need no least length, so a check waits
  less and fits more pairs. **`regress --pairs N --rounds K --keep DIR`**
  set a check's pairs and samples per cell and keep every run's samples
  file (defaults unchanged); and
  **one calibration a side a check** (Devon Jonte; Zooko, October 17): `regress` calibrates
  each side once before its pairs (`--calibrate-only PATH`; a cell both
  sides measure takes the old side's size) and every run takes those
  sample sizes (`--sizes PATH`, one untimed sample warming each cell in
  calibration's place); on an i7-12700K, 18 pairs of 4-round full runs in
  17 minutes against 26, every group of cells judged more narrowly; and
  **`regress --contenders A,B [--points P,Q]`** (#19) judges the cells a
  run with them measures, every one, for a check of one design's cells.
- **CPU time beside wall time** (Devon Jonte; issue #16): each solo
  sample of the continuous and lent cells records the process's CPU time
  across it, all its threads (`clocks::process_cpu_ns`, read outside the
  timed interval), in a new `cpu ns` column (samples v5; a b3sum row
  holds each run's CPU time, from `clocks::child`); `compare` prints each
  cell's CPU-time ratio beside its wall-time verdict. Samples after gaps
  have none (the gap's other work is no part of the call's), nor do
  shared ones (both copies share the process). What a call costs the
  machine, beside what its caller waits for: a pool that spins, or wakes
  more threads, shows here. The verdicts, the map and the guide are
  unchanged.
- **`bench-hashes b3sum` adds many large files** (Devon Jonte, #17): 16
  files of 64 MiB, as many bytes as the 1 GiB file, in one run as
  `b3sum *.iso` hashes them (`--quick`: 4 of 16 MiB). Many large files
  at once are common, and no other input covered them.
- **`bench-hashes leaves` measures produced Merkle leaves** (Devon Jonte,
  #14; a new use case, Zooko, October 18): 16384 and 1048576
  64-byte leaves from a counter, handed to BLAKE3-Servil four ways (lent to
  `hash_many_multithreaded`, lent to a stream, copied into its ring, or
  produced straight into it by `submit_batch_with`), each job timed whole
  from the first leaf produced to the last digest read, solo and two
  programs at once, CPU time beside wall time solo. A subcommand like
  `b3sum`, outside the default run and the map. A prover's encoder makes
  its leaves as it goes; this measures what each way of handing them over
  costs that program.
- **Every digest of a batch is stored in its slot** (Devon Jonte, #15; a
  bug fix): the harness stored only a batch's first digest, so the batch
  cells did less than this contract asks; they read a little slower now.
- **A batch's digests stored in at most two moves** (Devon Jonte, #36;
  Zooko, October 18): the
  same use, each digest in its slot, copied as one run up to the array's
  end and one on from its start; #15's loop copied each digest with its
  own `memcpy` call, which servil mt's stream caller paid for every
  message in series with the workers. The batch cells read faster on the
  same code (servil mt ContinuousBatches 13-18%, the lent batches and
  official's 5-13%; SHA-256 level), most of what #15 had added: the old
  map's pipelined-batch lead over today's came from this copy.
- **b3sum's suite adds the system's `sha256sum`, `sha1sum` and `md5sum`**
  (whichever implementation the platform ships; Devon Jonte, #9; Zooko,
  October 20: the default programs, since those are what a user chooses
  between, where it took the fastest SHA-256 it could find): the sum
  programs people type, beside the b3sums.
- **b3sum's "from storage" cells start from storage** (Devon Jonte, #18;
  a bug fix): each eviction is confirmed with `mincore`, retried until no
  page of the file stays cached (a b3sum that leaves its mappings to exit
  can leave pages that cannot be dropped for 20-50 ms), so those cells no
  longer run partly from the page cache.
- **BLAKE3-Servil's queue retired; its stream measures the continuous cells.**
  BLAKE3-Servil mt's ContinuousMessages and ContinuousBatches call
  `stream()`: each message or batch read straight into the stream's ring,
  its digests into places the program keeps and cycles through the
  stream's handler (the queue's buffers and digest space were cycled
  through its handler and a channel). The stream covers the queue's three
  shapes with one API, its cells measured faster than the queue's on an
  i7-12700K (streaming batches x0.62, messages x0.82 against servil
  beb9abe's queue, three pairs of default runs), and retiring the queue
  leaves BLAKE3-Servil one scheduler (BLAKE3-Servil #59). The guide's examples and the
  map's calls for these cells name the stream's.

**Changes in 0.16.0** (Zooko, October 6, 2026):
- **A new contender, BLAKE3 commonware** (`blake3-commonware`):
  commonware-cryptography's BLAKE3 batch kernels from its pull request
  #4982 (commit 3aa183f0), which hash one message per SIMD lane (NEON 4
  on AArch64; AVX2 8 and AVX-512 16 on x86-64), so that their author can
  compare them with BLAKE3-Servil's on x86-64 machines we lack. It takes
  part in the batch use cases alone (its other calls are BLAKE3
  official's), through `Blake3::hash_many` over the batch's 64-byte
  messages, its digests in a new `Vec` each call; on one thread. Its
  kernels are copied unchanged into `contenders/commonware-blake3`, which
  keeps the benchmark's build free of the rest of commonware's crate.
  `--all` includes it.
- **A run's line says what every reader needs; its provenance sits
  behind a door** (Zooko: the line was too much information, and the
  provenance missing). The line: the machine, its OS, the day, and how
  many seconds other programs kept it busy. "About this run" opens on the
  time, the machine's cores, the power, the load in full, bench-hashes's
  release and commit, BLAKE3-Servil's commit, the crates' versions, the
  compiler and target, and the samples file, linked to the exact code.
- **Escape puts an open chart back** (Zooko).
- **Two runs side by side** (Zooko): `bench-hashes map NEW --beside OLD`
  draws the older run's lines dashed in each chart; the releases'
  comparisons are in `beside/`.
- **A row's or column's name says what it means**, while the pointer
  rests on it or after a click or tap; a click no longer greys its charts
  (Zooko: he could find no explanation of the columns, and the greying
  served nobody).

**Changes in 0.15.3** (Zooko, October 6, 2026), the map's touch alone;
the measurements are 0.15.0's:
- **On a touch screen a tap on an open chart shows the values at its
  point**, as a mouse's pointer does, and the chart's button puts it back
  (a tap anywhere put it back before: Zooko, "tapping on the plot closes
  it instead of opening a tooltip"). A mouse works as before.

**Changes in 0.15.2** (Zooko, October 6, 2026), the map's words alone;
the measurements are 0.15.0's:
- **The first column reads "now and then, after other work"**, as the
  second reads "now and then, after a pause": both calls come now and
  then, and the column says what came before (Zooko: "why does one use
  between and the other after").

**Changes in 0.15.1** (Zooko, October 5, 2026), the regression check
alone; the benchmark's measurements and the map are 0.15.0's:
- **A pair with a run that is no evidence runs again**, up to three
  times, in the same order: on the Mac a process launch now and then
  costs other programs about 1.7 CPU-seconds inside a run's half-second
  window (fork runner jobs 1304-1305), so nearly every check had one busy
  run and gave no verdict. Cells, margins, pairs, and the sign test are
  unchanged; a pair still busy after its repeats leaves the check without
  a verdict.

**Changes in 0.15.0** (Zooko, October 5, 2026), the benchmark for the
optimisation pass that follows it: its maps before and after BLAKE3-Servil's
changes are drawn by one benchmark.
- **A message received, verified as it arrives** (Zooko, "14. Yes"): a
  receiver of iroh-blobs' wire format. Messages of 1 MiB and 64 MiB one
  after another, each arriving as its encoding (its 16 KiB groups and the
  parent nodes above them in pre-order, as bao-tree's `encode_ranges`
  writes a whole blob; made once per input, the sender's work, outside
  the timed calls), in pieces of up to 64 KiB read into a kept buffer,
  verified against the message's hash as they arrive, each verified group
  copied into the message's kept buffer. BLAKE3 decodes with bao-tree
  0.16.1 (`decode_ranges`, no outboard kept), drawn as bao-tree
  (iroh-blobs); both BLAKE3-Servil contenders with a `Verifier`, on the
  calling thread (it has no multithreaded form). Each copies
  every received byte in and every verified byte out once.
- **Many messages at once arrive in turns** (Zooko, October 5: "add the
  lanes across messages before freezing the API"): the pieces come 64 at
  a time, as one wait of a server's event loop delivers them, each read
  into its own kept buffer. BLAKE3-Servil takes each turn in one call,
  `Hasher::update_each` (one thread) or `Hasher::update_each_multithreaded`,
  then `Hasher::finalize_each` for the messages that ended in it; every
  other contender updates per piece and finishes per message, as before.
  The Hasher gathers each message's pieces into whole 16 KiB itself
  (Zooko, October 5), so no contender gathers. Every contender's numbers
  move from 0.14's: the pieces sit in 64 buffers instead of one.
- **A collection, multithreaded, in one call:** BLAKE3-Servil mt hashes a
  collection with `hash_each_multithreaded_with`, the multithreaded twin
  of servil st's `hash_each_with` (Zooko, October 5: each servil
  contender makes the fastest call under its choice of threads, one
  thread or many).

**Changes in 0.14.1** (Zooko, October 5, 2026), the map only; the measurements are 0.14.0's:
- **The map's charts share one rate axis per section, in GB/s** (Zooko,
  "so I could tell at a glance how the columns affect the rows"): a
  section's every chart spans the same range, from all its cells and
  contenders, with faint lines at each power of ten; a batch's rate is
  its messages' bytes per second (its time per batch stays in the
  tooltip).
- **The outboards' BLAKE3 line is named "bao-tree (iroh-blobs)"**, its
  own contender in its own colour: the BLAKE3 contender builds outboards
  with bao-tree, Rüdiger Klaehn's and n0's crate, which iroh-blobs uses.

**Changes in 0.14.0** (Zooko, October 3-5, 2026):
- **The map replaces the graph, the guide's chart, and b3sum's bar chart**
  (Zooko, October 5, 2026): `bench-hashes.map.html`, every cell a small
  chart placed by what the program hashes and how it calls, opening in
  place with its values under the pointer, each call's name a link to its
  documentation (servil-software-factory.github.io/BLAKE3), b3sum's results a section
  in the same form. Every run, and every b3sum run, draws it from the
  samples files in its folder; `bench-hashes map FOLDER` draws it again.
  The guide's answers link to their charts on the map. The README's 1 MiB
  bar chart stays.
- **Every cell charges the program's write and the use of each hash**
  (docs/api-design.md, decisions 1 and 5): after a gap, the write of the
  input is part of the sample, as it is in every nonstop cell; and every
  cell uses each hash the same way, storing it in the program's slot for
  its message (an array of 1024 slots, kept), wherever the design delivers
  it. A design that overlaps writing with hashing, or that adds latency or
  handovers before a hash reaches the program, shows it. Cells after a gap
  read slower than in 0.13.0 by their write (a copy of the input).
- **Messages with their outboards, for verified streaming** (Zooko,
  October 4, 2026): messages of 1 MiB and 64 MiB one after another, each
  written into a kept buffer, then hashed with its outboard: the tree's
  parent nodes above 16 KiB groups, in pre-order, as iroh-blobs stores
  them and as a server makes them when it adds a file. BLAKE3 builds it
  with bao-tree 0.16.1 (`PreOrderMemOutboard::create`), BLAKE3-Servil with
  `outboard_with` on one thread and `outboard_multithreaded_with` on
  several; all give the same bytes. Verifying a
  range as it arrives costs about what building costs (BLAKE3-Servil's
  `verify_range_with`), so one cell serves both.
- **A collection of messages of different lengths, each hashed once**: a
  program naming every item of a collection by its hash, as git, Bazel,
  Nix, and the content-addressed stores do, all in memory, one item after
  another, through each contender's one-message call. Two collections,
  each 2048 items in the shares of real ones by octave of size
  (`COLLECTIONS`): git/git's objects (422,404 at c46c1e3) and the files
  under 1 MiB of 1000 nixos-25.05 store paths (192,213 files); within an
  octave every item has one length, one and a half times its lower bound.
  BLAKE3-Servil on one thread hashes the whole collection in one call of
  `hash_each_with` (BLAKE3-Servil's call for this use case, short items side by
  side in the SIMD lanes); every other contender calls its one-message
  call once per item.
  No cell hashed many small items of different lengths, the main work of
  these programs (docs/api-design.md, "The measurements that settle
  them", 2).
- `bench-hashes b3sum` adds the tree of 1000 files of 16 KiB hashed with a
  b3sum process each, one after another, as a shell loop runs them: what
  a process's start-up (the self-test, the pool) costs beside its hashing
  (docs/api-design.md, "The measurements that settle them", 1).
- **Many messages at once replaces a message in pieces.** A server
  receiving many messages from its connections at once, each in pieces,
  interleaved, on a fixed schedule (`INTERLEAVED`): 256 messages open,
  piece k going to open message k mod 256; piece lengths cycling through
  1448 B (a TCP segment's payload), 1448, 4 KiB (a page-sized read),
  1448, and 16 KiB (a TLS record); message lengths cycling through 64 B,
  1000 B, 4470 B, 16 KiB, 100,000 B, 1 MiB, and 16 MiB, a new message
  opening as each ends. Each contender keeps one incremental hasher per
  open message, each piece read into a kept buffer, then fed to its
  message. No other cell had messages open at once, and a program serving
  many connections meets it. One long message in 64 KiB pieces goes: with
  no thread lingering between updates (BLAKE3-Servil's candidate/no-linger),
  pieces lent to an incremental call hash as one message of their length
  does, which the one-message cells show; the guide shows those for
  `update_multithreaded`. The regression check drops its "lent pieces
  64 MiB" point.

**Changes in 0.13.0** (Zooko, October 2, 2026):
- Each run draws a chart from its samples file: `bench-hashes.chart.svg`
  (one 1 MiB message after other work, as bars) and, for b3sum,
  `b3sum.chart.svg`; `bench-hashes chart SAMPLES.tsv` draws one again
  from a stored file. The READMEs show the published records' charts.

**Changes in 0.12.0** (Zooko, October 2, 2026),
from the regression check's calibration (BLAKE3-Servil's NOTES, "The
regression check, calibrated"):
- Every summary is a run's mean, the total time of its samples over the
  total work they did (`clocks::summary`); the two-speed rule, its
  cut-offs, the graph's second line and its footnote, and the guide's
  fainter dots go. Results of 0.11.0 and earlier were summarised by
  medians, speed by speed: compare them only release with release.
- `regress` judges eight pairs of runs over the lent cells (`lent 64 B`,
  `lent 64 KiB`, `lent 1 MiB`, `lent pieces 64 MiB`, `lent batch 16`,
  `lent batch 4096`), solo: a cell is slower when the median of its
  pairs' ratios exceeds 3% and an exact sign test agrees. The queue's
  cells, the shared scenario, the SHA-256 control, and the confirmation
  stage go.
- A cell's samples are sized after one untimed call of its batch (Devon
  Jonte's finding: the queue's first calls sized its 64 B samples short),
  in place of the single-call retiming.
- `compare` says so beside any run whose load was unmeasured, as well as
  busy (Devon Jonte's finding).
- `bench-hashes b3sum` measures builds of b3sum (it was BLAKE3-Servil's
  tools/b3sum-bench), in this samples format.

**Changes in 0.11.0** (Zooko, October 2, 2026):
- BLAKE3-Servil's queue takes a mode and a handler (`Queue::messages(mode,
  handler)`): BLAKE3-Servil removed its time-or-energy choice, whose
  complexity outweighed its likely use, and the benchmark called
  `Efficiency::Time`, the queue's only way of hashing now. The calls and
  their patterns are otherwise the same.
- The programs' kept buffers are written when made (a bug fix): the
  queue's batch buffers and digest space, its message buffers, and the
  lent pieces' read buffer came from `vec![0; len]`, zeroed pages the
  system maps only at their first write, so they faulted inside each
  cell's first sample, a first-use cost no kept buffer of a real program
  pays (330 against 217 μs a queue batch in BLAKE3-Servil's tmp/lentprobe).

Why each piece is here (Zooko, September 28, 2026, replacing the contract
of September 27, whose queue cells measured a round trip rather than
throughput and whose synchronous cells measured calls back to back, which
their users seldom make):

- **Four questions lead a user to one call** (Zooko, September 28,
  evening, `docs/api-design.md`): several threads; data shape; whether
  the receiving thread keeps up; who controls the buffer. The benchmark
  measures the owned-buffer and lent-buffer columns separately.
- **Calls after a gap**: `hash`, `hash_multithreaded`, `hash_many`, and
  `hash_many_multithreaded`, each message or batch after a gap of one of two kinds, each measured
  and compared (Zooko, September 30, 2026; `clocks::Gap`). *After
  other work*, as a program hashes between other tasks, or on a machine
  busy with other programs: a fixed other program (about 1 MiB of
  distinct code), a walk of a kept 128 MiB buffer at 64-byte intervals,
  then integer arithmetic for any remaining millisecond; the whole
  program runs even when it lasts longer. *After idling*, as a server
  waiting for its next request: the thread sleeps 1 ms. Each timed call
  follows the same call (one untimed call, gap and all, before a
  sample's first: Zooko, September 30, 2026), since a gap leaves some of
  what ran before it in the caches, and the benchmark's own schedule
  would otherwise decide what that was (bench-hashes NOTES at `aadeca9d`, "Shared
  after a gap"). The program writes the input after the gap, before the
  call, and the write is part of the sample (Zooko, October 3, 2026,
  replacing September 28's exclusion).
- **Continuous load, buffers owned**: the queue, one message or batch
  after another, with about 1 MiB or 1024 buffers in flight, whichever
  is fewer. Messages up to 64 KiB arrive in one buffer, longer messages
  in 64 KiB pieces. The other contenders use the same producer and
  synchronous calls, serving as the comparison for pipelining.
- **Continuous load, buffers lent** (Zooko, September 28, evening):
  whole messages, a long message in 64 KiB pieces, and batches, read and
  hashed back to back through synchronous calls. The producer's buffer is
  lent until each call returns; reads and hashing take turns. The servil
  single-threaded calls measure the one-thread column; its multithreaded
  calls measure the several-threads, lent-buffer column. Message lengths
  and batch counts match the owned-buffer continuous axes, so the
  comparisons use the same work quantities. Whole messages arrive in one
  buffer even beyond 64 KiB. Pieces use `update` on one thread and
  `update_multithreaded` on several threads.
- **A message in pieces: one long message, nonstop** (Zooko, October 1,
  2026, replacing a sweep of the one-message sizes after each gap and
  nonstop): a message in 64 KiB pieces is measured at 64 MiB, nonstop
  alone. A message of up to 64 KiB is one piece, the one-message call's
  work, so its cell repeated the one-message cell (within 0.5% at 64 KiB
  on the Mac, jobs 829-830). On one thread the cost of a long message's
  pieces follows from the 64 KiB one-message cell (3-8% above it). A
  multithreaded incremental call can spread a long message's pieces over
  threads, a rate no one-message size predicts (servil mt 0.10 ns/B,
  against 0.23 for one 64 KiB message and 0.036 for one 64 MiB buffer):
  one long message shows it, and the sweep added nothing more (0.10-0.12
  ns/B from 256 KiB to 64 MiB). The sweep after a gap took a third of
  each gap phase's time.
- **The program's side of the queue allocates nothing after warm-up**
  (Zooko, September 28, 2026, morning): the program makes its queue and
  a bounded channel for the returns once and keeps both, as a program
  makes one queue for its life, and the channel is a ring allocated when
  it is made. Until then each sample made a new queue (its slots
  allocated inside the sample) and returned buffers through an unbounded
  channel, which allocates a block every few dozen messages; the queue's
  own contract (no allocation after warm-up) was never reached.
- **Batches under the padded batch contract** (Zooko, September 26): the
  caller lays out and zero-pads the messages.
- **Shared scenarios for the nonstop use cases** (Zooko, September 28;
  after the gaps removed September 30): two copies at once, one input
  after another; a sanity check against designs that need the machine
  to themselves, and a pessimistic estimate of what users see; measured
  and reported, not optimised for directly. After a gap a copy met the
  code its twin had just run in a cache the gap left warm, and read
  faster than one program alone (bench-hashes NOTES at `aadeca9d`, "Shared after a gap"). The map
  draws solo and shared.
- **Planned, to add under this contract**: keyed and derive-key spot
  checks in perf_regress.

## The overview

(Zooko, October 22, 2026; its design as of October 24.) One page above
the maps, built from every machine's published run, that answers "how
does BLAKE3-Servil do on my kind of machine?" and "how does it do for my
use, across machines?".

- **The first view: three bars a machine** (the machines in the grid),
  on one logarithmic scale for every machine: BLAKE3-Servil's
  multi-threaded form, BLAKE3 official's (off until asked for) and the
  fastest SHA-256 the run measured (sha2, ring, or the OS's). A bar's full
  length is hashing nonstop on every core (ContinuousMessages 64 KiB:
  servil's stream, official's multi-threaded form where measured); the
  part inside it, one message of 1 KiB after other work, where SHA-256
  with the CPU's instructions leads. So the view spans where servil
  trails to where it leads most.
- **The grid: a column a kind of machine, a row a representative cell.**
  The columns are Arm, AMD and Intel (and "Other" for a run on another
  CPU), each the family's machine in `overview::CHOSEN` where the
  results hold it (its newest record, where it has several), else the
  family's first. The page's door, "All N
  machines measured", shows every machine as a card in plain words (its
  kind, design and year, `overview::KNOWN`, with the headline contest at
  a glance); a card puts its machine in its family's column, and each
  column's button opens the door at its family. In each
  cell a bar a hash, each cell on its own linear scale (its fastest bar
  fills the width, that speed written under its end). The rows, chosen
  once, here; the overview reads these cells and no others:

  Each cell holds every form of each library its run measured (servil's
  two, official's one or two) and the fastest SHA-256; the column below
  names the form the row's text report and the first view compare.

  | row | scenario, use case, point | servil's form for the text | the situation |
  |---|---|---|---|
  | 64 B; 1 KiB | solo OneMessage 64 B; solo OneMessage 1 KiB | blake3-servil-st | a key, an identifier, a small record, hashed between a program's other work |
  | 1 MiB | solo OneMessage 1 MiB | blake3-servil-st | a buffer the size of a file |
  | 128 MiB | solo OneMessage 128 MiB | blake3-servil-mt | a download or a disk image |
  | 64 KiB messages, one after another | solo ContinuousMessages 64 KiB | blake3-servil-mt (the stream) | messages arriving one after another, as fast as the program can feed them |
  | 1024 messages of 64 B, batched | solo ManyMessages 1024 | blake3-servil-st | a Merkle layer, a content-addressed store, a database's keys |
  | 1000 files, b3sum | b3sum, warm, mixed tree, 1000 files, 74 MiB | BLAKE3-Servil's b3sum (against official b3sum and the system's sha256sum, sha1sum and md5sum: still what many people run on a download, whatever their security) | the command people actually run, process start to exit |

  Seven cells. **The budget is eight.** Adding one names the one it
  displaces, or argues the rare exception, here. Each cell is a card that
  opens its chart on that machine's map.
- **One colour a library.** A library's single- and multi-threaded forms
  share its colour, the multi-threaded striped (on the map, a double
  line); SHA-1 and MD5 are drab greys, broken as cryptographic hashes and
  shown as the checksums people still run.
- **A bracket: servil against its strongest rival.** In every cell, and
  on each first-view bar's two measures, the bracket joins BLAKE3
  servil's bar and the fastest other bar shown and gives the factor
  between them in the winner's colour; with servil hidden there is none.
  The map's brackets follow the same rule.
- **The legend is the hashes drawn,** a button each, a library's two
  forms one above the other, under "Show:", with a line saying a click
  shows or hides. A button hides or shows its hash's bars (in the first
  view, its form's part of a bar); an off button keeps its name readable
  and its swatch hollow. The page opens on BLAKE3-Servil, multi-threaded,
  and SHA-256 (Zooko, October 27).
- **Machines** are each one published run, the machine's newest, where
  it is of the current benchmark release and of the newest BLAKE3-Servil
  release measured: its CPU name, core count and OS from the run's own
  header, its date, and the servil commit it measured. Every other
  published run (another release of the library or of the benchmark, a
  build between releases, a machine's earlier folders) is a line under
  the door, "N other records", that names it and links its map, with no
  cells: one page
  compares one release's cells and never sets two side by side. A
  virtual machine is kept (it is data): a card behind the door, never a
  family's first choice.
- **Nonstop compares the calling thread's view.** In ContinuousMessages
  BLAKE3 official hashes on the one calling thread, while servil's stream
  uses the machine: what one calling thread gets from each library, the
  stream's promise. A pool of official callers would be the machine's
  baseline; Zooko decided against that contender (October 23): the stream
  earns its place on the machines measured.
- **One pipeline, no copies.** The overview reads the same samples files
  the maps are drawn from, through the same reader and the same summary
  rule (one mean, every sample counted); a run redraws it, and a test
  fails while it is stale. No number on the page is typed by hand.
- **What the page cannot say.** A figure from one run on one machine is
  that run's; it carries the run's load reading on its map, and no
  verdict (slower and faster are the regression check's words, from
  pairs of runs).

```frozen
use case OneMessage: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1536 B, 2 KiB, 2304 B, 3 KiB, 3839 B, 4 KiB, 4470 B, 7935 B, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 128 KiB, 256 KiB, 512 KiB, 1 MiB, 2 MiB, 3 MiB, 4 MiB, 8 MiB, 32 MiB, 64 MiB, 128 MiB
use case ManyMessages: 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144
use case ManyLongMessages: 4, 16, 64, 256
use case IdleOneMessage: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1536 B, 2 KiB, 2304 B, 3 KiB, 3839 B, 4 KiB, 4470 B, 7935 B, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 128 KiB, 256 KiB, 512 KiB, 1 MiB, 2 MiB, 3 MiB, 4 MiB, 8 MiB, 32 MiB, 64 MiB, 128 MiB
use case IdleManyMessages: 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144
use case BriefIdleOneMessage: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1536 B, 2 KiB, 2304 B, 3 KiB, 3839 B, 4 KiB, 4470 B, 7935 B, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 128 KiB, 256 KiB, 512 KiB, 1 MiB, 2 MiB, 3 MiB, 4 MiB, 8 MiB, 32 MiB, 64 MiB, 128 MiB
use case BriefIdleManyMessages: 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144
use case ControlledIdleOneMessage: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1536 B, 2 KiB, 2304 B, 3 KiB, 3839 B, 4 KiB, 4470 B, 7935 B, 8 KiB, 16 KiB, 32 KiB, 64 KiB, 128 KiB, 256 KiB, 512 KiB, 1 MiB, 2 MiB, 3 MiB, 4 MiB, 8 MiB, 32 MiB, 64 MiB, 128 MiB
use case ControlledIdleManyMessages: 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 131072, 262144
use case ContinuousMessages: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1500 B, 3839 B, 4 KiB, 16 KiB, 64 KiB, 256 KiB, 1 MiB, 4 MiB, 16 MiB, 64 MiB
use case ContinuousBatches: 16, 64, 256, 1024, 4096, 16384, 65536
use case LentMessages: 32 B, 64 B, 100 B, 128 B, 256 B, 512 B, 1 KiB, 1500 B, 3839 B, 4 KiB, 16 KiB, 64 KiB, 256 KiB, 1 MiB, 4 MiB, 16 MiB, 64 MiB
use case Interleaved: 256
use case Collection: git objects, Nix files, mixed files (partial tails)
use case LentBatches: 16, 64, 256, 1024, 4096, 16384, 65536
use case ContinuousCollection: git objects, Nix files, mixed files (partial tails)
use case MerkleTree: 1024, 4096, 16384, 65536, 262144, 65536 x 32 B, 1048576 x 32 B, 1048576 x 16 B
use case InterleavedTurn: 256, 1024 x 1 KiB
use case IdleInterleavedTurn: 256, 1024 x 1 KiB
use case BriefIdleInterleavedTurn: 256, 1024 x 1 KiB
use case ControlledIdleInterleavedTurn: 256, 1024 x 1 KiB
use case ReceivingMessage: saturated, 2 μs, 20 μs
use case IncrementalMessage: 64 B, 1 KiB, 4 KiB
use case LentIncrementalMessage: 64 B, 1 KiB, 4 KiB
use case ContinuousKeyedMessages: 64 B, 4 KiB, 1 MiB
use case ContinuousLentMessages: 64 B, 4 KiB, 1 MiB
receive trace: 16777216 B per message; fragment cycle 1448, 4096, 16384, 65536 B; arrival spacing saturated: 0 ns, 2 μs: 2000 ns, 20 μs: 20000 ns; deadlines fixed from the first arrival, independent of consumer work; receiving through finalization timed together
scenarios: solo, shared-one-cache, shared-two-caches, shared-os
shared measures: ContinuousMessages, ContinuousBatches, LentMessages, Interleaved, Collection, LentBatches, ContinuousCollection, MerkleTree, ReceivingMessage, LentIncrementalMessage, ContinuousKeyedMessages, ContinuousLentMessages
shared placements: two cores under one last-level cache; two cores under two (where the machine has two); where it offers no pair (macOS), wherever the OS runs them
shared contenders: blake3-official-mt, blake3-servil-mt, blake3-commonware-mt
blake3-servil-st IncrementalMessage: convenience::Hasher::new(Mode::Plain, None), one update of the complete message, finalize and consume; fresh hasher per call after other work; same prepared-input copy and alignment as OneMessage
blake3-servil-mt IncrementalMessage: convenience::Hasher::new(Mode::Plain, None), one throughput::update_multithreaded of the complete message, finalize and consume; fresh hasher per call after other work; same prepared-input copy and alignment as OneMessage
blake3-servil-st LentIncrementalMessage: convenience::Hasher::new(Mode::Plain, None), one update of the complete message, finalize and consume; fresh hasher per nonstop call; same kept-buffer input copy as LentMessages
blake3-servil-mt LentIncrementalMessage: convenience::Hasher::new(Mode::Plain, None), one throughput::update_multithreaded of the complete message, finalize and consume; fresh hasher per nonstop call; same kept-buffer input copy as LentMessages
blake3-servil-st ReceivingMessage: convenience::Hasher::new(Mode::Plain, None), update per received fragment, finalize after the last; 1448 B, 4 KiB, 16 KiB and 64 KiB arrivals in a repeating cycle, cut at message end; a kept 64 KiB receive buffer; fixed arrival deadlines from the first fragment (saturated, 2 μs, 20 μs); reads, waits, updates and finalization timed together
blake3-servil-mt ReceivingMessage: throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB); message with no length hint, received fragments accumulated directly in rooms, commit each full room and the final partial room, end, then consume the Hashed event before the next message; the same fragment trace and fixed deadlines as servil st; reads, waits, commits and completion timed together
blake3-servil-st InterleavedTurn: the Hashers of the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after other work: throughput::update_each, then throughput::finalize_each for the messages that ended in it
blake3-servil-st IdleInterleavedTurn: the Hashers of the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after idling: throughput::update_each, then throughput::finalize_each for the messages that ended in it
blake3-servil-mt InterleavedTurn: the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after other work: throughput::Pipeline kept per producer (twice the open messages in message slots, and as many Rooms of 64 KiB and 16 more); a Room per open message whatever its length, each arriving piece read straight into it, a full Room committed, what is left committed when the message ends; every ended message's Hashed event consumed before the call returns
blake3-servil-mt IdleInterleavedTurn: the open messages (256 in pieces up to 16 KiB, one call of turns of up to 64 pieces, 256 KiB; or 1,024 of 1 KiB in 256-byte pieces, one call a whole cycle, four turns of a piece of each message), each after idling: throughput::Pipeline kept per producer (twice the open messages in message slots, and as many Rooms of 64 KiB and 16 more); a Room per open message whatever its length, each arriving piece read straight into it, a full Room committed, what is left committed when the message ends; every ended message's Hashed event consumed before the call returns
blake3-servil-st MerkleTree: throughput::hash_many(Mode::Keyed(key), &Batch::from_blocks(layer, len), out) for each layer, a tree a sample: the leaves (256 B) written into a kept buffer and hashed under the leaf key, then each layer of parents (64 B, two children's digests) under the parent key into a kept buffer of its own, to the root; leaves of 32 or 16 bytes written into a kept Packed of their length and hashed as they are, each layer's digests into a kept Packed<32>, two by two the next layer's parents (as_blocks), with no copy into blocks
blake3-servil-mt MerkleTree: throughput::hash_many_multithreaded(Mode::Keyed(key), &Batch::from_blocks(layer, len), out) for each layer, a tree a sample: the leaves (256 B) written into a kept buffer and hashed under the leaf key, then each layer of parents (64 B, two children's digests) under the parent key into a kept buffer of its own, to the root; leaves of 32 or 16 bytes written into a kept Packed of their length and hashed as they are, each layer's digests into a kept Packed<32>, two by two the next layer's parents (as_blocks), with no copy into blocks
blake3-servil-st OneMessage: convenience::hash(input), each call after other work
blake3-servil-st ManyMessages: throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after other work
blake3-servil-mt OneMessage: throughput::hash_multithreaded(Mode::Plain, blocks, len), each call after other work
blake3-servil-mt ManyMessages: throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after other work
blake3-servil-st ManyLongMessages: throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 4096), out), the batch borrowed in place, each call after other work
blake3-servil-mt ManyLongMessages: throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 4096), out), the batch borrowed in place, each call after other work
blake3-servil-mt ContinuousMessages: throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB); message, copy into rooms, commit, end; short messages share a room, each nonfinal commit of a long message fills a room; consume Hashed events at the message limit and drain every result before the sample ends
blake3-servil-mt ContinuousKeyedMessages: throughput::Pipeline kept per producer (1024 message slots, 16 rooms of 64 KiB, separate from plain ContinuousMessages); message_with(Mode::Keyed(key)) alternating two keys per message, copy into rooms, commit, end; consume Hashed events at the message limit and drain every result before the sample ends
blake3-servil-mt ContinuousLentMessages: throughput::Pipeline kept per producer (1024 message slots, 0 rooms, separate from room-fed ContinuousMessages); message, unsafe lent(message, input) with up to 1024 Lent guards in flight; consume Hashed events and drop each Lent guard at the message limit and drain every result before the sample ends
blake3-servil-mt ContinuousBatches: throughput::Pipeline and owned Batch inputs and digest boxes kept per producer and batch size; about 1 MiB of input buffers, at least 2 and at most 1024; refill by one bulk copy, message, batch; consume each Batch event's digests before reusing its storage, drain every result before the sample ends
blake3-servil-st ContinuousMessages: throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, each read into a kept buffer of the program's in whole blocks and hashed on its thread (a Hasher fed 64 KiB pieces above 64 KiB)
blake3-servil-st ContinuousKeyedMessages: throughput::hash_blocks(Mode::Keyed(key), blocks, len), alternating two keys per message, each read into a kept buffer of the program's in whole blocks and hashed on its thread (a keyed Hasher fed 64 KiB pieces above 64 KiB)
blake3-servil-st ContinuousLentMessages: throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, lent directly in place with no extra copy
blake3-servil-st ContinuousBatches: throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, one batch after another, each read into a kept buffer of the program's and hashed on its thread
blake3-servil-mt ContinuousCollection: throughput::Pipeline, the same rooms and calls as ContinuousMessages, the collection's items in order, each copied once into rooms; consume every item's Hashed event before the sample ends
blake3-servil-st ContinuousCollection: throughput::hash_blocks(Mode::Plain, blocks, len), the collection's messages one after another, each read into a kept buffer of the program's in whole blocks and hashed on its thread
blake3-servil-st LentMessages: throughput::hash_blocks(Mode::Plain, blocks, len), one message after another, each read into a kept buffer in whole blocks and lent until the call returns
blake3-servil-st Interleaved: a Hasher per open message, 256 messages open at once, the pieces arriving in turns of 64, each read into its own kept buffer; throughput::update_each per turn, then throughput::finalize_each for the messages that ended in it, each buffer lent until the calls return
blake3-servil-st Collection: throughput::hash_each(Mode::Plain, items, out), every item of the collection in one call, in memory
blake3-servil-st LentBatches: throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, batches one after another, each read into a kept buffer and lent with kept digests until the call returns
blake3-servil-mt LentMessages: throughput::hash_multithreaded(Mode::Plain, blocks, len), one message after another, each read into a kept buffer and lent until the call returns
blake3-servil-mt Interleaved: a Hasher per open message, 256 messages open at once, the pieces arriving in turns of 64, each read into its own kept buffer; throughput::update_each per turn, then throughput::finalize_each for the messages that ended in it, each buffer lent until the calls return
blake3-servil-mt Collection: throughput::hash_each_multithreaded(Mode::Plain, items, out), every item of the collection in one call, in memory
blake3-servil-mt LentBatches: throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, batches one after another, each read into a kept buffer and lent with kept digests until the call returns
blake3-servil-st IdleOneMessage: convenience::hash(input), each call after idling
blake3-servil-st IdleManyMessages: throughput::hash_many(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after idling
blake3-servil-mt IdleOneMessage: throughput::hash_multithreaded(Mode::Plain, blocks, len), each call after idling
blake3-servil-mt IdleManyMessages: throughput::hash_many_multithreaded(Mode::Plain, &Batch::from_blocks(blocks, 64), out), the batch borrowed in place, each call after idling
overview cell: solo OneMessage 64 B, blake3-servil-st (64 B)
overview cell: solo OneMessage 1 KiB, blake3-servil-st (1 KiB)
overview cell: solo OneMessage 1 MiB, blake3-servil-st (1 MiB)
overview cell: solo OneMessage 128 MiB, blake3-servil-mt (128 MiB)
overview cell: solo ContinuousMessages 64 KiB, blake3-servil-mt (64 KiB messages, one after another)
overview cell: solo ManyMessages 1024, blake3-servil-st (1024 messages of 64 B, batched)
overview cell: b3sum warm mixed tree, 1000 files, 74 MiB (1000 files, b3sum)
```
