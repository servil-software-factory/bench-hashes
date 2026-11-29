//! Checks of the benchmark's own work, independent of speed: what a timed
//! interval holds besides the hash (zeroing), the realized
//! contender orders, what the output directory shows, and the
//! official crate's batch wrapper.
use super::*;

/// A kept buffer's bytes before its first 64-byte boundary are written
/// once and kept: a message written into it again rewrites nothing there,
/// so the work of each message is the same whatever the buffer's address
/// (bench-hashes #144: rewriting them made the instruction count of one
/// code at 64 B move 4% with the heap's offset).
#[test]
fn a_kept_buffers_lead_bytes_are_written_once() {
    // A buffer whose address is off a 64-byte boundary (a few tries: the
    // allocator places each at its own address).
    let mut tries: Vec<Vec<u8>> = Vec::new();
    let mut buffer = loop {
        let b: Vec<u8> = Vec::with_capacity(64 + BLOCK_SPARE + tries.len());
        if b.as_ptr().align_offset(BLOCK_LEN) != 0 {
            break b;
        }
        tries.push(b);
        assert!(
            tries.len() < 64,
            "the allocator gave 64 buffers on 64-byte boundaries"
        );
    };
    let message = make_input(64);
    let at = block_message(&mut buffer, &message);
    assert!(at > 0 && (buffer.as_ptr() as usize + at) % BLOCK_LEN == 0);
    // Mark the lead bytes, then write the message again: the marks stay.
    buffer[..at].fill(0xa5);
    let again = block_message(&mut buffer, &message);
    assert_eq!(again, at, "the same buffer, the same offset");
    assert!(
        buffer[..at].iter().all(|&b| b == 0xa5),
        "the lead bytes are not written again"
    );
    assert_eq!(&buffer[at..at + 64], &message[..], "the message in place");
}

#[test]
fn batch_digest_storage_survives_a_smaller_cell_without_zeroing() {
    let mut large = take_batch_digests(8192);
    large.fill([0xa5; 32]);
    let address = large.as_ptr();
    keep_batch_digests(large);
    let small = take_batch_digests(16);
    keep_batch_digests(small);
    let large = take_batch_digests(8192);
    assert_eq!(large.as_ptr(), address, "the allocation stays mapped");
    assert!(large.iter().all(|digest| *digest == [0xa5; 32]),
        "switching sizes must preserve the output space, rather than zeroing the larger cell's outputs inside its interval");
    keep_batch_digests(large);
}

#[test]
fn official_batch_wrapper_hashes_each_message_with_plain_api_flags() {
    for messages in [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128, 1024] {
        let input = make_input_seeded(messages * MESSAGE_LEN, 17);
        let expected: Vec<u8> = input
            .chunks_exact(MESSAGE_LEN)
            .flat_map(|message| *blake3::hash(message).as_bytes())
            .collect();
        let mut actual = Vec::new();
        blake3_batch(&input, MESSAGE_LEN, None, 2, |digests| {
            actual.extend_from_slice(digests)
        });
        assert_eq!(
            actual,
            expected.repeat(2),
            "{messages} separate hashes, in input order"
        );
    }
}

/// A point's visits walk its Williams orders in turn, so no order is more
/// than one visit ahead of another, and every row holds only contenders
/// that take part; the count is the use case's, whatever the order count.
#[test]
fn sampled_visits_walk_the_orders_in_turn() {
    for n in 2..=Algorithm::ALL.len() {
        for use_case in UseCase::ALL {
            let orders = participating_orders(&Algorithm::ALL[..n], use_case);
            if orders.is_empty() {
                continue;
            }
            for rounds in [QUICK_ROUNDS, FULL_ROUNDS] {
                for offset in [0, 1, 7, POINT_COUNT - 1] {
                    let mut realized = Vec::new();
                    for round in 0..rounds {
                        if cell_wants_sample(
                            round + offset,
                            rounds,
                            use_case.visits(&TO_MEASURE_SPEED),
                        ) {
                            realized.push(orders[realized.len() % orders.len()].clone());
                        }
                    }
                    assert_eq!(
                        realized.len(),
                        use_case.visits(&TO_MEASURE_SPEED).min(rounds)
                    );
                    let mut counts = vec![0usize; orders.len()];
                    for row in &realized {
                        counts[orders.iter().position(|o| o == row).unwrap()] += 1;
                    }
                    assert!(
                        counts.iter().max().unwrap() - counts.iter().min().unwrap() <= 1,
                        "{use_case:?}, {n} contenders: {counts:?}"
                    );
                    for row in realized {
                        assert!(row.iter().all(|&a| Algorithm::ALL[a].takes_part(use_case)));
                    }
                }
            }
        }
    }
}

#[test]
fn sample_schedule_handles_short_explicit_round_counts() {
    for rounds in 1..=96 {
        for _orders in 1..=18 {
            for offset in [0, 1, 7, 95] {
                let count = (0..rounds)
                    .filter(|r| cell_wants_sample(r + offset, rounds, 12))
                    .count();
                assert_eq!(count, 12.min(rounds));
            }
        }
    }
}

#[test]
fn regress_judges_at_five_percent() {
    assert_eq!(REGRESS_MARGIN_PERMILLE, 50);
}

/// Each digest in its slot, in turn (FROZEN.md's use of each hash): one at a
/// time, a shorter one (SHA-1's 20 bytes), and a run that wraps the array.
#[test]
fn use_digest_stores_each_digest_in_its_slot() {
    let digest = |i: usize| [(i % 251) as u8; 32];
    let start = DIGESTS.with_borrow(|(_, next)| *next);
    use_digest(&digest(start));
    use_digest(&[7u8; 20]);
    let run: Vec<u8> = (start + 2..start + 2 + DIGEST_SLOTS + 5)
        .flat_map(digest)
        .collect();
    use_digest(&run);
    DIGESTS.with_borrow(|(slots, next)| {
        assert_eq!(*next, start + 2 + DIGEST_SLOTS + 5);
        for i in start + 7..*next {
            assert_eq!(slots[i % DIGEST_SLOTS], digest(i), "digest {i}");
        }
    });
}

/// The provenance every samples file's header carries, in order (the main
/// run's, b3sum's and leaves' all write theirs with samples_header): the
/// keys before the run's own.
pub(crate) const PROVENANCE: [&str; 23] = [
    "timestamp",
    "bench-hashes version",
    "bench-hashes source",
    "git commit",
    "git clean status",
    "blake3-servil version",
    "dependency lock",
    "rust compiler",
    "c compiler",
    "rustflags",
    "build target",
    "target features",
    "sample clock",
    "clocks source",
    "cpu type",
    "cpu count",
    "os type",
    "cpu identity",
    "idle states",
    "effective idle states",
    "idle control",
    "shared placements",
    "counts read overhead",
];

/// A samples file's header keys, in order.
pub(crate) fn header_keys(text: &str) -> Vec<&str> {
    text.lines()
        .skip(1)
        .take_while(|line| line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("# ")?.split_once(": ").map(|(k, _)| k))
        .collect()
}

/// samples_header: the provenance, then the run's own keys, then power and
/// load, in the form read_samples takes.
#[test]
fn every_samples_file_names_what_measured_and_where() {
    let machine = machine_metadata();
    let header = samples_header(
        &machine,
        &[
            ("rounds".to_owned(), "3".to_owned()),
            ("contender".to_owned(), "a: /bin/a".to_owned()),
        ],
        &clocks::load::describe(&machine.load),
    );
    let keys = header_keys(&header);
    assert_eq!(&keys[..PROVENANCE.len()], PROVENANCE, "{header}");
    assert_eq!(
        &keys[PROVENANCE.len()..PROVENANCE.len() + 2],
        ["rounds", "contender"],
        "{header}"
    );
    assert!(
        header.starts_with(&format!("{SAMPLES_VERSION}\n"))
            && keys.contains(&"power")
            && keys.contains(&"load"),
        "{header}"
    );
    let path = std::env::temp_dir().join(format!("samples-header-{}.tsv", std::process::id()));
    std::fs::write(&path, format!("{header}{SAMPLES_COLUMNS}\n")).unwrap();
    let file = read_samples(path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    assert!(file
        .headers
        .iter()
        .any(|(k, v)| k == "contender" && v == "a: /bin/a"));
}

/// A pipelined collection hashes every item, in order, each to its own
/// digest: for every contender taking part, the digests it hands on match
/// each item hashed alone (BLAKE3-Servil's stream included).
#[test]
fn a_pipelined_collection_hashes_every_item() {
    blake3_servil::initialize_multithreaded(None);
    for point in &POINTS[UseCase::ContinuousCollection.points()] {
        let input = make_input(input_len(*point));
        let items = items_of(*point, &input);
        let want: Vec<[u8; 32]> = items
            .iter()
            .map(|&(o, l)| *blake3_servil::convenience::hash(&input[o..o + l]).as_bytes())
            .collect();
        for algorithm in [
            Algorithm::Blake3ServilSt,
            Algorithm::Blake3ServilMt,
            Algorithm::Blake3,
        ] {
            let mut got: Vec<[u8; 32]> = Vec::new();
            hash_batch(algorithm, &input, *point, 2, |d| {
                got.push(d.try_into().unwrap())
            });
            assert_eq!(
                got.len(),
                2 * want.len(),
                "{}: every item, each pass",
                algorithm.key()
            );
            assert!(
                got[..want.len()] == want[..] && got[want.len()..] == want[..],
                "{}: {}: each item's digest, in order",
                algorithm.key(),
                point.label
            );
        }
    }
}

#[test]
fn a_merkle_tree_has_the_root_of_its_layers_hashed_node_by_node() {
    blake3_servil::initialize_multithreaded(None);
    /* The root, a node at a time with one plain call each: each leaf as a
     * leaf, then each parent of two children's digests as a parent. */
    fn root(leaves: &[u8], leaf_len: usize, hash: impl Fn(Node, &[u8]) -> Vec<u8>) -> Vec<u8> {
        let mut layer: Vec<Vec<u8>> = leaves
            .chunks(leaf_len)
            .map(|leaf| hash(Node::Leaf, leaf))
            .collect();
        while layer.len() > 1 {
            layer = layer
                .chunks(2)
                .map(|pair| {
                    hash(
                        Node::Parent,
                        &[pair[0].as_slice(), pair[1].as_slice()].concat(),
                    )
                })
                .collect();
        }
        layer.pop().unwrap()
    }
    /* RFC 6962's prefix, then the message, in one buffer. */
    let with = |node: Node, m: &[u8]| [&[node.prefix()][..], m].concat();
    /* The 256-byte-leaf tree, and the packed-leaf trees (32, 16, and 48 bytes). */
    let merkle_points = &POINTS[UseCase::MerkleTree.points()];
    for label in ["1024", "65536 x 32 B", "1048576 x 16 B", "65536 x 48 B"] {
        let point = *merkle_points
            .iter()
            .find(|p| p.label == label)
            .unwrap_or_else(|| panic!("missing MerkleTree point {label}"));
        let leaf_len = point.bytes / point.messages;
        let input = make_input(point.bytes);
        let blake3_root = root(&input, leaf_len, |node, m| {
            blake3::keyed_hash(node.key(), m).as_bytes().to_vec()
        });
        let sha256_root = root(&input, leaf_len, |node, m| {
            Sha256::digest(with(node, m)).to_vec()
        });
        let sha1_root = root(&input, leaf_len, |node, m| {
            sha1_checked::Sha1::try_digest(with(node, m))
                .hash()
                .to_vec()
        });
        let sha3_root = root(&input, leaf_len, |node, m| {
            sha3::Sha3_256::digest(with(node, m)).to_vec()
        });
        for algorithm in Algorithm::ALL
            .into_iter()
            .filter(|a| a.availability().is_ok() && a.takes_part(UseCase::MerkleTree))
        {
            let want = match algorithm {
                Algorithm::Blake3 | Algorithm::Blake3ServilSt | Algorithm::Blake3ServilMt => {
                    &blake3_root
                }
                Algorithm::Sha256
                | Algorithm::Sha256Ring
                | Algorithm::Sha256CommonCrypto
                | Algorithm::Sha256Vg => &sha256_root,
                Algorithm::Sha1Dc => &sha1_root,
                Algorithm::Sha3_256 | Algorithm::Sha3_256Vg => &sha3_root,
                Algorithm::Blake3Rayon => {
                    unreachable!("{} takes no part in a Merkle tree", algorithm.key())
                }
            };
            let mut roots: Vec<Vec<u8>> = Vec::new();
            hash_batch(algorithm, &input, point, 2, |r| roots.push(r.to_vec()));
            assert_eq!(
                roots,
                vec![want.clone(), want.clone()],
                "{}: the root of {} leaves of {leaf_len} B, each tree",
                algorithm.key(),
                point.messages
            );
        }
    }
}

#[test]
fn a_merkle_tree_hashes_leaves_and_parents_apart() {
    blake3_servil::initialize_multithreaded(None);
    /* Two child digests side by side, hashed as a parent and as a leaf:
     * were they equal, the pair would pass for a leaf. */
    let (pair, at) = block_copy(&make_input(64));
    let pair = &pair[at..];
    for algorithm in Algorithm::ALL
        .into_iter()
        .filter(|a| a.availability().is_ok() && a.takes_part(UseCase::MerkleTree))
    {
        let digest = |node| {
            let mut out = Vec::new();
            hash_tree_layer(algorithm, pair, 64, node, |d| out.extend_from_slice(d));
            out
        };
        assert_ne!(
            digest(Node::Leaf),
            digest(Node::Parent),
            "{}: a leaf and a parent of the same bytes",
            algorithm.key()
        );
    }
}

/// The two visit counts, side by side: a run to measure speed and one to
/// check for regressions. A cell after a gap takes more visits in a check,
/// where the noise is; nonstop cells the same in both; both fit a full run.
#[test]
fn visits_follow_what_the_run_is_for() {
    assert_eq!(UseCase::OneMessage.visits(&TO_MEASURE_SPEED), 12);
    assert_eq!(UseCase::OneMessage.visits(&TO_CHECK_FOR_REGRESSIONS), 24);
    assert_eq!(
        UseCase::LentMessages.visits(&TO_MEASURE_SPEED),
        UseCase::LentMessages.visits(&TO_CHECK_FOR_REGRESSIONS)
    );
    for use_case in UseCase::ALL {
        for schedule in [&TO_MEASURE_SPEED, &TO_CHECK_FOR_REGRESSIONS] {
            assert!(use_case.visits(schedule) <= FULL_ROUNDS);
        }
    }
}

/// Every cell whose inputs come in blocks (UseCase::in_blocks) hashes each
/// message's own bytes: the three BLAKE3 contenders' digests equal
/// official BLAKE3's of the message alone, whether a contender gets the
/// message cut from its blocks or, as servil's throughput calls, the
/// blocks and the length. The benchmark checks no digest in a run, so this
/// holds the layouts' lengths (lengths off a block, and a collection's
/// items each in their own blocks).
#[test]
fn every_message_in_blocks_hashes_its_own_bytes() {
    blake3_servil::initialize_multithreaded(None);
    let mut points: Vec<Point> = [1, 63, 64, 65, 1000, 4096, 70_000]
        .into_iter()
        .flat_map(|len| {
            [
                Point::one("", len),
                Point::lent("", len),
                Point::continuous("", len),
            ]
        })
        .collect();
    points.extend_from_slice(&POINTS[UseCase::Collection.points()]);
    for point in points {
        let (copy, at) = block_copy(&make_input(input_len(point)));
        let input = &copy[at..][..input_len(point)];
        let want: Vec<[u8; 32]> = match point.use_case {
            UseCase::Collection => items_of(point, input)
                .iter()
                .map(|&(o, l)| *blake3::hash(&input[o..o + l]).as_bytes())
                .collect(),
            _ => vec![*blake3::hash(&input[..point.bytes]).as_bytes()],
        };
        for algorithm in [
            Algorithm::Blake3ServilSt,
            Algorithm::Blake3ServilMt,
            Algorithm::Blake3,
        ] {
            let mut got: Vec<[u8; 32]> = Vec::new();
            hash_batch(algorithm, input, point, 1, |d| {
                got.push(d.try_into().unwrap())
            });
            assert_eq!(
                got,
                want,
                "{} {:?} {}, {} B",
                algorithm.key(),
                point.use_case,
                point.label,
                point.bytes
            );
        }
    }
}

/// A stopped side's report names the side, its build and how it ended,
/// and quotes its last words without the progress display: the panic of
/// BLAKE3 #302's race, as the old side of #331's gate wrote it.
#[test]
fn a_stopped_sides_report_quotes_its_last_words_without_the_progress() {
    let stderr = "[  0.0s] calibrating…\n\
        [  1.3s] measuring ██████████████░░░░░░░░░░░░░░░░  11/24 rounds ·   2s left · BLAKE3-Servil mt 3.931 ns/B at 16384\n\
        \n\
        thread 'blake3-worker-1' (1028496) panicked at src/stream/receiver.rs:504:29:\n\
        one task takes the published batch job\n\
        note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
    assert_eq!(
        stopped_report(
            "old",
            "target/check/old/bench-hashes-10",
            Some("bench 0bb31ed5186e clean; servil c7936a5f4a8f clean"),
            "signal 6 (SIGABRT)",
            stderr,
            "kept/run-070-old.stderr.txt",
        ),
        "regress: the old side STOPPED: target/check/old/bench-hashes-10 (bench 0bb31ed5186e clean; servil c7936a5f4a8f clean) ended with signal 6 (SIGABRT)\n\
         regress:   thread 'blake3-worker-1' (1028496) panicked at src/stream/receiver.rs:504:29:\n\
         regress:   one task takes the published batch job\n\
         regress: its whole stderr: kept/run-070-old.stderr.txt\n\
         regress: STOPPED: a side's run failed. No speed verdict (exit 3): the failure is the finding.\n"
    );
    // A crash that says nothing, and a build that cannot name itself.
    let silent = stopped_report(
        "new",
        "exe",
        None,
        "signal 11 (SIGSEGV)",
        "[  0.0s] calibrating…\n",
        "r",
    );
    assert!(
        silent.starts_with("regress: the new side STOPPED: exe ended with signal 11 (SIGSEGV)\nregress:   it wrote nothing to stderr beside its progress\n"),
        "{silent}"
    );
    // A long stderr: its last twelve lines.
    let long: String = (0..30).map(|i| format!("line {i}\n")).collect();
    let report = stopped_report("old", "exe", None, "exit code 101", &long, "r");
    assert!(
        !report.contains("line 17\n")
            && report.contains("line 18\n")
            && report.contains("line 29\n"),
        "{report}"
    );
}

#[test]
fn packed_48_merkle_cells_parse_and_have_distinct_identities() {
    let (algs, pts, cells) =
        parse_cells("blake3-servil-st|merkle 65536 x 48 B;blake3-servil-mt|merkle 1048576 x 48 B");
    assert_eq!(
        algs,
        vec![Algorithm::Blake3ServilSt, Algorithm::Blake3ServilMt]
    );
    assert_eq!(pts.len(), 2);
    let p64k = POINTS[pts[0]];
    let p1m = POINTS[pts[1]];
    assert_eq!(p64k.label, "65536 x 48 B");
    assert_eq!(p64k.messages, 1 << 16);
    assert_eq!(p64k.bytes, (1 << 16) * 48);
    assert_eq!(p1m.label, "1048576 x 48 B");
    assert_eq!(p1m.messages, 1 << 20);
    assert_eq!(p1m.bytes, (1 << 20) * 48);
    assert!(cells.contains(&(Algorithm::Blake3ServilSt, pts[0])));
    assert!(cells.contains(&(Algorithm::Blake3ServilMt, pts[1])));

    // Every MerkleTree point has a distinct label and resolves uniquely by CLI name.
    let mut labels = std::collections::BTreeSet::new();
    let mut indices = std::collections::BTreeSet::new();
    for (offset, p) in POINTS[UseCase::MerkleTree.points()].iter().enumerate() {
        assert!(
            labels.insert(p.label),
            "duplicate MerkleTree label {}",
            p.label
        );
        let idx = point_named(&format!("merkle {}", p.label));
        assert_eq!(idx, UseCase::MerkleTree.points().start + offset);
        assert!(indices.insert(idx), "duplicate CLI index for {}", p.label);
    }
    assert_eq!(labels.len(), MERKLE_COUNT);
}

#[test]
fn hash_merkle_routes_48_byte_leaves_through_kept_packed48_storage() {
    blake3_servil::initialize();
    PACKED48.with(|kept| kept.borrow_mut().clear());
    let point = Point::merkle_leaves("64 x 48 B", 64, 48);
    let input = make_input(point.bytes);

    // Calling outer hash_merkle must dispatch to Packed<48> and populate PACKED48.
    let mut first_root = Vec::new();
    hash_merkle(Algorithm::Blake3ServilSt, &input, point, 1, |r| {
        first_root = r.to_vec()
    });
    let cached_ptr = PACKED48.with(|kept| {
        let kept = kept.borrow();
        assert_eq!(kept.len(), 1, "outer hash_merkle must populate PACKED48");
        assert_eq!(kept[0].len(), 64);
        kept[0].as_ptr()
    });

    // A second call reuses the same PACKED48 backing allocation and matches the root.
    let mut second_root = Vec::new();
    hash_merkle(Algorithm::Blake3ServilSt, &input, point, 1, |r| {
        second_root = r.to_vec()
    });
    assert_eq!(second_root, first_root);
    PACKED48.with(|kept| {
        let kept = kept.borrow();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            kept[0].as_ptr(),
            cached_ptr,
            "PACKED48 storage should be reused"
        );
    });
}

#[test]
#[should_panic(expected = "unsupported packed Merkle leaf length 24")]
fn hash_merkle_packed_panics_on_unsupported_leaf_len() {
    let bad = Point::merkle_leaves("bad 24 B", 8, 24);
    let input = vec![0u8; bad.bytes];
    hash_merkle_packed(Algorithm::Blake3ServilSt, &input, bad, 1, |_| {});
}
