//! `bench-hashes check --fork DIR [--against REV] [--new REV] [--old-bench REV] [--points POINTS | --probe POINTS_OR_CELLS | --cells all|CELLS] [--contenders KEYS] [--layouts N] [--keep DIR] [--when-quiet] [--unpinned]`:
//! did a change to BLAKE3-Servil hurt its speed in the cells its author names?
//! Run from a checkout of bench-hashes, it compares BLAKE3-Servil's working
//! tree (or `--new REV`) with a commit (`--against`, HEAD by default) and
//! prints the cells judged slower or faster, with their ratios; exit 0 when
//! no named cell is slower, 1 when one is, 2 when no scope was named or a
//! run's load left no verdict, 3 when a side's run stopped (a panic, a
//! crash: `regress` names the side and quotes its last words).
//!
//! What a check does, every time, with nothing to choose:
//! 0. Builds bench-hashes against both sides in turn from one path and
//!    compares the two builds (src/samecode.rs): where they hold the same
//!    allocated code/data, build IDs and declared provenance aside, the
//!    verdict is "same code", exit 0, and nothing is measured (bench-hashes
//!    #125). Otherwise it names the functions that differ and goes on.
//! 1. Builds bench-hashes twice, against BLAKE3-Servil at each side (a commit
//!    of the working tree as `git add -A` would stage it, and the commit
//!    checked against), in worktrees of its own under `target/check/`, and
//!    links each side once per pair with its functions in a fresh random
//!    order (one compile a side a stage, then its link run again: layouts): a binary's layout alone moves cells several percent (x86: 8-10%),
//!    the same for every run of that binary, so no sampling of one binary
//!    sees it; two sides with different layouts each pair do, and their
//!    seeds stay apart so identical code still meets a new layout in every run.
//! 2. Takes its scope from its caller. The check first prints a short
//!    summary of the diff (its files, its added and deleted lines, and the
//!    items its hunks sit in). Its author reads that summary, thinks through
//!    which cells the change can move, and names them with `--points`, in
//!    the labels `--points` takes ("2 KiB,idle 2 KiB,brief idle 3 KiB").
//!    `--probe POINTS` names the same scope for a three-pair survey with no
//!    verdict, before the change is built. `--cells all` measures every
//!    point, for a release or a change whose author judges it can act
//!    anywhere. With no scope named, the check prints the summary and
//!    stops before any build: choosing cells is the author's judgment, and
//!    the check carries no second guess at it. It prints how many points
//!    it measured and how many it left unmeasured, so the choice stays in
//!    the record.
//! 3. Runs `bench-hashes regress` over the pairs (LAYOUTS of them, a new
//!    link a side for each): servil st and servil mt
//!    (the code that changes) at the regression check's visits
//!    (TO_CHECK_FOR_REGRESSIONS), judged all at once (clocks::summary). When
//!    `--variance-prior` is given on a same-bench check (not a probe), cells
//!    whose historical SD exceeds 5% or 10% receive up to 16 or 32 fresh pairs
//!    a priori and are judged in the same Benjamini-Hochberg family.
//! 4. Whenever Stage 1 yields a verdict (0 or 1) and names remaining level
//!    suspects (at most 8, instruction-moved or beyond the wall margin), runs
//!    those suspects again on SECOND_PAIRS fresh process pairs (a new link a
//!    side for each), judged among themselves, and combines both stages
//!    fail-closed (a Stage-1 regression never prevents confirming the other
//!    suspects, and a clean Stage 2 never erases a Stage-1 regression).
//!
//! A change to BLAKE3-Servil's API changes the bench with it, so one bench builds
//! against one side alone: `--old-bench REV` builds the old side with this
//! bench at REV (a commit of this bench's repository, in a worktree under
//! `target/check/`; a bench that builds beside BLAKE3-Servil, so 1f4dfd63 or
//! later), the new side with the bench as it is. The cells are
//! keyed by use case and point, not by call, so the two sides' cells meet.
//!
//! It replaces BLAKE3-Servil's `tools/perf_regress.py` (October 19, 2026,
//! Zooko: one tool that does everything a change needs, at no cost to the
//! one who made it) and `REGRESS_POINTS`, a fixed list of five cells that
//! was blind to the cells after a gap and to the stream, where BLAKE3-Servil
//! had regressed before.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Links a side a check's first stage takes, each run once: its pairs.
/// They choose the second stage's suspects, ranked by evidence
/// (clocks::summary::Judgment::rank). Measured October 20,
/// 2026 (i7-12700K; the data branch, 2026-10-20/check-validation), 4 pairs
/// against 8: a hash() plant 6% a call caught in 48 cells against 60; a
/// plant in the pool's split path in 22 of its 28 cells against 28; the
/// A/A over the same 146 cells no cell slower either way; a check that
/// chooses 73 points 6 minutes against 14. Every plant is still found;
/// `--layouts 8` sees more of its cells.
const LAYOUTS: usize = 4;
/// Pairs of the second stage, a new link layout a side for each: when
/// the first stage finds no cell slower, the cells it names as suspects
/// (level, beyond the margin) run again and are judged among themselves.
/// Judged among the 75 cells a hash() change reaches, a lone cell's
/// paired t on 4 pairs must pass about 15, and a slowdown planted at one
/// point (+20% of calls, its cell +23% to +77% in every pair) was judged
/// level; among 8 cells on 16 pairs the bar is about 3 (bench-hashes #66;
/// the data branch, 2026-10-24/check-one-point). At 16 pairs, #119's +3%
/// to +11% on cold one-message calls passed 3 checks of 3 whose suspects
/// held them; on 64 pairs its cells were caught 3 of 3 (the data branch,
/// 2026-10-31/check-errors-i7). Those 64 were 16 layouts run four times
/// while a layout cost a compile; the rule counts its pairs as
/// independent, and a layout run again is the same layout. With a layout
/// a pair, identical code drew no mark in 20 cells on two machines and a
/// planted slowdown was marked in every cell after other work (the data
/// branch, 2026-11-18/issue3-four-programs; Zooko, November 18, 2026).
const SECOND_PAIRS: usize = 64;
/// A probe's layouts a side: three pairs, the least the rule reads, with
/// the points named rather than found. About five minutes with the builds
/// cached: the measurement before a change is built, in place of the hour
/// of a check after (Zooko, November 5, 2026: measure first, and make the
/// measurement cheap).
const PROBE_LAYOUTS: usize = 3;

/// The two sides' contenders: the code a change to BLAKE3-Servil changes.
const SUBJECTS: [&str; 2] = ["blake3-servil-st", "blake3-servil-mt"];

/// The contenders a comparison across two benches runs: those the older
/// bench knows too, from its `--list` (each line starts with a key). A
/// contender one side lacks has nothing to be compared with (the first
/// pipeline joined after BLAKE3-Servil 0.8, whose bench stopped on its name).
fn shared_subjects(old_list: &str) -> Vec<&'static str> {
    let known: BTreeSet<&str> = old_list
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    SUBJECTS
        .into_iter()
        .filter(|subject| known.contains(subject))
        .collect()
}

/// What a check tells regress about pinning: nothing (regress pins each
/// pair's runs to one CPU), or `--unpinned` where the caller asked, for a
/// bench on one side from before pinning.
fn pinning(unpinned: bool) -> Vec<String> {
    if unpinned {
        vec!["--unpinned".into()]
    } else {
        Vec::new()
    }
}

/// The contenders `--contenders KEYS` names, in SUBJECTS' order; the first
/// key that is none of them otherwise.
fn chosen_subjects(keys: &str) -> Result<Vec<&'static str>, String> {
    let named: Vec<&str> = keys.split(',').collect();
    if let Some(unknown) = named.iter().find(|k| !SUBJECTS.contains(k)) {
        return Err((*unknown).to_owned());
    }
    Ok(SUBJECTS.into_iter().filter(|s| named.contains(s)).collect())
}

/// Equal library trees settle a comparison only when both use this bench.
/// An explicit old bench is a comparison of the instrument itself.
fn unchanged_inputs(library_changed: bool, old_bench: Option<&str>) -> bool {
    !library_changed && old_bench.is_none()
}

const CHECK_USAGE: &str = "usage: bench-hashes check --fork DIR [--against REV] [--new REV] [--old-bench REV] [--points POINTS | --probe POINTS_OR_CELLS | --cells all|CELLS] [--contenders KEYS] [--layouts N] [--keep DIR] [--variance-prior FILE] [--when-quiet] [--unpinned]";

#[derive(Debug, PartialEq, Eq)]
enum CheckScope {
    None,
    All,
    Points(String),
    Cells(String),
}

#[derive(Debug, PartialEq, Eq)]
struct CheckOptions {
    fork: Option<PathBuf>,
    against: String,
    new_rev: Option<String>,
    old_bench_rev: Option<String>,
    scope: CheckScope,
    is_probe: bool,
    only: Option<Vec<&'static str>>,
    layouts_a_side: usize,
    keep: Option<PathBuf>,
    variance_prior: Option<PathBuf>,
    when_quiet: bool,
    unpinned: bool,
}

fn parse_check_args(arguments: &[String]) -> CheckOptions {
    let usage = CHECK_USAGE;
    let mut against = "HEAD".to_string();
    let mut scope = CheckScope::None;
    let mut scope_count = 0usize;
    let mut is_probe = false;
    let mut layouts_a_side = LAYOUTS;
    let mut layouts_explicit = false;
    let mut keep = None::<PathBuf>;
    let mut variance_prior = None::<PathBuf>;
    let mut when_quiet = false;
    let mut unpinned = false;
    let mut only = None::<Vec<&'static str>>;
    let mut new_rev = None::<String>;
    let mut old_bench_rev = None::<String>;
    let mut fork = None::<PathBuf>;
    let mut it = arguments.iter();
    while let Some(name) = it.next() {
        match name.as_str() {
            "--fork" => {
                fork = Some(PathBuf::from(it.next().unwrap_or_else(|| {
                    panic!("--fork needs BLAKE3-Servil's checkout\n{usage}")
                })))
            }
            "--against" => {
                against = it
                    .next()
                    .unwrap_or_else(|| panic!("--against needs a revision\n{usage}"))
                    .clone()
            }
            "--old-bench" => {
                old_bench_rev = Some(
                    it.next()
                        .unwrap_or_else(|| panic!("--old-bench needs a revision\n{usage}"))
                        .clone(),
                )
            }
            "--cells" => {
                let value = it
                    .next()
                    .unwrap_or_else(|| panic!("--cells takes `all` or KEY|POINT;...\n{usage}"));
                scope = if value == "all" {
                    CheckScope::All
                } else {
                    CheckScope::Cells(value.clone())
                };
                scope_count += 1;
            }
            "--contenders" => {
                let keys = it.next().unwrap_or_else(|| {
                    panic!("--contenders takes BLAKE3-Servil's contenders, by key\n{usage}")
                });
                only = Some(chosen_subjects(keys).unwrap_or_else(|unknown| {
                    panic!(
                        "--contenders: {unknown} is none of {}\n{usage}",
                        SUBJECTS.join(", ")
                    )
                }));
            }
            "--layouts" => {
                layouts_a_side = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n >= 3)
                    .unwrap_or_else(|| panic!("--layouts takes a count of 3 or more (regress's rule needs three pairs)\n{usage}"));
                layouts_explicit = true;
            }
            "--keep" => {
                keep =
                    Some(PathBuf::from(it.next().unwrap_or_else(|| {
                        panic!("--keep needs a directory\n{usage}")
                    })))
            }
            "--variance-prior" => {
                variance_prior =
                    Some(PathBuf::from(it.next().unwrap_or_else(|| {
                        panic!("--variance-prior needs a file\n{usage}")
                    })))
            }
            "--when-quiet" => when_quiet = true,
            "--unpinned" => unpinned = true,
            "--new" => {
                new_rev = Some(
                    it.next()
                        .unwrap_or_else(|| panic!("--new needs a revision\n{usage}"))
                        .clone(),
                )
            }
            "--points" => {
                let value = it.next().unwrap_or_else(|| {
                    panic!("--points takes the points to measure, as --points names them (\"3 KiB,brief idle 3 KiB\")\n{usage}")
                });
                scope = CheckScope::Points(value.clone());
                scope_count += 1;
            }
            "--probe" => {
                let value = it.next().unwrap_or_else(|| {
                    panic!("--probe takes points (\"3 KiB,brief idle 3 KiB\") or cells (\"blake3-servil-mt|continuous 64 B\")\n{usage}")
                });
                is_probe = true;
                scope = if value.contains('|') {
                    CheckScope::Cells(value.clone())
                } else {
                    CheckScope::Points(value.clone())
                };
                scope_count += 1;
                // Three fresh pairs by default: the least the rule reads, the
                // most a quick probe needs, while still honouring an explicit
                // `--layouts N` passed before or after `--probe`.
                if !layouts_explicit {
                    layouts_a_side = PROBE_LAYOUTS;
                }
            }
            other => panic!("unknown option {other}\n{usage}"),
        }
    }
    assert!(
        scope_count <= 1,
        "--points, --probe or --cells: one scope\n{usage}"
    );
    assert!(
        !(matches!(scope, CheckScope::Cells(_)) && only.is_some()),
        "--contenders cannot be combined with cell-scoped --cells or --probe (cells already name their contenders)\n{usage}"
    );
    CheckOptions {
        fork,
        against,
        new_rev,
        old_bench_rev,
        scope,
        is_probe,
        only,
        layouts_a_side,
        keep,
        variance_prior,
        when_quiet,
        unpinned,
    }
}

pub fn command(arguments: &[String]) -> i32 {
    let usage = CHECK_USAGE;
    let CheckOptions {
        fork,
        against,
        new_rev,
        old_bench_rev,
        scope,
        is_probe,
        only,
        layouts_a_side,
        keep,
        variance_prior,
        when_quiet,
        unpinned,
    } = parse_check_args(arguments);
    let (variance_prior, prior_file) = match variance_prior {
        Some(p) => {
            // Validate readability and canonicalize before `run_regress` runs with `current_dir(bench)`.
            let abs = canonicalize_path(&p)
                .unwrap_or_else(|e| panic!("--variance-prior {}: {e}", p.display()));
            let parsed = crate::prior::VariancePriorFile::read(&abs);
            (Some(abs), Some(parsed))
        }
        None => (None, None),
    };
    if let Some(keep) = &keep {
        crate::prepare_keep_dir(keep);
    }
    let bench = bench_checkout("check", usage);
    let fork =
        fork_checkout(&fork.unwrap_or_else(|| {
            panic!("check: --fork DIR names BLAKE3-Servil's checkout\n{usage}")
        }));
    let old = git(&fork, &["rev-parse", &format!("{against}^{{commit}}")]);
    // The new side: the revision --new names, else the working tree as it
    // stands (a check of a branch names it, so the tree's checkout at the
    // time cannot put another change on the scale: November 5, 2026, a
    // check meant for one branch measured the one checked out).
    let (new, new_name) = match &new_rev {
        Some(rev) => (
            git(&fork, &["rev-parse", &format!("{rev}^{{commit}}")]),
            rev.clone(),
        ),
        None => (working_tree_commit(&fork), "working tree".to_string()),
    };
    eprintln!(
        "check: BLAKE3-Servil's {new_name} ({}) against {} ({})",
        &new[..12],
        against,
        &old[..12]
    );
    let library_changed = change_summary(&fork, &old, &new);
    if unchanged_inputs(library_changed, old_bench_rev.as_deref()) {
        println!("check: the two sides' trees are the same; nothing to measure");
        return 0;
    }
    if !library_changed {
        eprintln!("check: the library is unchanged; comparing benchmark versions (--old-bench)");
    }
    if scope == CheckScope::None {
        println!(
            "check: name the cells this change can move, from the summary above: --points POINTS for the gate, --probe POINTS_OR_CELLS for three pairs and no verdict, or --cells all|CELLS. No build or measurement ran."
        );
        return 2;
    }
    // The named scope, read and checked before a build: a name this
    // bench has no point or cell for stops here, in seconds.
    let named_points: Option<Vec<String>> = match &scope {
        CheckScope::All | CheckScope::None => None,
        CheckScope::Points(raw) => {
            let points: Vec<String> = scope_points(raw);
            assert!(
                !points.is_empty(),
                "a scope names a point at least\n{usage}"
            );
            for point in &points {
                assert!(
                    super::point_if_named(point).is_some(),
                    "--points: no point {point:?}; as --points names them, \"idle 2 KiB\" is the 2 KiB call after a pause\n{usage}"
                );
            }
            eprintln!(
                "check: measuring the {} named points ({} of {} points; the rest unmeasured in this check): {}",
                points.len(),
                points.len(),
                super::POINTS.len(),
                points.join(", ")
            );
            Some(points)
        }
        CheckScope::Cells(spec) => {
            let (algorithms, _, cell_set) = super::parse_cells(spec);
            for a in &algorithms {
                assert!(
                    SUBJECTS.contains(&a.key()),
                    "--cells: {} is none of {}\n{usage}",
                    a.key(),
                    SUBJECTS.join(", ")
                );
            }
            eprintln!(
                "check: measuring the {} named cells: {spec}",
                cell_set.len()
            );
            None
        }
    };
    // Quiet preflight runs after fast exits (identical trees, missing scope,
    // invalid names) and before any build or measurement.
    if when_quiet {
        if let Err(reason) = clocks::load::wait_until_quiet() {
            println!("check: {reason}. No verdict (exit 2).");
            return 2;
        }
    } else if let Err(reason) = clocks::load::quiet_for(10) {
        println!("check: {reason}. No verdict (exit 2); run when nothing else runs on the machine, or with --when-quiet to wait for that.");
        return 2;
    }
    let cache = fork.join("target").join("check");
    std::fs::create_dir_all(&cache).expect("the check's cache directory");
    // The old side's bench: this one, or this repository at --old-bench.
    let old_bench = match &old_bench_rev {
        None => bench.clone(),
        Some(rev) => {
            let commit = git(&bench, &["rev-parse", &format!("{rev}^{{commit}}")]);
            // A bench from before the bench and BLAKE3-Servil became separate
            // checkouts (0.18.3 and older) builds only inside BLAKE3-Servil:
            // its results are read with its own tools.
            assert!(
                git(&bench, &["show", &format!("{commit}:build.rs")]).contains("BENCH_HASHES_FORK"),
                "--old-bench {rev}: a bench that builds beside BLAKE3-Servil (BENCH_HASHES_FORK, from candidate/bench-0.18 1f4dfd63 on); \
                 0.18.3 and older build only inside BLAKE3-Servil's checkout"
            );
            // Made afresh each check (a second's checkout): a worktree left
            // by another bench checkout may point at a repository gone (a
            // check from before the separate checkouts left one inside the
            // fork's target/, whose .git named BLAKE3-Servil's bench-hashes/:
            // the Mac's job 1831).
            let dir = cache.join("old-bench");
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .unwrap_or_else(|e| panic!("removing {}: {e}", dir.display()));
            }
            git(&bench, &["worktree", "prune"]);
            git(
                &bench,
                &[
                    "worktree",
                    "add",
                    "--detach",
                    dir.to_str().unwrap(),
                    &commit,
                ],
            );
            eprintln!(
                "check: the old side with the bench at {rev} ({})",
                &commit[..12]
            );
            dir
        }
    };
    // The first verdict (bench-hashes #125): both sides built from one path,
    // compared; the same code is the change's verdict, and nothing runs. One
    // bench for both sides only: with --old-bench the benches differ.
    if old_bench_rev.is_none() {
        match same_path_verdict(&fork, &bench, &cache, &old, &new) {
            Some(crate::samecode::Verdict::Same) => {
                println!("check: same code: allocated code and data match (provenance aside)");
                return 0;
            }
            Some(crate::samecode::Verdict::Differs {
                sections,
                resized,
                changed,
            }) => {
                let list = |v: &[String]| {
                    let mut s = v.iter().take(12).cloned().collect::<Vec<_>>().join("; ");
                    if v.len() > 12 {
                        s += &format!("; and {} more", v.len() - 12);
                    }
                    s
                };
                eprintln!(
                    "check: the builds differ here: {}; {} functions of another size or on one side alone ({}); {} of other bytes ({})",
                    sections.join(", "),
                    resized.len(),
                    list(&resized),
                    changed.len(),
                    list(&changed)
                )
            }
            None => eprintln!("check: no same-code comparison on this machine's executable format (ELF64 or Mach-O 64-bit only); measuring"),
        }
    }
    let old_exe = side(&fork, &old_bench, &cache, "old", &old);
    let new_exe = side(&fork, &bench, &cache, "new", &new);
    // The scope: every point, or the points named before the builds.
    // Every contender that calls the changed library participates; across
    // two benches, every one the older bench knows too.
    let subjects: Vec<&str> = if old_bench_rev.is_some() {
        let out = Command::new(&old_exe)
            .arg("--list")
            .output()
            .unwrap_or_else(|e| panic!("{} --list: {e}", old_exe.display()));
        assert!(out.status.success(), "{} --list failed", old_exe.display());
        let shared = shared_subjects(&String::from_utf8_lossy(&out.stdout));
        for left_out in SUBJECTS.iter().filter(|s| !shared.contains(s)) {
            eprintln!("check: --old-bench: the old bench has no contender {left_out}; its cells are left out");
        }
        assert!(
            !shared.is_empty(),
            "--old-bench: the old bench knows none of BLAKE3-Servil's contenders"
        );
        shared
    } else {
        SUBJECTS.to_vec()
    };
    // --contenders narrows the check to the forms named (one crate's
    // calls): the others' cells are left out, and the check says so.
    let subjects: Vec<&str> = match &only {
        Some(only) => {
            let kept: Vec<&str> = subjects
                .iter()
                .copied()
                .filter(|s| only.contains(s))
                .collect();
            assert!(
                !kept.is_empty(),
                "--contenders: the old bench has none of {}",
                only.join(", ")
            );
            for left_out in subjects.iter().filter(|s| !kept.contains(s)) {
                eprintln!("check: --contenders: {left_out}'s cells are left out");
            }
            kept
        }
        None => subjects,
    };
    let contenders: Vec<String> = subjects.iter().map(|s| s.to_string()).collect();
    let adaptive_noisy = variance_prior.is_some() && !is_probe && old_bench_rev.is_none();
    let stage1_layouts = stage1_layout_count(
        prior_file.as_ref(),
        &subjects,
        layouts_a_side,
        adaptive_noisy,
    );
    let olds = layouts(&old_bench, &cache, "old", &old_exe, 0..stage1_layouts);
    let news = layouts(
        &bench,
        &cache,
        "new",
        &new_exe,
        stage1_layouts..2 * stage1_layouts,
    );
    // Each pair's runs on one CPU (regress's default, bench-hashes #69),
    // across two benches as within one: unpinned, the core a run happened
    // on is a difference between a pair's sides, and the small cells after
    // other work swing with it. regress stops, naming the side, where a
    // build ignores the pin (a bench older than pinning); `--unpinned`
    // then leaves both sides to the OS.
    let pinning = pinning(unpinned);
    if unpinned {
        eprintln!("check: --unpinned: the OS places every run's measuring thread, on both sides");
    }
    let mut regress: Vec<String> = vec![
        "regress".into(),
        "--pairs".into(),
        layouts_a_side.to_string(),
    ];
    match &scope {
        CheckScope::Cells(spec) => {
            regress.extend(["--cells".to_string(), spec.clone()]);
        }
        CheckScope::All | CheckScope::Points(_) | CheckScope::None => {
            regress.extend(["--contenders".to_string(), contenders.join(",")]);
            if let Some(points) = &named_points {
                regress.extend(["--points".to_string(), points.join(",")]);
            }
        }
    }
    // A probe keeps its runs (in the cache unless --keep says where), to
    // read each cell's ratio from them afterwards.
    let keep = keep.or_else(|| {
        is_probe.then(|| {
            // Fresh each probe: a run kept from the last probe, of other
            // commits, would be read as one of this one's pairs.
            let dir = cache.join("probe");
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .unwrap_or_else(|e| panic!("clearing {}: {e}", dir.display()));
            }
            dir
        })
    });
    if let Some(keep) = &keep {
        regress.extend(["--keep".to_string(), keep.display().to_string()]);
    }
    if let Some(vp) = &variance_prior {
        regress.extend(["--variance-prior".to_string(), vp.display().to_string()]);
    }
    if adaptive_noisy {
        regress.push("--adaptive-noisy".into());
    }
    regress.extend(pinning.iter().cloned());
    regress.extend(olds);
    regress.push("--".into());
    regress.extend(news);
    let (code, out) = run_regress(&new_exe, &bench, &regress);
    if is_probe && code >= 2 {
        return code;
    }
    if is_probe {
        // The numbers, no verdict: each cell's old and new means over the
        // pairs and their ratio (compare), for the question "is this idea
        // worth building"; the verdict is the full check's, on the change
        // once built.
        return report_probe(&new_exe, &bench, keep.as_ref().unwrap());
    }
    let suspects: Vec<String> = out
        .lines()
        .find_map(|l| l.strip_prefix("regress: suspects: "))
        .map(|s| s.split(';').map(str::to_string).collect())
        .unwrap_or_default();
    if code >= 2 || suspects.is_empty() {
        return code;
    }
    // The second stage: the remaining level suspects on fresh layouts (seeds
    // past both sides' first ones), judged among themselves. Runs even when
    // Stage 1 already confirmed other regressions so one expected trade-off
    // never locks out Stage-2 confirmation of the other suspects.
    eprintln!(
        "check: a second stage for {} suspects: {SECOND_PAIRS} run pairs, a new link layout a side for each: {}",
        suspects.len(),
        suspects.join(", ")
    );
    let first = 2 * stage1_layouts;
    let olds = layouts(
        &old_bench,
        &cache,
        "old",
        &old_exe,
        first..first + SECOND_PAIRS,
    );
    let news = layouts(
        &bench,
        &cache,
        "new",
        &new_exe,
        first + SECOND_PAIRS..first + 2 * SECOND_PAIRS,
    );
    let mut second: Vec<String> =
        vec!["regress".into(), "--pairs".into(), SECOND_PAIRS.to_string()];
    second.extend(stage2_scope_args(&suspects, old_bench_rev.is_some()));
    second.extend(["--judge".into(), suspects.join(";")]);
    if let Some(keep) = &keep {
        second.extend([
            "--keep".to_string(),
            keep.join("second").display().to_string(),
        ]);
    }
    if let Some(vp) = &variance_prior {
        second.extend(["--variance-prior".to_string(), vp.display().to_string()]);
    }
    second.extend(pinning);
    second.extend(olds);
    second.push("--".into());
    second.extend(news);
    let second_code = run_regress(&new_exe, &bench, &second).0;
    combine_stage_codes(code, second_code)
}

/// How many distinct link layouts per side Stage 1 needs: `base_layouts` by
/// default, or up to `ADAPTIVE_MED_PAIRS` / `ADAPTIVE_HIGH_PAIRS` when
/// `--adaptive-noisy` is enabled and the prior has high-variance cells for the
/// participating subjects.
fn stage1_layout_count(
    prior: Option<&crate::prior::VariancePriorFile>,
    subjects: &[&str],
    base_layouts: usize,
    adaptive_noisy: bool,
) -> usize {
    if !adaptive_noisy {
        return base_layouts;
    }
    let Some(prior) = prior else {
        return base_layouts;
    };
    prior
        .entries
        .iter()
        .filter(|(k, _)| {
            k.split('|')
                .next()
                .is_some_and(|contender| subjects.contains(&contender))
        })
        .map(|(_, p)| crate::adaptive_target_pairs(Some(*p), base_layouts))
        .max()
        .unwrap_or(base_layouts)
}

/// Combine Stage-1 (`0` or `1`) and Stage-2 (`0..=3`) exit codes fail-closed:
/// - Stage-2 crash (`3`) or load abstention (`2`) takes precedence (suspects unresolved).
/// - Otherwise `1` if either Stage 1 or Stage 2 confirmed a regression; `0` only if both are `0`.
fn combine_stage_codes(stage1: i32, stage2: i32) -> i32 {
    if stage2 >= 2 {
        stage2
    } else if stage1 == 1 || stage2 == 1 {
        1
    } else {
        0
    }
}

/// The scope flags `check`'s second stage passes to `regress`. When both
/// sides run this bench (`!old_bench`), `--cells` measures only the exact
/// suspect `(contender, point)` cells instead of the Cartesian product
/// `contenders × points` (bench-hashes #210). Under `--old-bench`, the old
/// binary may predate `--cells`, so we fall back to `--contenders` and
/// `--points`.
fn stage2_scope_args(suspects: &[String], old_bench: bool) -> Vec<String> {
    let field = |k: &String, i: usize| k.split('|').nth(i).expect("a cell key").to_string();
    if old_bench {
        let contenders: BTreeSet<String> = suspects.iter().map(|k| field(k, 0)).collect();
        let points: BTreeSet<String> = suspects
            .iter()
            .map(|k| {
                point_label(&field(k, 2), &field(k, 3))
                    .expect("a suspect's use case is this bench's")
            })
            .collect();
        vec![
            "--contenders".into(),
            contenders.into_iter().collect::<Vec<_>>().join(","),
            "--points".into(),
            points.into_iter().collect::<Vec<_>>().join(","),
        ]
    } else {
        let cells: BTreeSet<String> = suspects
            .iter()
            .map(|k| {
                let label = point_label(&field(k, 2), &field(k, 3))
                    .expect("a suspect's use case is this bench's");
                format!("{}|{label}", field(k, 0))
            })
            .collect();
        vec![
            "--cells".into(),
            cells.into_iter().collect::<Vec<_>>().join(";"),
        ]
    }
}

/// Compare the accepted pairs in this probe's record directory.
fn report_probe(exe: &Path, bench: &Path, keep: &Path) -> i32 {
    let mut runs: Vec<PathBuf> = std::fs::read_dir(keep)
        .expect("the probe's kept runs")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("run-"))
        })
        .collect();
    runs.sort();
    let (olds, news): (Vec<_>, Vec<_>) = runs
        .iter()
        .partition(|p| p.to_string_lossy().ends_with("-old.tsv"));
    let mut compare: Vec<String> = vec!["compare".into()];
    compare.extend(olds.iter().map(|p| p.display().to_string()));
    compare.push("--".into());
    compare.extend(news.iter().map(|p| p.display().to_string()));
    println!("check: the probe's cells over {} pairs (compare; no verdict: the full check's is the gate)", olds.len());
    run_regress(exe, bench, &compare).0
}

/// A scope's points, as its caller names them: comma-separated, each
/// trimmed, empties dropped.
fn scope_points(scope: &String) -> Vec<String> {
    scope
        .split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// A short summary of the change for the reader who names its cells:
/// each file the diff touches with its added and deleted lines, and the
/// items its hunks sit in (the context `git diff` prints after each hunk
/// header). True where the two trees differ at all. This summary informs
/// the choice of cells; it chooses none.
fn change_summary(fork: &Path, old: &str, new: &str) -> bool {
    let numstat = git(fork, &["diff", "--numstat", &format!("{old}..{new}")]);
    let diff = git(fork, &["diff", "--unified=0", &format!("{old}..{new}")]);
    let lines = summary_lines(&numstat, &diff);
    for line in &lines {
        eprintln!("{line}");
    }
    !lines.is_empty()
}

/// The summary's lines, from `git diff --numstat` and `git diff
/// --unified=0`: the files with their added and deleted lines and the
/// totals, then the items the hunks sit in, each once (none where no hunk
/// names one); no line at all where nothing changed.
fn summary_lines(numstat: &str, diff: &str) -> Vec<String> {
    if numstat.trim().is_empty() {
        return Vec::new();
    }
    let mut files: Vec<String> = Vec::new();
    let (mut added, mut deleted) = (0usize, 0usize);
    for line in numstat.lines() {
        let mut fields = line.split('\t');
        let (a, d, file) = (
            fields.next().unwrap_or("0"),
            fields.next().unwrap_or("0"),
            fields.next().unwrap_or(""),
        );
        added += a.parse().unwrap_or(0);
        deleted += d.parse().unwrap_or(0);
        files.push(format!("{file} (+{a}/-{d})"));
    }
    let mut lines = vec![format!(
        "check: the change touches {added} added and {deleted} deleted lines in {} files: {}",
        files.len(),
        first_of(&files, 12)
    )];
    let mut items: Vec<String> = Vec::new();
    for line in diff.lines().filter(|l| l.starts_with("@@")) {
        if let Some(context) = line.split("@@").nth(2).map(str::trim) {
            if !context.is_empty() && !items.iter().any(|i| i == context) {
                items.push(context.to_string());
            }
        }
    }
    if !items.is_empty() {
        lines.push(format!("check: its hunks sit in: {}", first_of(&items, 12)));
    }
    lines
}

/// The first `n` of a list, joined, with how many more follow.
fn first_of(items: &[String], n: usize) -> String {
    let mut out = items[..items.len().min(n)].join(", ");
    if items.len() > n {
        out += &format!(", and {} more", items.len() - n);
    }
    out
}

/// The `--points` label of a cell's point, from the use case's name and the
/// point as a cell key spells them ("IdleOneMessage", "256 B": "idle 256
/// B"); None for a use case of another bench version.
pub(crate) fn point_label(use_case: &str, point: &str) -> Option<String> {
    super::UseCase::ALL
        .into_iter()
        .find(|u| format!("{u:?}") == use_case)
        .map(|u| format!("{}{point}", u.label_prefix()))
}

/// Interpret a child `regress` / `compare` exit status. Normal exit codes pass
/// through; a signal kill (or missing exit status) logs the terminating signal
/// and returns `REGRESS_STOPPED` (`3`) so a crashing build is never mistaken
/// for `2` (`no verdict`).
fn child_exit_code(exe: &Path, status: std::process::ExitStatus) -> (i32, Option<String>) {
    if let Some(code) = status.code() {
        return (code, None);
    }
    #[cfg(unix)]
    let detail = {
        use std::os::unix::process::ExitStatusExt;
        match status.signal() {
            Some(sig) => format!("check: {} terminated by signal {sig}", exe.display()),
            None => format!("check: {} terminated without an exit code", exe.display()),
        }
    };
    #[cfg(not(unix))]
    let detail = format!("check: {} terminated without an exit code", exe.display());
    (super::REGRESS_STOPPED, Some(detail))
}

/// `regress` with these arguments, its output passed through and kept.
fn run_regress(exe: &Path, bench: &Path, arguments: &[String]) -> (i32, String) {
    let out = Command::new(exe)
        .args(arguments)
        .current_dir(bench)
        .stderr(std::process::Stdio::inherit())
        .output()
        .expect("regress runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    print!("{text}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let (code, note) = child_exit_code(exe, out.status);
    if let Some(note) = note {
        eprintln!("{note}");
        let _ = std::io::Write::flush(&mut std::io::stderr());
    }
    (code, text)
}

/// Strip Windows extended-length verbatim prefixes (`\\?\UNC\...` -> `\\...`,
/// `\\?\...` -> `...`) from a path string so Git for Windows, Cargo, and
/// linker flags receive ordinary Win32 paths.
#[cfg(any(windows, test))]
fn strip_windows_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path.to_owned()
    }
}

/// Canonicalize `dir`, stripping Windows `\\?\` verbatim prefixes so Git for
/// Windows (`git worktree add`), Cargo, and linker arguments handle it cleanly.
fn canonicalize_path(dir: &Path) -> std::io::Result<PathBuf> {
    let p = std::fs::canonicalize(dir)?;
    #[cfg(windows)]
    {
        if let Some(s) = p.to_str() {
            return Ok(PathBuf::from(strip_windows_verbatim(s)));
        }
    }
    Ok(p)
}

/// BLAKE3-Servil's checkout that --fork names, wherever it sits: a git
/// repository whose crate named `blake3-servil` is at its root or, where
/// the library is two crates, in `threads/` (`servil_crate`'s rule, which
/// stops on any other directory).
fn fork_checkout(dir: &Path) -> PathBuf {
    let fork =
        canonicalize_path(dir).unwrap_or_else(|e| panic!("check: --fork {}: {e}", dir.display()));
    assert!(
        fork.join("Cargo.toml").is_file(),
        "check: {} holds no Cargo.toml; --fork names BLAKE3-Servil's checkout",
        fork.display()
    );
    servil_crate(&fork);
    fork
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {} in {} failed: {}",
        args.join(" "),
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

/// A commit of the working tree as `git add -A` would stage it, HEAD its
/// parent, through a copy of the index and with fixed dates, so one tree
/// always gives one commit and nothing of the user's changes; HEAD itself
/// where the tree is HEAD's, so a clean checkout names its own commit (an
/// A/A's two sides then read as one build).
fn working_tree_commit(fork: &Path) -> String {
    let real = git(fork, &["rev-parse", "--git-path", "index"]);
    let real = if Path::new(&real).is_absolute() {
        PathBuf::from(real)
    } else {
        fork.join(real)
    };
    let copy = fork.join("target").join("check-index");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(&real, &copy).expect("the index copies");
    // With the original's modification time: git trusts an entry whose
    // file's size and time match, unless the file changed in the second
    // the index was written, which it tells from the index file's own
    // time. A copy made later hid an edit of the same size made in that
    // second (a_clean_working_tree_is_its_head, one run in three under
    // load: one tree gave two commits).
    let written = std::fs::metadata(&real)
        .and_then(|m| m.modified())
        .expect("the index has a time");
    std::fs::File::options()
        .write(true)
        .open(&copy)
        .and_then(|f| f.set_modified(written))
        .expect("the copy takes the index's time");
    let with = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(fork)
            .env("GIT_INDEX_FILE", &copy)
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            // An identity of its own, as its date: git otherwise takes the
            // account's, or guesses one from the host's name and refuses a
            // guess without a domain (the Mac's runner on another network,
            // job 1830: "benchrunner@Mac.(none)").
            .env("GIT_AUTHOR_NAME", "bench-hashes check")
            .env("GIT_AUTHOR_EMAIL", "check@bench-hashes.invalid")
            .env("GIT_COMMITTER_NAME", "bench-hashes check")
            .env("GIT_COMMITTER_EMAIL", "check@bench-hashes.invalid")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    with(&["add", "-A"]);
    let tree = with(&["write-tree"]);
    if tree == git(fork, &["rev-parse", "HEAD^{tree}"]) {
        return git(fork, &["rev-parse", "HEAD"]);
    }
    with(&[
        "commit-tree",
        &tree,
        "-p",
        "HEAD",
        "-m",
        "check: the working tree",
    ])
}

/// One side's bench-hashes executable, built against BLAKE3-Servil at `commit`:
/// a worktree of BLAKE3-Servil under the cache (moved only when the commit
/// changes), this bench's sources copied beside it, Cargo pointed at the
/// worktree for BLAKE3-Servil, keeping this bench's clocks, and a target
/// directory of the side's own, so an unchanged side rebuilds nothing.
fn side(fork: &Path, bench: &Path, cache: &Path, name: &str, commit: &str) -> PathBuf {
    let checkout = cache.join(name).join("src");
    if !checkout.exists() {
        git(fork, &["worktree", "prune"]);
        std::fs::create_dir_all(checkout.parent().unwrap()).unwrap();
        git(
            fork,
            &[
                "worktree",
                "add",
                "--detach",
                checkout.to_str().unwrap(),
                commit,
            ],
        );
    } else if git(&checkout, &["rev-parse", "HEAD"]) != commit {
        git(
            &checkout,
            &["checkout", "--quiet", "--force", "--detach", commit],
        );
    }
    // The side is its commit: no file a build left behind (git's ignored
    // files, the build's own, stay).
    git(&checkout, &["clean", "-fdq"]);
    build_against(&checkout, bench, &cache.join(name).join("target"), name)
}

/// Executable filename with the platform suffix (`.exe` on Windows, none on Unix).
fn bin_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Both sides built in turn from one worktree, `target/check/same/src`, into
/// one target directory, and compared (crate::samecode, with declared
/// provenance masked). Source locations remain data: recognizing their shape
/// can also hide ordinary limits (bench-hashes #219). One path keeps build-path
/// differences out of the comparison (bench-hashes #125). None
/// where the executable is neither ELF64, Mach-O 64-bit, nor PE32+.
fn same_path_verdict(
    fork: &Path,
    bench: &Path,
    cache: &Path,
    old: &str,
    new: &str,
) -> Option<crate::samecode::Verdict> {
    let mut exes = Vec::new();
    for (name, commit) in [("old", old), ("new", new)] {
        let exe = side(fork, bench, cache, "same", commit);
        let kept = cache
            .join("same")
            .join(bin_name(&format!("bench-hashes-{name}")));
        std::fs::copy(&exe, &kept).unwrap_or_else(|e| panic!("{}: {e}", kept.display()));
        let map = exe.with_extension("map");
        let kept_map = kept.with_extension("map");
        let _ = std::fs::remove_file(&kept_map);
        if map.is_file() {
            std::fs::copy(&map, &kept_map)
                .unwrap_or_else(|e| panic!("{}: {e}", kept_map.display()));
        }
        exes.push(kept);
    }
    let masks = [old, new, &old[..12], &new[..12]];
    crate::samecode::compare(&exes[0], &exes[1], &masks)
}

/// The bench `check` and `build-against` copy and build: the current
/// directory, which must be a bench-hashes checkout (they stop, saying so,
/// anywhere else).
fn bench_checkout(command: &str, usage: &str) -> PathBuf {
    let dir = std::env::current_dir().expect("the current directory");
    if let Err(why) = is_bench_checkout(&dir) {
        panic!("{command}: run it from the bench-hashes checkout it should build: {why}\n{usage}");
    }
    dir
}

/// Whether `dir` is a bench-hashes checkout: its Cargo.toml names the
/// package and it has the sources.
fn is_bench_checkout(dir: &Path) -> Result<(), String> {
    let toml = std::fs::read_to_string(dir.join("Cargo.toml"))
        .map_err(|_| format!("{} has no Cargo.toml", dir.display()))?;
    if toml.lines().any(|l| l.trim() == "name = \"bench-hashes\"")
        && dir.join("src/main.rs").is_file()
    {
        Ok(())
    } else {
        Err(format!("{} is not a bench-hashes checkout", dir.display()))
    }
}

/// `bench-hashes build-against DIR`: this bench built against BLAKE3-Servil
/// checkout at DIR as it is, into `bench-hashes-build/` of BLAKE3-Servil's target directory; the
/// executable's path on stdout (the Mac runner's benchmark jobs, and a
/// maintainer measuring the working tree, run it from there). The two
/// checkouts sit anywhere; neither holds the other.
pub fn build_against_command(arguments: &[String]) -> i32 {
    let usage = "usage: bench-hashes build-against DIR    (DIR: a checkout of BLAKE3-Servil)";
    let [dir] = arguments else { panic!("{usage}") };
    let checkout =
        canonicalize_path(Path::new(dir)).unwrap_or_else(|e| panic!("{dir}: {e}\n{usage}"));
    assert!(
        checkout.join("Cargo.toml").exists() && checkout.join("c").is_dir(),
        "{dir} is no checkout of BLAKE3-Servil\n{usage}"
    );
    let bench = bench_checkout("build-against", usage);
    // Where Cargo would build (CARGO_TARGET_DIR where set: the VM builds on
    // a tmpfs, since its shared mount runs no executable), else the
    // checkout's target/.
    let shared = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    let target = shared.clone().unwrap_or_else(|| checkout.join("target"));
    // A directory no bench before the separation (0.18.3 and earlier) builds
    // in: those built in target/build-against, from a copy at
    // checkout/bench-hashes, under the same package name and version, so
    // Cargo gave both layouts' build scripts one unit. Its record of a file
    // inside the target directory (the copy here) is relative to the
    // target, so an old bench built after a new one checked the new copy's
    // build.rs, found it fresh, and ran the new build script (the Mac's job
    // 1781, October 31).
    let exe = build_against(
        &checkout,
        &bench,
        &build_against_dir(&target, &checkout, shared.is_some()),
        "build-against",
    );
    println!("{}", named_for_provenance(&exe).display());
    0
}

const RECORD_USAGE: &str = "usage: bench-hashes record [--fork DIR] [--layouts 2|3|4|6|12] [--when-quiet] [--keep DIR] [--sizes PATH] [--all | --quick | --contenders KEYS | --expect-servil SHA ...]";

const RECORD_LAYOUT_COUNTS: &[usize] = &[2, 3, 4, 6, 12];

struct RecordArgs {
    fork: Option<PathBuf>,
    layouts: usize,
    when_quiet: bool,
    keep: Option<PathBuf>,
    sizes: Option<PathBuf>,
    bench_args: Vec<String>,
}

fn parse_record_args(arguments: &[String]) -> RecordArgs {
    let mut fork = None;
    let mut layouts = 4usize;
    let mut when_quiet = false;
    let mut keep = None;
    let mut sizes = None;
    let mut bench_args = Vec::new();
    let mut it = arguments.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--fork" => {
                let v = it
                    .next()
                    .unwrap_or_else(|| panic!("--fork needs a path\n{RECORD_USAGE}"));
                fork = Some(PathBuf::from(v));
            }
            "--layouts" => {
                let v = it
                    .next()
                    .unwrap_or_else(|| panic!("--layouts needs a count\n{RECORD_USAGE}"));
                layouts = v
                    .parse::<usize>()
                    .ok()
                    .filter(|n| RECORD_LAYOUT_COUNTS.contains(n))
                    .unwrap_or_else(|| {
                        panic!(
                            "--layouts takes a divisor of 12 (2, 3, 4, 6, or 12)\n{RECORD_USAGE}"
                        )
                    });
            }
            "--when-quiet" => when_quiet = true,
            "--keep" => {
                let v = it
                    .next()
                    .unwrap_or_else(|| panic!("--keep needs a path\n{RECORD_USAGE}"));
                keep = Some(PathBuf::from(v));
            }
            "--sizes" => {
                let v = it
                    .next()
                    .unwrap_or_else(|| panic!("--sizes needs a path\n{RECORD_USAGE}"));
                sizes = Some(PathBuf::from(v));
            }
            "--layout-slot"
            | "--nonstop-visits"
            | "--train"
            | "--calibrate-only"
            | "--visits"
            | "--rounds"
            | "--for-regression-check" => {
                panic!("record manages {arg} itself\n{RECORD_USAGE}");
            }
            _ => bench_args.push(arg.clone()),
        }
    }
    RecordArgs {
        fork,
        layouts,
        when_quiet,
        keep,
        sizes,
        bench_args,
    }
}

/// Prepare `record`'s scratch directory: a caller-supplied `--keep DIR` must
/// either not yet exist or be an empty directory (never deleting user data),
/// while an internal run directory under `cache` is freshly recreated and any
/// removal error is propagated.
fn prepare_record_run_root(keep: Option<&Path>, cache: &Path) -> PathBuf {
    match keep {
        Some(dir) => {
            if dir.exists() {
                assert!(
                    dir.is_dir(),
                    "record: --keep {} exists and is not a directory",
                    dir.display()
                );
                let mut entries = std::fs::read_dir(dir)
                    .unwrap_or_else(|e| panic!("record: reading {}: {e}", dir.display()));
                assert!(
                    entries.next().is_none(),
                    "record: --keep {} is not empty; pass a fresh directory",
                    dir.display()
                );
            } else {
                std::fs::create_dir_all(dir)
                    .unwrap_or_else(|e| panic!("record: creating {}: {e}", dir.display()));
            }
            canonicalize_path(dir)
                .unwrap_or_else(|e| panic!("record: resolving {}: {e}", dir.display()))
        }
        None => {
            let dir = cache.join(format!("run-{}", std::process::id()));
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .unwrap_or_else(|e| panic!("record: clearing {}: {e}", dir.display()));
            }
            std::fs::create_dir_all(&dir)
                .unwrap_or_else(|e| panic!("record: creating {}: {e}", dir.display()));
            dir
        }
    }
}

/// Resolve a caller-supplied `--sizes PATH` against `cwd` so child layout runs
/// executing inside `layout-<i>/` still find relative paths.
fn resolve_record_sizes_path(sizes: &Path, cwd: &Path) -> PathBuf {
    let candidate = if sizes.is_absolute() {
        sizes.to_path_buf()
    } else {
        cwd.join(sizes)
    };
    canonicalize_path(&candidate)
        .unwrap_or_else(|e| panic!("record: --sizes {}: {e}", candidate.display()))
}

/// Build the current bench-hashes checkout as-is (pinned Cargo.lock) inside
/// `bench_copy(target)` so `layouts_with_fork(..., None)` can relink it cleanly.
fn build_pinned(bench: &Path, target: &Path, name: &str) -> PathBuf {
    let copy = bench_copy(target);
    copy_bench(bench, &copy);
    let exe = target.join("release").join(bin_name("bench-hashes"));
    let mut build_cmd = Command::new("cargo");
    #[cfg(windows)]
    {
        let map = exe.with_extension("map");
        build_cmd.args([
            "rustc",
            "--release",
            "--locked",
            "--quiet",
            "--bin",
            "bench-hashes",
            "--",
            "-Clink-arg=/BREPRO",
            &format!("-Clink-arg=/MAP:{}", map.display()),
        ]);
    }
    #[cfg(not(windows))]
    build_cmd.args(["build", "--release", "--locked", "--quiet"]);
    #[cfg(windows)]
    maybe_set_windows_prebuilt_nasm(&mut build_cmd);
    let out = build_cmd
        .current_dir(&copy)
        .env("CARGO_TARGET_DIR", target)
        .env("BENCH_HASHES_CHECKOUT", bench)
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "record: {name}: cargo build:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        exe.is_file(),
        "record: {name}: expected executable at {}",
        exe.display()
    );
    exe
}

/// Find the single `benchmark-results/<cpu>/bench-hashes.samples.tsv` emitted
/// inside a layout working directory, returning `(cpu_dir_name, tsv_path)`.
fn find_layout_samples(layout_dir: &Path) -> (String, PathBuf) {
    let br = layout_dir.join("benchmark-results");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&br).unwrap_or_else(|e| panic!("{}: {e}", br.display())) {
        let p = entry.unwrap().path();
        let tsv = p.join("bench-hashes.samples.tsv");
        if tsv.is_file() {
            let name = p
                .file_name()
                .expect("cpu dir name")
                .to_string_lossy()
                .into_owned();
            found.push((name, tsv));
        }
    }
    assert_eq!(
        found.len(),
        1,
        "record: expected 1 samples.tsv under {}, found {}",
        br.display(),
        found.len()
    );
    found.pop().unwrap()
}

/// `bench-hashes record [--fork DIR] [--layouts N] [--when-quiet] [--keep DIR] [BENCH_ARGS...]`:
/// builds `N` (default 4) verified-distinct randomized link layouts using the
/// same relinker as `check`, calibrates once, partitions `after_gap` visits
/// across layouts via `--layout-slot i/N` and runs `1` nonstop visit of
/// `ceil(12/N)` samples per layout (preserving the 12-sample total and ~1x
/// wall time while eliminating single-link BTB/I-cache artifacts on the map),
/// then pools all `N` `.samples.tsv` files and renders `map.html` + `chart.svg`.
pub fn record_command(arguments: &[String]) -> i32 {
    let args = parse_record_args(arguments);
    let cwd = std::env::current_dir().expect("current directory");
    let bench = bench_checkout("record", RECORD_USAGE);
    let caller_sizes = args
        .sizes
        .as_deref()
        .map(|p| resolve_record_sizes_path(p, &cwd));
    let fork = args.fork.as_ref().map(|dir| {
        let p = canonicalize_path(dir)
            .unwrap_or_else(|e| panic!("{}: {e}\n{RECORD_USAGE}", dir.display()));
        assert!(
            p.join("Cargo.toml").exists() && p.join("c").is_dir(),
            "{} is no checkout of BLAKE3-Servil\n{RECORD_USAGE}",
            dir.display()
        );
        p
    });
    let cache = match &fork {
        Some(f) => f.join("target").join("record"),
        None => bench.join("target").join("record"),
    };
    let run_root = prepare_record_run_root(args.keep.as_deref(), &cache);
    let side_dir = cache.join("side");
    let target = side_dir.join("target");
    std::fs::create_dir_all(&side_dir).unwrap();
    let base_exe = match &fork {
        Some(f) => build_against(f, &bench, &target, "record"),
        None => build_pinned(&bench, &target, "record"),
    };
    eprintln!(
        "record: relinking {} distinct randomized layouts...",
        args.layouts
    );
    let exes = layouts_with_fork(
        &bench,
        &cache,
        "side",
        &base_exe,
        0..args.layouts,
        fork.as_deref(),
    );

    let sizes_path = match caller_sizes {
        Some(path) => path,
        None => {
            let path = run_root.join("sizes.txt");
            eprintln!(
                "record: calibrating once (shared across all {} layouts)...",
                args.layouts
            );
            let st = Command::new(&exes[0])
                .args(&args.bench_args)
                .arg("--calibrate-only")
                .arg(&path)
                .current_dir(&run_root)
                .status()
                .expect("layout 0 runs");
            if !st.success() {
                return st.code().unwrap_or(1);
            }
            path
        }
    };

    debug_assert_eq!(12 % args.layouts, 0);
    let nonstop_samples = 12 / args.layouts;
    let train_spec = format!("100,{nonstop_samples}");
    let mut tsv_paths = Vec::with_capacity(args.layouts);
    let mut cpu_dir_name = None;

    for (i, exe) in exes.iter().enumerate() {
        if args.when_quiet {
            if let Err(reason) = clocks::load::wait_until_quiet() {
                eprintln!("record: machine quiet check failed before layout {i}: {reason}");
                return 2;
            }
        }
        let layout_dir = run_root.join(format!("layout-{i}"));
        std::fs::create_dir(&layout_dir)
            .unwrap_or_else(|e| panic!("record: creating {}: {e}", layout_dir.display()));
        eprintln!(
            "record: running layout {}/{} ({})...",
            i + 1,
            args.layouts,
            exe
        );
        let mut cmd = Command::new(exe);
        cmd.args(&args.bench_args)
            .arg("--sizes")
            .arg(&sizes_path)
            .args([
                "--layout-slot",
                &format!("{i}/{}", args.layouts),
                "--nonstop-visits",
                "1",
                "--train",
                &train_spec,
            ])
            .current_dir(&layout_dir);
        let st = cmd.status().expect("layout executable runs");
        if !st.success() {
            return st.code().unwrap_or(1);
        }
        let (dir_name, tsv) = find_layout_samples(&layout_dir);
        if let Some(prev) = &cpu_dir_name {
            assert_eq!(prev, &dir_name, "record: layout {i} changed machine dir");
        } else {
            cpu_dir_name = Some(dir_name);
        }
        tsv_paths.push(tsv);
    }

    let cpu_dir = cpu_dir_name.expect("at least one layout ran");
    let out_dir = PathBuf::from("benchmark-results").join(&cpu_dir);
    std::fs::create_dir_all(&out_dir)
        .unwrap_or_else(|e| panic!("record: creating {}: {e}", out_dir.display()));
    let layouts_note = format!(
        "{} distinct randomized layouts (--layout-slot 0..{0}; nonstop 1 visit x {nonstop_samples} samples/layout)",
        args.layouts
    );
    let merged = crate::beside::join_layout_runs(&tsv_paths, &layouts_note);
    let samples_path = out_dir.join("bench-hashes.samples.tsv");
    std::fs::write(&samples_path, &merged)
        .unwrap_or_else(|e| panic!("record: writing {}: {e}", samples_path.display()));
    println!(
        "# Pooled samples (TSV) are in \"{}\" .",
        samples_path.display()
    );
    crate::map::write(&out_dir, None);
    crate::overview::refresh(&out_dir);
    let chart_path = out_dir.join("bench-hashes.chart.svg");
    if let Some(svg) = crate::chart::from_samples(samples_path.to_str().expect("UTF-8 path")) {
        std::fs::write(&chart_path, svg)
            .unwrap_or_else(|e| panic!("record: writing {}: {e}", chart_path.display()));
        println!("# Speed chart (SVG) is in \"{}\" .", chart_path.display());
    }
    if args.keep.is_none() {
        let _ = std::fs::remove_dir_all(&run_root);
    }
    0
}

/// `exe`, copied into a directory beside it named for its provenance
/// (`bench-hashes provenance`: the bench's commit and BLAKE3-Servil's, each with
/// its tree's state): a path kept from an earlier build still runs what it
/// names, and whoever holds the path can tell what it measures.
fn named_for_provenance(exe: &Path) -> PathBuf {
    let out = Command::new(exe)
        .arg("provenance")
        .output()
        .expect("the build runs");
    assert!(out.status.success(), "{} provenance failed", exe.display());
    let line = String::from_utf8(out.stdout).expect("UTF-8");
    let name = line.trim_end().replace("; ", "_").replace(' ', "-");
    let dir = exe.parent().expect("a directory").join(&name);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let named = dir.join(bin_name("bench-hashes"));
    std::fs::copy(exe, &named).unwrap_or_else(|e| panic!("{}: {e}", named.display()));
    let probe = exe.with_file_name(bin_name("default-profile-probe"));
    if probe.is_file() {
        let named_probe = dir.join(bin_name("default-profile-probe"));
        std::fs::copy(&probe, &named_probe)
            .unwrap_or_else(|e| panic!("{}: {e}", named_probe.display()));
    }
    eprintln!("build-against: {}", line.trim_end());
    named
}

/// Where `build-against` builds for `checkout`, inside `target`: its
/// bench-hashes-build, and, where the target directory is shared by every
/// checkout (CARGO_TARGET_DIR), a directory of the checkout's own in it.
/// Shared, three checkouts' builds once wrote one executable, so each
/// comparison of them ran one build against itself (BLAKE3 #196, the VM,
/// November 2).
fn build_against_dir(target: &Path, checkout: &Path, shared: bool) -> PathBuf {
    let dir = target.join("bench-hashes-build");
    if !shared {
        return dir;
    }
    let path = checkout.as_os_str().as_encoded_bytes();
    dir.join(&blake3::hash(path).to_hex()[..16])
}

/// The copy of the bench a build against BLAKE3-Servil compiles, in the build's
/// target directory: outside both checkouts, so neither reads as changed.
fn bench_copy(target: &Path) -> PathBuf {
    target.join("bench-src")
}

/// This bench, built against the BLAKE3-Servil checkout at `checkout` as it is:
/// its sources copied into the build's target directory (bench_copy),
/// Cargo pointed at the checkout for BLAKE3-Servil (and build.rs told where it
/// is, BENCH_HASHES_FORK), keeping this bench's clocks, a lock and a
/// target directory of the build's own (the committed lock is never
/// written); the executable's path. `check`'s two sides and the Mac
/// runner's benchmark jobs build this way, and so does a maintainer
/// measuring a working tree (`bench-hashes build-against DIR`).
pub fn build_against(checkout: &Path, bench: &Path, target: &Path, name: &str) -> PathBuf {
    let commit = git(checkout, &["rev-parse", "HEAD"]);
    let copy = bench_copy(target);
    copy_bench(bench, &copy);
    let (_crate_dir, pkg_name) = servil_crate(checkout);
    retarget_copy_manifests(&copy, pkg_name);
    let target = target.to_path_buf();
    let patch_fork = fork_patch(&copy, &checkout);
    // The side's lock: the bench's, with BLAKE3-Servil taken from the worktree.
    // Cargo patches at the locked version only, so a version or package-name
    // change wants `cargo update`.
    let mut update_args: Vec<&str> = vec!["--config", &patch_fork, "update", "--quiet"];
    if pkg_name == "blake3-servil" {
        update_args.extend(["-p", "blake3-servil"]);
    }
    let out = Command::new("cargo")
        .args(&update_args)
        .current_dir(&copy)
        .env("CARGO_TARGET_DIR", &target)
        .env("BENCH_HASHES_CHECKOUT", bench)
        .env("BENCH_HASHES_FORK", checkout)
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "check: {name}: cargo update: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exe = target.join("release").join(bin_name("bench-hashes"));
    let mut build_cmd = Command::new("cargo");
    build_cmd.args(["--config", &patch_fork]);
    #[cfg(windows)]
    {
        let map = exe.with_extension("map");
        build_cmd.args([
            "rustc",
            "--release",
            "--locked",
            "--quiet",
            "--bin",
            "bench-hashes",
            "--",
            "-Clink-arg=/BREPRO",
            &format!("-Clink-arg=/MAP:{}", map.display()),
        ]);
    }
    #[cfg(not(windows))]
    build_cmd.args(["build", "--release", "--locked", "--quiet"]);
    #[cfg(windows)]
    maybe_set_windows_prebuilt_nasm(&mut build_cmd);
    let out = build_cmd
        .current_dir(&copy)
        .env("CARGO_TARGET_DIR", &target)
        .env("BENCH_HASHES_CHECKOUT", bench)
        .env("BENCH_HASHES_FORK", checkout)
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "check: {name}: building bench-hashes against BLAKE3-Servil at {}:\n{}",
        &commit[..12],
        String::from_utf8_lossy(&out.stderr)
    );
    // BLAKE3-Servil must come from the side's checkout, never the commit the
    // bench's lock pins: Cargo names each package's source as it builds.
    let lock = std::fs::read_to_string(copy.join("Cargo.lock")).expect("the side's lock");
    let pkg_line = format!("name = \"{pkg_name}\"");
    let entry = lock
        .split("[[package]]")
        .find(|p| p.contains(&pkg_line))
        .unwrap_or_else(|| panic!("the lock names {pkg_name}"));
    assert!(
        !entry.contains("source = "),
        "check: {name}: the bench built {pkg_name} from its pinned source, not the checkout {}:\n{entry}",
        checkout.display()
    );
    require_sme2_kernel(&exe);
    // Also build the lightweight default-profile (`lto = false`) cross-crate
    // probe beside `bench-hashes` when present in this bench checkout.
    if copy.join("default-profile-probe").is_dir() {
        let out = Command::new("cargo")
            .args([
                "--config",
                &patch_fork,
                "build",
                "--profile",
                "release-nolto",
                "-p",
                "default-profile-probe",
                "--locked",
                "--quiet",
            ])
            .current_dir(&copy)
            .env("CARGO_TARGET_DIR", &target)
            .env("BENCH_HASHES_CHECKOUT", bench)
            .env("BENCH_HASHES_FORK", checkout)
            .output()
            .expect("cargo runs");
        assert!(
            out.status.success(),
            "check: {name}: building default-profile-probe against BLAKE3-Servil at {}:\n{}",
            &commit[..12],
            String::from_utf8_lossy(&out.stderr)
        );
        let probe_src = target
            .join("release-nolto")
            .join(bin_name("default-profile-probe"));
        let probe_dst = exe.with_file_name(bin_name("default-profile-probe"));
        std::fs::copy(&probe_src, &probe_dst)
            .unwrap_or_else(|e| panic!("{}: {e}", probe_dst.display()));
    }
    exe
}

/// Convert an MSVC / `lld-link` `/MAP:` file into canonical `nm`-style lines
/// (`<hex_addr> T|t <symbol>`) for every defined symbol in a `CODE` section
/// (`Publics by Value` as `T`, `Static symbols` as `t`), ignoring `DATA`
/// sections and header/footer lines.
pub(crate) fn parse_msvc_map(map: &str) -> String {
    let mut code_sections: BTreeSet<&str> = BTreeSet::new();
    let mut in_symbols = false;
    let mut is_static = false;
    let mut out = String::new();
    for line in map.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("Address") && trimmed.contains("Publics by Value") {
            in_symbols = true;
            is_static = false;
            continue;
        }
        if trimmed == "Static symbols" {
            in_symbols = true;
            is_static = true;
            continue;
        }
        if trimmed.starts_with("entry point at") {
            continue;
        }
        let fields: Vec<&str> = trimmed.split_whitespace().collect();
        if !in_symbols {
            // Section table row: `0001:00000000 00000057H .text CODE`
            if fields.len() >= 4 && fields[3] == "CODE" {
                if let Some((sec, _)) = fields[0].split_once(':') {
                    if sec.len() == 4 && sec.bytes().all(|b| b.is_ascii_hexdigit()) {
                        code_sections.insert(sec);
                    }
                }
            }
            continue;
        }
        // Symbol row: `0001:00000010 entry 0000000140001010 a.obj`
        if fields.len() >= 3
            && !fields[2].is_empty()
            && fields[2].bytes().all(|b| b.is_ascii_hexdigit())
        {
            if let Some((sec, _)) = fields[0].split_once(':') {
                if code_sections.contains(sec) {
                    let kind = if is_static { 't' } else { 'T' };
                    out.push_str(fields[2]);
                    out.push(' ');
                    out.push(kind);
                    out.push(' ');
                    out.push_str(fields[1]);
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// Defined-symbol table text in canonical `nm` line format: `nm` on Unix, or
/// the sibling `/MAP:` file parsed via [`parse_msvc_map`] on Windows.
fn symbol_table_output(exe: &Path) -> String {
    #[cfg(windows)]
    {
        let map_path = exe.with_extension("map");
        let raw = std::fs::read_to_string(&map_path).unwrap_or_else(|e| {
            panic!(
                "check: reading linker map {} for {}: {e}",
                map_path.display(),
                exe.display()
            )
        });
        parse_msvc_map(&raw)
    }
    #[cfg(not(windows))]
    {
        nm_output(exe)
    }
}

/// Run `nm` on `exe` and require success, returning its symbol table text.
#[cfg(not(windows))]
fn nm_output(exe: &Path) -> String {
    let out = Command::new("nm")
        .arg(exe)
        .output()
        .unwrap_or_else(|e| panic!("check: running nm on {}: {e}", exe.display()));
    assert!(
        out.status.success(),
        "check: nm failed on {}: {}",
        exe.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Whether `nm` output contains a defined text symbol (`t` or `T`) matching `needle`.
fn has_defined_text_symbol(nm: &str, needle: &str) -> bool {
    functions_named(nm)
        .into_iter()
        .any(|name| name.contains(needle))
}

/// On a CPU with SME2, the build must carry the SME2 kernel (BLAKE3-Servil
/// builds without it, with a warning, when the C compiler cannot assemble
/// SME2): a check would measure NEON alone and miss every SME2 change. The
/// kernel's own defined text symbol in the executable says whether it is there
/// (scanning raw bytes would match this check's own string literal in rodata).
fn require_sme2_kernel(exe: &Path) {
    let has_sme2 = if cfg!(target_os = "macos") {
        Command::new("sysctl")
            .args(["-n", "hw.optional.arm.FEAT_SME2"])
            .output()
            .is_ok_and(|o| o.stdout.trim_ascii() == b"1")
    } else {
        std::fs::read_to_string("/proc/cpuinfo").is_ok_and(|c| c.contains(" sme2"))
    };
    if !has_sme2 {
        return;
    }
    let nm = symbol_table_output(exe);
    // The kernel's name without its crate or Mach-O prefix:
    // `blake3_servil_` since BLAKE3 #164, `blake3_` before, leading `_` on macOS.
    assert!(
        has_defined_text_symbol(&nm, "sme2_hash16_chunks_512"),
        "check: this CPU has SME2, and BLAKE3-Servil was built without its SME2 kernel (no defined text symbol matching sme2_hash16_chunks_512 in {}): point CC at a compiler that assembles SME2 (CC=clang-19 on Debian 12)",
        exe.display()
    );
}

/// This bench's sources (including its `Cargo.lock`), copied file by file
/// where they differ (so Cargo sees only real changes while every build
/// starts from that bench revision's locked dependency graph); `target`,
/// results, and `tmp` stay the copy's.
fn copy_bench(from: &Path, to: &Path) {
    let skip = |p: &Path| {
        p.components().any(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some("target" | "benchmark-results" | ".git" | "tmp")
            )
        })
    };
    let mut wanted = BTreeSet::new();
    for entry in walk(from) {
        let relative = entry.strip_prefix(from).unwrap().to_path_buf();
        if skip(&relative) {
            continue;
        }
        wanted.insert(relative.clone());
        let dest = to.join(&relative);
        let bytes = std::fs::read(&entry).unwrap();
        if std::fs::read(&dest).ok().as_deref() != Some(&bytes[..]) {
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::write(&dest, bytes).unwrap();
        }
    }
    for entry in walk(to) {
        let relative = entry.strip_prefix(to).unwrap().to_path_buf();
        if !skip(&relative) && !wanted.contains(&relative) {
            std::fs::remove_file(&entry).unwrap();
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| {
                    matches!(
                        n.to_str(),
                        Some(".git" | "target" | "tmp" | "benchmark-results")
                    )
                }) {
                    continue;
                }
                files.extend(walk(&path));
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The functions `nm` lists (its `t` and `T` lines of three fields), each
/// once, sorted: what a layout's order file orders.
fn functions_named(nm: &str) -> Vec<&str> {
    nm.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 3 && matches!(f[1], "t" | "T")).then(|| f[2])
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Defined text symbols (`t` and `T` lines of three fields) in realized
/// address order: what proves two linker order files actually moved code.
fn defined_function_order(nm: &str) -> Vec<&str> {
    let mut entries: Vec<(u64, &str)> = nm
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() == 3 && matches!(f[1], "t" | "T") {
                let addr = u64::from_str_radix(f[0], 16).ok()?;
                Some((addr, f[2]))
            } else {
                None
            }
        })
        .collect();
    entries.sort_unstable();
    entries.into_iter().map(|(_, name)| name).collect()
}

/// Confirm that two linked layouts realized different relative function orders.
fn assert_distinct_realized_orders(first_nm: &str, other_nm: &str, first: &Path, other: &Path) {
    let first_order = defined_function_order(first_nm);
    let other_order = defined_function_order(other_nm);
    assert!(
        !first_order.is_empty(),
        "check: nm listed no defined functions in {}",
        first.display()
    );
    assert!(
        !other_order.is_empty(),
        "check: nm listed no defined functions in {}",
        other.display()
    );
    assert_ne!(
        first_order,
        other_order,
        "check: linker realized identical function order for {} and {}; the order file had no effect",
        first.display(),
        other.display()
    );
}

/// `exe` linked once per seed, its functions in a fresh random order
/// each (a linker order file: lld on Linux, ld's -order_file on macOS).
/// Cargo compiles and links the first seed's executable, through a `cc`
/// that keeps the link's arguments (keeping_cc) and with the link's
/// inputs left in place (rustc's -C save-temps); the other seeds run
/// that link again with their own order file (relink), which costs a
/// link where a compile cost about 18 s. The kept link run again with
/// the first seed's order must give Cargo's executable byte for byte,
/// and the call stops if it differs: every executable measured is the
/// one a compile with its order file would have made. Each relinked
/// layout's realized function order must also differ from the first
/// seed's, proving the linker honored the order file. On macOS rustc
/// strips debug symbols in a step after the link, outside the kept
/// link, so the layouts there are built unstripped (-C strip=none):
/// the same code and data, with the symbol table's debug entries left
/// in.
fn layouts(
    bench: &Path,
    cache: &Path,
    name: &str,
    exe: &Path,
    seeds: std::ops::Range<usize>,
) -> Vec<String> {
    let checkout = cache.join(name).join("src");
    layouts_with_fork(bench, cache, name, exe, seeds, Some(&checkout))
}

fn layouts_with_fork(
    bench: &Path,
    cache: &Path,
    name: &str,
    exe: &Path,
    seeds: std::ops::Range<usize>,
    fork: Option<&Path>,
) -> Vec<String> {
    let text = symbol_table_output(exe);
    let mut symbols = functions_named(&text);
    assert!(
        !symbols.is_empty(),
        "check: no defined functions found in {}",
        exe.display()
    );
    let side_dir = cache.join(name);
    let copy = bench_copy(&side_dir.join("target"));
    let patch_fork = fork.map(|checkout| fork_patch(&copy, checkout));
    let link = side_dir.join("link");
    let mut first_layout: Option<(PathBuf, PathBuf)> = None;
    let mut prior_layouts: Vec<(PathBuf, String)> = Vec::new();
    let mut exes = Vec::new();
    for seed in seeds {
        shuffle(&mut symbols, seed as u64);
        let order = side_dir.join(format!("order-{seed}.txt"));
        std::fs::write(&order, symbols.join("\n") + "\n").unwrap();
        let kept = side_dir.join(bin_name(&format!("bench-hashes-{seed}")));
        let map = kept.with_extension("map");
        if let Some((first_order, first_kept)) = &first_layout {
            let first_map = first_kept.with_extension("map");
            relink(&link, &copy, first_order, &order, &first_map, &map, &kept);
            let other_nm = symbol_table_output(&kept);
            for (prev_kept, prev_nm) in &prior_layouts {
                assert_distinct_realized_orders(prev_nm, &other_nm, prev_kept, &kept);
            }
            prior_layouts.push((kept.clone(), other_nm));
            exes.push(kept.display().to_string());
            continue;
        }
        let mut flags: Vec<String> = {
            #[cfg(target_os = "macos")]
            {
                vec![
                    format!("-Clink-arg=-Wl,-order_file,{}", order.display()),
                    "-Cstrip=none".into(),
                ]
            }
            #[cfg(windows)]
            {
                vec![
                    format!("-Clink-arg=/ORDER:@{}", order.display()),
                    format!("-Clink-arg=/MAP:{}", map.display()),
                    "-Clink-arg=/BREPRO".into(),
                    "-Clink-arg=/DEBUG:NONE".into(),
                    "-Clink-arg=/OPT:REF,NOICF".into(),
                ]
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            {
                let lld = lld_dir(cache);
                vec![
                    "-Clink-arg=-fuse-ld=lld".into(),
                    format!("-Clink-arg=-B{}", lld.display()),
                    format!("-Clink-arg=-Wl,--symbol-ordering-file={}", order.display()),
                    "-Clink-arg=-Wl,--no-warn-symbol-ordering".into(),
                ]
            }
        };
        flags.push(format!("-Clinker={}", keeping_cc(&link).display()));
        flags.push("-Csave-temps".into());
        let deps = side_dir.join("target").join("release").join("deps");
        forget_last_link(&deps);
        let mut layout_cmd = Command::new("cargo");
        if let Some(patch) = &patch_fork {
            layout_cmd.args(["--config", patch]);
        }
        layout_cmd
            .args([
                "rustc",
                "--release",
                "--locked",
                "--quiet",
                "--bin",
                "bench-hashes",
                "--",
            ])
            .args(&flags)
            .current_dir(&copy)
            .env("CARGO_TARGET_DIR", side_dir.join("target"))
            .env("BENCH_HASHES_CHECKOUT", bench);
        if let Some(checkout) = fork {
            layout_cmd.env("BENCH_HASHES_FORK", checkout);
        }
        #[cfg(windows)]
        maybe_set_windows_prebuilt_nasm(&mut layout_cmd);
        let out = layout_cmd.output().expect("cargo runs");
        assert!(
            out.status.success(),
            "check: linking {name} with seed {seed}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::copy(
            side_dir
                .join("target")
                .join("release")
                .join(bin_name("bench-hashes")),
            &kept,
        )
        .unwrap();
        let again = side_dir.join(bin_name("bench-hashes-again"));
        let again_map = again.with_extension("map");
        relink(&link, &copy, &order, &order, &map, &again_map, &again);
        let (cargos, ours) = (
            std::fs::read(&kept).unwrap(),
            std::fs::read(&again).unwrap(),
        );
        assert!(
            cargos == ours,
            "check: the kept link of {name} run again gave other bytes than Cargo's executable: {} bytes against {}, {} of them different, the first at {:?}; both are kept ({} and {}), the link's arguments in {}",
            ours.len(),
            cargos.len(),
            cargos.iter().zip(&ours).filter(|(a, b)| a != b).count(),
            cargos.iter().zip(&ours).position(|(a, b)| a != b),
            again.display(),
            kept.display(),
            link.display()
        );
        std::fs::remove_file(&again).unwrap();
        let _ = std::fs::remove_file(&again_map);
        let first_nm = symbol_table_output(&kept);
        assert!(
            !defined_function_order(&first_nm).is_empty(),
            "check: no defined functions found in {}",
            kept.display()
        );
        first_layout = Some((order, kept.clone()));
        prior_layouts.push((kept.clone(), first_nm));
        exes.push(kept.display().to_string());
    }
    exes
}

/// A `cc` in `dir` for rustc to link through: it writes the link's
/// arguments (one a line, `args.txt`) and its environment (`env`'s
/// lines, `env.txt`) beside itself, then links with the C compiler on
/// PATH as rustc would have.
#[cfg(unix)]
fn keeping_cc(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    let cc = dir.join("cc");
    std::fs::write(
        &cc,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"${0%/*}/args.txt\"\nenv > \"${0%/*}/env.txt\"\nexec cc \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    cc
}

#[cfg(windows)]
fn keeping_cc_with(dir: &Path, self_exe: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let wrapper = dir.join("keeping-linker.exe");
    std::fs::copy(self_exe, &wrapper).unwrap_or_else(|e| {
        panic!(
            "check: copying {} to {}: {e}",
            self_exe.display(),
            wrapper.display()
        )
    });
    let lld = windows_rust_lld();
    std::fs::write(dir.join("real-linker.txt"), lld.display().to_string()).unwrap();
    wrapper
}

#[cfg(windows)]
fn keeping_cc(dir: &Path) -> PathBuf {
    let me = std::env::current_exe().expect("current bench-hashes executable");
    keeping_cc_with(dir, &me)
}

#[cfg(not(any(unix, windows)))]
fn keeping_cc(_dir: &Path) -> PathBuf {
    panic!("check relinks each side with a function order, on Linux, macOS, and Windows only")
}

/// Locate rustc's bundled `rust-lld.exe` inside the active toolchain sysroot.
#[cfg(windows)]
fn windows_rust_lld() -> PathBuf {
    let sysroot_out = Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .expect("rustc --print sysroot");
    assert!(
        sysroot_out.status.success(),
        "check: rustc --print sysroot failed: {}",
        String::from_utf8_lossy(&sysroot_out.stderr)
    );
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot_out.stdout).trim());
    let vv_out = Command::new("rustc")
        .arg("-vV")
        .output()
        .expect("rustc -vV");
    assert!(vv_out.status.success(), "check: rustc -vV failed");
    let host = String::from_utf8_lossy(&vv_out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(str::trim)
        .expect("rustc -vV names host")
        .to_owned();
    let lld = sysroot
        .join("lib")
        .join("rustlib")
        .join(&host)
        .join("bin")
        .join("rust-lld.exe");
    assert!(
        lld.is_file(),
        "check: Windows relinking needs rust-lld.exe at {}",
        lld.display()
    );
    lld
}

/// Decode a Windows linker `@response-file` (UTF-16LE with BOM, as `rustc`
/// writes on MSVC targets, or UTF-8).
#[cfg(any(windows, test))]
fn decode_rsp_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) && (bytes.len() - 2) % 2 == 0 {
        let words: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&words).expect("valid UTF-16LE response file")
    } else {
        let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        String::from_utf8(slice.to_vec()).expect("valid UTF-8 response file")
    }
}

/// Split one Windows linker response-file line into arguments, keeping quoted
/// substrings (such as `/OUT:"C:\Build Output\bench.exe"` or
/// `"/OUT:C:\Build Output\bench.exe"`) intact as single tokens.
#[cfg(any(windows, test))]
fn split_windows_rsp_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in line.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch.is_whitespace() && !in_quotes {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Extract the `/OUT:<path>` target from direct Windows linker args or kept
/// response-file text (case-insensitive, UTF-8 safe, preserving spaces inside
/// quoted paths).
#[cfg(any(windows, test))]
fn extract_windows_out_path(args: &[String], rsp_texts: &[String]) -> Option<String> {
    let parse_token = |tok: &str| -> Option<String> {
        let stripped = tok.trim().trim_matches('"');
        let prefix = stripped.get(..5)?;
        if prefix.eq_ignore_ascii_case("/out:") || prefix.eq_ignore_ascii_case("-out:") {
            return Some(stripped[5..].trim_matches('"').to_owned());
        }
        None
    };
    for arg in args {
        if let Some(p) = parse_token(arg) {
            return Some(p);
        }
    }
    for text in rsp_texts {
        for line in text.lines() {
            for tok in split_windows_rsp_tokens(line) {
                if let Some(p) = parse_token(&tok) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Parse a dotted version directory name (such as `10.0.26100.0` or `14.44.35207`)
/// into numeric components so newer versions sort cleanly past shorter strings.
#[cfg(any(windows, test))]
fn version_key(path: &Path) -> Vec<u64> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|s| {
            s.split('.')
                .map(|p| p.parse::<u64>().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// On Windows hosts without `nasm.exe` on `PATH` (such as `zeus`), default
/// `AWS_LC_SYS_PREBUILT_NASM=1` when unset so `aws-lc-sys` builds cleanly.
#[cfg(windows)]
fn maybe_set_windows_prebuilt_nasm(cmd: &mut Command) {
    if std::env::var_os("AWS_LC_SYS_PREBUILT_NASM").is_some() {
        return;
    }
    let has_nasm = std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join("nasm.exe").is_file()));
    if !has_nasm {
        cmd.env("AWS_LC_SYS_PREBUILT_NASM", "1");
    }
}

/// Discover MSVC + Windows Kits `x64` library directories when `LIB` is unset
/// (e.g. plain PowerShell or Git Bash shells outside a VS Developer Prompt).
#[cfg(windows)]
fn discover_msvc_lib_env() -> Option<String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let pf86 = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let vswhere = pf86
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if vswhere.is_file() {
        if let Ok(out) = Command::new(&vswhere)
            .args([
                "-utf8",
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ])
            .output()
        {
            if out.status.success() {
                let root = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
                let msvc_dir = root.join("VC").join("Tools").join("MSVC");
                if let Ok(entries) = std::fs::read_dir(&msvc_dir) {
                    let mut vers: Vec<PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.join("lib").join("x64").is_dir())
                        .collect();
                    vers.sort_by_key(|p| version_key(p));
                    if let Some(latest) = vers.pop() {
                        dirs.push(latest.join("lib").join("x64"));
                    }
                }
            }
        }
    }
    let kits = pf86.join("Windows Kits").join("10").join("Lib");
    if let Ok(entries) = std::fs::read_dir(&kits) {
        let mut vers: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("um").join("x64").is_dir() && p.join("ucrt").join("x64").is_dir())
            .collect();
        vers.sort_by_key(|p| version_key(p));
        if let Some(latest) = vers.pop() {
            dirs.push(latest.join("ucrt").join("x64"));
            dirs.push(latest.join("um").join("x64"));
        }
    }
    if dirs.is_empty() {
        return None;
    }
    Some(
        dirs.into_iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(";"),
    )
}

/// Whether this process was launched as our copied `keeping-linker.exe` wrapper.
#[cfg(windows)]
pub fn is_keeping_linker() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.file_stem()
                .map(|s| s.eq_ignore_ascii_case("keeping-linker"))
        })
        .unwrap_or(false)
}

/// Windows `-Clinker=` wrapper: saves the link's arguments (copying any
/// ephemeral `@response-file` into UTF-8 `rsp-<i>.txt`) and environment beside
/// itself, then invokes `rust-lld.exe -flavor link`.
#[cfg(windows)]
pub fn run_keeping_linker() -> i32 {
    let me = std::env::current_exe().expect("keeping-linker current_exe");
    let dir = me.parent().expect("keeping-linker dir");
    let real_linker = PathBuf::from(
        std::fs::read_to_string(dir.join("real-linker.txt"))
            .expect("real-linker.txt")
            .trim(),
    );
    let mut kept_args: Vec<String> = Vec::new();
    let mut forward_args: Vec<String> = Vec::new();
    let mut rsp_idx = 0usize;
    for arg_os in std::env::args_os().skip(1) {
        let arg = arg_os.to_string_lossy().into_owned();
        if let Some(rsp_path) = arg.strip_prefix('@') {
            let raw = std::fs::read(rsp_path)
                .unwrap_or_else(|e| panic!("keeping-linker: reading {rsp_path}: {e}"));
            let text = decode_rsp_bytes(&raw);
            let kept_rsp = dir.join(format!("rsp-{rsp_idx}.txt"));
            rsp_idx += 1;
            std::fs::write(&kept_rsp, &text).unwrap();
            let at_kept = format!("@{}", kept_rsp.display());
            kept_args.push(at_kept.clone());
            forward_args.push(at_kept);
        } else {
            kept_args.push(arg.clone());
            forward_args.push(arg);
        }
    }
    std::fs::write(dir.join("args.nul"), kept_args.join("\0")).unwrap();

    let mut env_pairs: Vec<(String, String)> = std::env::vars().collect();
    let has_lib = env_pairs
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("LIB") && !v.trim().is_empty());
    if !has_lib {
        if let Some(lib) = discover_msvc_lib_env() {
            env_pairs.retain(|(k, _)| !k.eq_ignore_ascii_case("LIB"));
            env_pairs.push(("LIB".into(), lib));
        }
    }
    let env_blob: String = env_pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\0");
    std::fs::write(dir.join("env.nul"), env_blob).unwrap();

    let status = Command::new(&real_linker)
        .args(["-flavor", "link"])
        .args(&forward_args)
        .env_clear()
        .envs(env_pairs)
        .status()
        .unwrap_or_else(|e| panic!("keeping-linker: running {}: {e}", real_linker.display()));
    status.code().unwrap_or(1)
}

/// What the last kept link left in `deps`, removed: the directories of
/// rustc's -C save-temps (each named `rustc` and six characters), whose
/// inputs served that link alone, and the bench's linked executables
/// (`bench_hashes-` and a hash), so that Cargo links again whatever it
/// holds fresh.
fn forget_last_link(deps: &Path) {
    for entry in std::fs::read_dir(deps).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() == 11 && name.starts_with("rustc") && entry.path().is_dir() {
            std::fs::remove_dir_all(entry.path()).unwrap();
        } else if name.starts_with("bench_hashes-")
            && (!name.contains('.')
                || (cfg!(windows)
                    && (name.ends_with(".exe")
                        || name.ends_with(".pdb")
                        || name.ends_with(".map"))))
        {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }
}

/// The arguments of a kept link (`args`, one a line) with `order` in the
/// place of `first_order`.
#[cfg(any(not(windows), test))]
fn relink_args(args: &str, first_order: &str, order: &str) -> Vec<String> {
    args.lines()
        .map(|arg| arg.replace(first_order, order))
        .collect()
}

/// The variables of `env`'s output: a line `NAME=value` starts one, and
/// a line without a name before its `=` continues the value above (a
/// value holding a line break).
#[cfg(any(not(windows), test))]
fn kept_environment(env: &str) -> Vec<(String, String)> {
    let mut variables: Vec<(String, String)> = Vec::new();
    for line in env.lines() {
        match line.split_once('=') {
            Some((name, value))
                if !name.is_empty() && !name.contains(|c: char| c.is_whitespace()) =>
            {
                variables.push((name.into(), value.into()))
            }
            _ => {
                let (_, value) = variables
                    .last_mut()
                    .expect("env's first line names a variable");
                value.push('\n');
                value.push_str(line);
            }
        }
    }
    variables
}

/// The link kept in `dir` (keeping_cc) run again, from the directory
/// `from` in the environment rustc gave it, with `order` in the place of
/// `first_order`. It writes where the kept link wrote (a Mach-O
/// executable's signature names its file), and `out` gets a copy.
#[cfg(not(windows))]
fn relink(
    dir: &Path,
    from: &Path,
    first_order: &Path,
    order: &Path,
    _first_map: &Path,
    _map: &Path,
    out: &Path,
) {
    let args = std::fs::read_to_string(dir.join("args.txt")).expect("the kept link's arguments");
    let args = relink_args(
        &args,
        &first_order.display().to_string(),
        &order.display().to_string(),
    );
    let written = args
        .iter()
        .position(|arg| arg == "-o")
        .map(|o| &args[o + 1])
        .expect("the kept link names its executable after -o");
    let env = std::fs::read_to_string(dir.join("env.txt")).expect("the kept link's environment");
    let done = Command::new("cc")
        .args(&args)
        .env_clear()
        .envs(kept_environment(&env))
        .current_dir(from)
        .output()
        .expect("cc runs");
    assert!(
        done.status.success(),
        "check: linking {} again with {}:\n{}",
        out.display(),
        order.display(),
        String::from_utf8_lossy(&done.stderr)
    );
    std::fs::copy(written, out).unwrap();
}

#[cfg(windows)]
fn relink(
    dir: &Path,
    from: &Path,
    first_order: &Path,
    order: &Path,
    first_map: &Path,
    map: &Path,
    out: &Path,
) {
    let real_linker = PathBuf::from(
        std::fs::read_to_string(dir.join("real-linker.txt"))
            .expect("the kept real-linker path")
            .trim(),
    );
    let first_order_s = first_order.display().to_string();
    let order_s = order.display().to_string();
    let first_map_s = first_map.display().to_string();
    let map_s = map.display().to_string();
    let raw_args = std::fs::read_to_string(dir.join("args.nul")).expect("the kept link's args.nul");
    let mut args: Vec<String> = Vec::new();
    let mut rsp_texts: Vec<String> = Vec::new();
    let mut rsp_idx = 0usize;
    for arg in raw_args.split('\0').filter(|a| !a.is_empty()) {
        if let Some(rsp_path) = arg.strip_prefix('@') {
            let text = std::fs::read_to_string(rsp_path)
                .unwrap_or_else(|e| panic!("check: reading kept response file {rsp_path}: {e}"));
            let replaced = text
                .replace(&first_order_s, &order_s)
                .replace(&first_map_s, &map_s);
            let relink_rsp = dir.join(format!("rsp-relink-{rsp_idx}.txt"));
            rsp_idx += 1;
            std::fs::write(&relink_rsp, &replaced).unwrap();
            rsp_texts.push(replaced);
            args.push(format!("@{}", relink_rsp.display()));
        } else {
            args.push(
                arg.replace(&first_order_s, &order_s)
                    .replace(&first_map_s, &map_s),
            );
        }
    }
    let written_raw = extract_windows_out_path(&args, &rsp_texts)
        .expect("the kept Windows link names its executable after /OUT:");
    let written = {
        let p = PathBuf::from(&written_raw);
        if p.is_relative() {
            from.join(p)
        } else {
            p
        }
    };
    let raw_env = std::fs::read_to_string(dir.join("env.nul")).expect("the kept link's env.nul");
    let env: Vec<(String, String)> = raw_env
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let done = Command::new(&real_linker)
        .args(["-flavor", "link"])
        .args(&args)
        .env_clear()
        .envs(env)
        .current_dir(from)
        .output()
        .unwrap_or_else(|e| panic!("check: running {}: {e}", real_linker.display()));
    assert!(
        done.status.success(),
        "check: linking {} again with {}:\n{}\n{}",
        out.display(),
        order.display(),
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
    std::fs::copy(&written, out).unwrap_or_else(|e| {
        panic!(
            "check: copying {} to {}: {e}",
            written.display(),
            out.display()
        )
    });
}

/// A directory holding `ld.lld`, for the C compiler's -B (Linux): the one
/// on PATH, else the newest versioned one.
#[cfg(not(windows))]
fn lld_dir(cache: &Path) -> PathBuf {
    let link = cache.join("lld").join("ld.lld");
    if link.exists() {
        return link.parent().unwrap().to_path_buf();
    }
    let found = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("ld.lld"))
                .find(|p| p.exists())
        })
        .or_else(|| {
            let mut v: Vec<PathBuf> = std::fs::read_dir("/usr/bin")
                .ok()?
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("ld.lld-"))
                })
                .collect();
            v.sort();
            v.pop()
        })
        .expect("check: relinking needs ld.lld (apt install lld)");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    // The relinking runs on Linux (ld.lld) and macOS (its linker's order
    // file); elsewhere check stops here.
    #[cfg(unix)]
    std::os::unix::fs::symlink(found, &link).unwrap();
    #[cfg(not(unix))]
    panic!(
        "check relinks each side with a function order, on Linux and macOS only; {} is the ld.lld found",
        found.display()
    );
    #[cfg(unix)]
    link.parent().unwrap().to_path_buf()
}

/// Fisher-Yates with a small deterministic generator: the same seed gives
/// the same order on every machine.
fn shuffle(items: &mut [&str], seed: u64) {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for i in (1..items.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

/// Cargo's `--config` patch for a fork checkout. Each side's bench keeps
/// its own clocks, so their timing and summary rules are its.
fn fork_patch(copy: &Path, checkout: &Path) -> String {
    let manifest =
        std::fs::read_to_string(copy.join("Cargo.toml")).expect("the bench's Cargo.toml");
    let section = manifest
        .split("[dependencies.blake3-servil]")
        .nth(1)
        .expect("Cargo.toml names blake3-servil's dependency");
    let git = section
        .lines()
        .find_map(|l| l.trim().strip_prefix("git = "))
        .expect("blake3-servil comes by git")
        .trim_matches('"');
    let (dir, pkg_name) = servil_crate(checkout);
    let escaped = dir.display().to_string().replace('\\', "\\\\");
    format!("patch.\"{git}\".{pkg_name}.path=\"{escaped}\"")
}

/// Retarget the temporary bench copy's `[dependencies.blake3-servil]` entries
/// (root `Cargo.toml` and `default-profile-probe/Cargo.toml`) to `package =
/// "blake3-servil-multithreaded"` when building against a post-BLAKE3#852
/// checkout, keeping Rust `blake3_servil::` imports unchanged across both
/// pre-#852 (`blake3-servil`) and post-#852 (`blake3-servil-multithreaded`)
/// commits.
fn retarget_copy_manifests(copy: &Path, pkg_name: &str) {
    if pkg_name == "blake3-servil" {
        return;
    }
    let root_path = copy.join("Cargo.toml");
    let root_toml = std::fs::read_to_string(&root_path).expect("the bench copy's Cargo.toml");
    let pkg_line = format!("package = \"{pkg_name}\"");
    if !root_toml.contains(&pkg_line) {
        let updated = root_toml.replacen(
            "[dependencies.blake3-servil]\n",
            &format!("[dependencies.blake3-servil]\n{pkg_line}\n"),
            1,
        );
        assert_ne!(
            updated, root_toml,
            "missing [dependencies.blake3-servil] in bench copy"
        );
        std::fs::write(&root_path, updated).expect("write retargeted bench copy Cargo.toml");
    }
    let probe_path = copy.join("default-profile-probe/Cargo.toml");
    if probe_path.is_file() {
        let probe_toml =
            std::fs::read_to_string(&probe_path).expect("the bench copy's probe Cargo.toml");
        if !probe_toml.contains(&pkg_line) {
            let updated = probe_toml.replacen(
                "blake3-servil = { ",
                &format!("blake3-servil = {{ {pkg_line}, "),
                1,
            );
            assert_ne!(
                updated, probe_toml,
                "missing blake3-servil dep in probe Cargo.toml"
            );
            std::fs::write(&probe_path, updated)
                .expect("write retargeted default-profile-probe Cargo.toml");
        }
    }
}

/// Where the multithreaded BLAKE3-Servil crate sits in a checkout of
/// BLAKE3-Servil's repository, and its Cargo package name:
/// - `threads/` named `blake3-servil-multithreaded` (BLAKE3 #852 and later),
/// - `threads/` named `blake3-servil` (BLAKE3 #335 through 0.21.x), or
/// - repository root named `blake3-servil` (pre-#335 single-crate layout).
fn servil_crate(checkout: &Path) -> (std::path::PathBuf, &'static str) {
    let pkg_name = |dir: &Path| -> Option<&'static str> {
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
        let name = manifest
            .lines()
            .skip_while(|l| l.trim() != "[package]")
            .find_map(|l| l.trim().strip_prefix("name = "))?
            .trim_matches('"');
        match name {
            "blake3-servil-multithreaded" => Some("blake3-servil-multithreaded"),
            "blake3-servil" => Some("blake3-servil"),
            _ => None,
        }
    };
    for dir in [checkout.to_owned(), checkout.join("threads")] {
        if let Some(name) = pkg_name(&dir) {
            return (dir, name);
        }
    }
    panic!(
        "{}: no crate named blake3-servil or blake3-servil-multithreaded at its root or in threads/",
        checkout.display()
    );
}

#[cfg(test)]
mod tests {
    /// A kept link run again takes its own order file and keeps every
    /// other argument, the executable it writes among them.
    #[test]
    fn a_relink_changes_the_order_file_alone() {
        let kept = "-m64\n/t/deps/bench.o\n-Wl,--symbol-ordering-file=/t/old/order-0.txt\n-o\n/t/deps/bench_hashes-1f\n-nodefaultlibs\n";
        assert_eq!(
            super::relink_args(kept, "/t/old/order-0.txt", "/t/old/order-7.txt"),
            [
                "-m64",
                "/t/deps/bench.o",
                "-Wl,--symbol-ordering-file=/t/old/order-7.txt",
                "-o",
                "/t/deps/bench_hashes-1f",
                "-nodefaultlibs"
            ]
        );
        let mac = "-Wl,-order_file,/t/new/order-4.txt\n-o\n/t/deps/bench_hashes-2a\n";
        assert_eq!(
            super::relink_args(mac, "/t/new/order-4.txt", "/t/new/order-5.txt"),
            [
                "-Wl,-order_file,/t/new/order-5.txt",
                "-o",
                "/t/deps/bench_hashes-2a"
            ]
        );
    }

    /// A kept environment gives each variable its whole value: one
    /// holding `=`, an empty one, and one holding a line break.
    #[test]
    fn a_kept_environment_keeps_each_value_whole() {
        let env = "LC_ALL=C\nFLAGS=-a=b -c\nEMPTY=\nNOTE=first line\nsecond line\nPATH=/x:/y\n";
        let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(n, x)| (n.to_string(), x.to_string()))
                .collect()
        };
        assert_eq!(
            super::kept_environment(env),
            pairs(&[
                ("LC_ALL", "C"),
                ("FLAGS", "-a=b -c"),
                ("EMPTY", ""),
                ("NOTE", "first line\nsecond line"),
                ("PATH", "/x:/y")
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_probe_compares_accepted_pairs_and_preserves_the_child_status() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bench-probe-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let kept = dir.join("samples");
        std::fs::create_dir_all(kept.join("retried")).unwrap();
        for name in [
            "run-001-old.tsv",
            "run-002-new.tsv",
            "run-003-new.tsv",
            "run-004-old.tsv",
            "run-005-old.tsv",
            "run-006-new.tsv",
            "sizes.tsv",
            "retried/run-007-old.tsv",
            "retried/run-008-new.tsv",
        ] {
            std::fs::write(kept.join(name), "fixed input").unwrap();
        }
        let exe = dir.join("compare-child");
        let expected = [
            "compare".to_owned(),
            kept.join("run-001-old.tsv").display().to_string(),
            kept.join("run-004-old.tsv").display().to_string(),
            kept.join("run-005-old.tsv").display().to_string(),
            "--".to_owned(),
            kept.join("run-002-new.tsv").display().to_string(),
            kept.join("run-003-new.tsv").display().to_string(),
            kept.join("run-006-new.tsv").display().to_string(),
        ]
        .join("\n")
            + "\n";
        for code in [0, 7, 101] {
            std::fs::write(
                &exe,
                format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > arguments.txt\nexit {code}\n"),
            )
            .unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(super::report_probe(&exe, &dir, &kept), code);
            assert_eq!(
                std::fs::read_to_string(dir.join("arguments.txt")).unwrap(),
                expected
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The patch points at the crate named blake3-servil: the checkout's
    /// root for one crate, threads/ where the root is the core (BLAKE3
    /// #335); a threads/ of another name is passed over.
    #[test]
    fn the_patch_points_at_the_crate_named_blake3_servil() {
        let dir = std::env::temp_dir().join(format!("bench-servil-crate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |sub: &str, name: &str| {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(
                dir.join(sub).join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\nversion = \"0.8.0+dev\"\n\n[dependencies]\nname = \"blake3-servil\"\n"),
            )
            .unwrap();
        };
        write("one", "blake3-servil");
        write("one/threads", "something-else");
        assert_eq!(
            super::servil_crate(&dir.join("one")),
            (dir.join("one"), "blake3-servil")
        );
        write("two", "blake3-servil-core");
        write("two/threads", "blake3-servil");
        assert_eq!(
            super::servil_crate(&dir.join("two")),
            (dir.join("two/threads"), "blake3-servil")
        );
        write("three", "blake3-servil-core");
        write("three/threads", "blake3-servil-multithreaded");
        assert_eq!(
            super::servil_crate(&dir.join("three")),
            (dir.join("three/threads"), "blake3-servil-multithreaded")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// --fork takes a checkout of either shape by its root (BLAKE3 #335:
    /// the root of two crates is blake3-servil-core, and the hook, the
    /// runner and CONTRIBUTING all name the root), and stops on a
    /// directory that holds no crate named blake3-servil.
    #[test]
    fn fork_names_a_checkout_of_one_crate_or_two_by_its_root() {
        let dir = std::env::temp_dir().join(format!("bench-fork-checkout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |sub: &str, name: &str| {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(
                dir.join(sub).join("Cargo.toml"),
                format!("[package]\nname = \"{name}\"\nversion = \"0.9.0+dev\"\n"),
            )
            .unwrap();
        };
        write("one", "blake3-servil");
        write("two", "blake3-servil-core");
        write("two/threads", "blake3-servil");
        write("other", "blake3-servil-core");
        let canonical = |sub: &str| super::canonicalize_path(&dir.join(sub)).unwrap();
        assert_eq!(super::fork_checkout(&dir.join("one")), canonical("one"));
        assert_eq!(super::fork_checkout(&dir.join("two")), canonical("two"));
        let refused = std::panic::catch_unwind(|| super::fork_checkout(&dir.join("other")));
        assert!(
            refused.is_err(),
            "a core with no blake3-servil beside it is no checkout to check"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_bench_is_compared_even_when_the_library_is_identical() {
        use super::unchanged_inputs;
        assert!(unchanged_inputs(false, None));
        assert!(!unchanged_inputs(true, None));
        assert!(
            !unchanged_inputs(false, Some("previous-bench")),
            "different instruments need measurement even with the same library"
        );
        assert!(!unchanged_inputs(true, Some("previous-bench")));
    }

    /// Each checkout builds in a directory of its own where the target
    /// directory is shared, and in its own target's bench-hashes-build
    /// where it isn't.
    #[test]
    fn checkouts_sharing_a_target_directory_build_apart() {
        use super::build_against_dir;
        use std::path::Path;
        let shared = Path::new("/tmp/shared-target");
        let (a, b) = (Path::new("/w/probe"), Path::new("/w/base"));
        assert_ne!(
            build_against_dir(shared, a, true),
            build_against_dir(shared, b, true)
        );
        assert_eq!(
            build_against_dir(shared, a, true),
            build_against_dir(shared, a, true)
        );
        assert!(build_against_dir(shared, a, true).starts_with(shared.join("bench-hashes-build")));
        assert_eq!(
            build_against_dir(&a.join("target"), a, false),
            a.join("target/bench-hashes-build")
        );
    }

    /// `check` and `build-against` build the bench in the current directory:
    /// this checkout is one; an empty directory and another package aren't.
    #[test]
    fn only_a_bench_checkout_is_taken_for_the_bench() {
        use super::is_bench_checkout;
        assert_eq!(
            is_bench_checkout(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))),
            Ok(())
        );
        let dir = std::env::temp_dir().join(format!("bench-checkout-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        assert!(is_bench_checkout(&dir)
            .unwrap_err()
            .contains("has no Cargo.toml"));
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"other\"\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert!(is_bench_checkout(&dir)
            .unwrap_err()
            .contains("is not a bench-hashes checkout"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clean checkout's working tree is its HEAD (so an A/A's sides name
    /// one commit and read as one build); a changed one is a commit of the
    /// change on top of HEAD, the same commit each time for one tree.
    #[test]
    fn a_clean_working_tree_is_its_head() {
        let repo = std::env::temp_dir().join(format!("wt-commit-test-{}", std::process::id()));
        std::fs::create_dir_all(&repo).unwrap();
        let run = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t.invalid")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t.invalid")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        run(&["init", "-q"]);
        std::fs::write(repo.join("a"), "one").unwrap();
        // As every checkout of BLAKE3-Servil, target/ ignored (the index copy
        // lives there).
        std::fs::write(repo.join(".gitignore"), "target\n").unwrap();
        run(&["add", "a", ".gitignore"]);
        run(&["commit", "-q", "-m", "one"]);
        let head = run(&["rev-parse", "HEAD"]);
        assert_eq!(super::working_tree_commit(&repo), head);
        std::fs::write(repo.join("a"), "two").unwrap();
        let changed = super::working_tree_commit(&repo);
        assert_ne!(changed, head);
        assert_eq!(run(&["rev-parse", &format!("{changed}^")]), head);
        assert_eq!(
            super::working_tree_commit(&repo),
            changed,
            "one tree, one commit"
        );
        std::fs::remove_dir_all(&repo).unwrap();
    }

    /// A named scope reads as its points, and a long summary list says
    /// how many it left out.
    #[test]
    fn named_scopes_and_summaries_read_as_written() {
        assert_eq!(
            super::scope_points(&" 2 KiB, idle 2 KiB,,brief idle 3 KiB ".to_string()),
            ["2 KiB", "idle 2 KiB", "brief idle 3 KiB"]
        );
        assert_eq!(
            super::first_of(&["a".to_string(), "b".to_string()], 12),
            "a, b"
        );
        assert_eq!(
            super::first_of(&(0..15).map(|n| n.to_string()).collect::<Vec<_>>(), 12),
            "0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, and 3 more"
        );
    }

    /// Across two benches the comparison runs the contenders the older one
    /// lists: a bench that lacks one leaves it out, the rest in the
    /// subjects' own order, and a bench that lists them all keeps all.
    #[test]
    fn an_older_bench_compares_the_contenders_it_knows() {
        let one_thread_alone = "  blake3-official      BLAKE3 official        available\n  blake3-servil-st     BLAKE3-Servil st       available\n  sha256               SHA-256                available\n";
        assert_eq!(
            super::shared_subjects(one_thread_alone),
            ["blake3-servil-st"]
        );
        let both =
            format!("{one_thread_alone}  blake3-servil-mt     BLAKE3-Servil mt       available\n");
        assert_eq!(super::shared_subjects(&both), super::SUBJECTS);
        // A name inside another word is no contender of that bench.
        assert!(super::shared_subjects("  not-blake3-servil-st  x  available\n").is_empty());
    }

    // The shuffle's orders of "abcdefgh" for seeds 0 to 3, computed apart from
    // it (the same generator and Fisher-Yates, written in Python).
    const ORDER_0: &str = "ecfhadgb";
    const ORDER_1: &str = "acbhdfeg";
    const ORDER_2: &str = "ehfbagcd";
    const ORDER_3: &str = "bfgchdea";

    /// The layouts' shuffle: a permutation, the same for a seed on every
    /// machine (these orders are fixed here), another for another seed. A
    /// shuffle that did nothing would make every "layout" one layout, with
    /// no check the wiser.
    #[test]
    fn the_shuffle_is_a_fixed_permutation_for_each_seed() {
        let order = |seed: u64| {
            let mut items = ["a", "b", "c", "d", "e", "f", "g", "h"];
            super::shuffle(&mut items, seed);
            items.concat()
        };
        let sorted = |s: &str| {
            let mut c: Vec<char> = s.chars().collect();
            c.sort();
            c.into_iter().collect::<String>()
        };
        let orders: Vec<String> = (0..4).map(order).collect();
        for o in &orders {
            assert_eq!(sorted(o), "abcdefgh", "a permutation: {o}");
        }
        assert_eq!(orders, [ORDER_0, ORDER_1, ORDER_2, ORDER_3]);
        // Over 64 seeds every item is seen in every place: no place is fixed.
        for place in 0..8 {
            let seen: std::collections::BTreeSet<char> = (0..64)
                .map(|seed| order(seed).chars().nth(place).unwrap())
                .collect();
            assert_eq!(seen.len(), 8, "place {place} takes every item: {seen:?}");
        }
    }

    /// The change's summary: whether the trees differ, read from a
    /// repository made here.
    #[test]
    fn a_change_is_summarized_from_its_diff() {
        let dir = std::env::temp_dir().join(format!("bench-check-summary-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("a.rs"), "fn one() {\n    1;\n}\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        git(&["tag", "first"]);
        assert!(
            !super::change_summary(&dir, "first", "first"),
            "the same tree: no change"
        );
        std::fs::write(dir.join("a.rs"), "fn one() {\n    2;\n}\n").unwrap();
        git(&["commit", "-q", "-am", "two"]);
        assert!(
            super::change_summary(&dir, "first", "HEAD"),
            "a changed line: a change"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The summary's lines, exactly: the totals over the files, each file
    /// with its counts, and each item the hunks sit in once; a hunk with no
    /// item names none, and an unchanged tree has no line.
    #[test]
    fn the_summary_counts_lines_and_names_each_item_once() {
        let numstat = "3\t1\tsrc/a.rs\n10\t0\tsrc/b.rs\n";
        let diff = "@@ -1 +1 @@ fn one() {\n-x\n+y\n@@ -9 +9,2 @@ fn one() {\n+z\n@@ -20 +21 @@\n+w\n@@ -30 +32 @@ impl Two {\n+v\n";
        assert_eq!(
            super::summary_lines(numstat, diff),
            [
                "check: the change touches 13 added and 1 deleted lines in 2 files: src/a.rs (+3/-1), src/b.rs (+10/-0)",
                "check: its hunks sit in: fn one() {, impl Two {",
            ]
        );
        assert_eq!(
            super::summary_lines("1\t1\tREADME.md\n", "@@ -1 +1 @@\n-a\n+b\n"),
            ["check: the change touches 1 added and 1 deleted lines in 1 files: README.md (+1/-1)"],
            "a hunk outside any item: no second line"
        );
        assert!(super::summary_lines("", "").is_empty());
        assert!(super::summary_lines("  \n", "").is_empty());
    }

    /// The functions a layout orders: nm's text symbols, local and global,
    /// each once, sorted; data, undefined names and other lines left out.
    #[test]
    fn a_layout_orders_nms_functions() {
        let nm = "0000000000001000 T main\n0000000000002000 t helper\n0000000000003000 D data\n                 U extern_fn\n0000000000004000 t helper\n0000000000005000 T with extra field\n";
        assert_eq!(super::functions_named(nm), ["helper", "main"]);
    }

    /// A list's first few, and how many more: nothing more said where the
    /// list is exactly as long as asked.
    #[test]
    fn a_long_list_says_how_many_more() {
        let items: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(super::first_of(&items, 3), "a, b, c");
        assert_eq!(super::first_of(&items, 2), "a, b, and 1 more");
        assert_eq!(super::first_of(&items, 5), "a, b, c");
    }

    /// The bench's copy for a side: every source file and `Cargo.lock` follow
    /// the source revision (so warm caches and fresh preparations start from
    /// the same locked non-Servil dependency graph even when the manifest stays
    /// unchanged); unchanged files keep their timestamps, dropped files are
    /// removed, and `target` / `benchmark-results` stay the copy's.
    #[test]
    fn the_benchs_copy_follows_its_sources_and_source_lock() {
        let dir = std::env::temp_dir().join(format!("bench-check-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, to, fresh) = (dir.join("from"), dir.join("to"), dir.join("fresh"));
        let write = |p: std::path::PathBuf, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write(from.join("src/main.rs"), "one");
        write(from.join("Cargo.toml"), "manifest");
        write(
            from.join("Cargo.lock"),
            "[[package]]\nname = \"dep\"\nversion = \"1.0.0\"\n",
        );
        write(from.join("target/built"), "never copied");
        write(from.join("benchmark-results/m/x.tsv"), "never copied");
        write(from.join("tmp/scratch"), "never copied");
        super::copy_bench(&from, &to);
        let read = |base: &std::path::Path, p: &str| std::fs::read_to_string(base.join(p)).ok();
        assert_eq!(read(&to, "src/main.rs").as_deref(), Some("one"));
        assert_eq!(read(&to, "Cargo.toml").as_deref(), Some("manifest"));
        assert!(read(&to, "Cargo.lock").unwrap().contains("1.0.0"));
        assert_eq!(read(&to, "target/built"), None);
        assert_eq!(read(&to, "benchmark-results/m/x.tsv"), None);
        assert_eq!(read(&to, "tmp/scratch"), None);

        // Revision 2 changes only a non-Servil lock entry while Cargo.toml stays
        // identical; warm `to` also holds cached target artifacts and a dropped file.
        write(to.join("target/its-build"), "kept");
        write(to.join("benchmark-results/its-run"), "kept");
        write(to.join("src/gone.rs"), "the source no longer has this");
        write(from.join("src/main.rs"), "two");
        write(
            from.join("Cargo.lock"),
            "[[package]]\nname = \"dep\"\nversion = \"1.0.1\"\n",
        );
        let untouched = std::fs::metadata(to.join("Cargo.toml"))
            .unwrap()
            .modified()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        super::copy_bench(&from, &to);
        super::copy_bench(&from, &fresh);
        assert_eq!(
            read(&to, "src/main.rs").as_deref(),
            Some("two"),
            "a changed file is written"
        );
        assert_eq!(read(&to, "src/gone.rs"), None, "a dropped file is removed");
        assert_eq!(
            read(&to, "Cargo.lock"),
            read(&fresh, "Cargo.lock"),
            "warm and fresh preparations start from the same source lock"
        );
        assert!(read(&to, "Cargo.lock").unwrap().contains("1.0.1"));
        assert_eq!(read(&to, "target/its-build").as_deref(), Some("kept"));
        assert_eq!(
            read(&to, "benchmark-results/its-run").as_deref(),
            Some("kept")
        );
        assert_eq!(
            std::fs::metadata(to.join("Cargo.toml"))
                .unwrap()
                .modified()
                .unwrap(),
            untouched,
            "an unchanged file is left alone"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The patch line names the repository the bench's manifest takes
    /// BLAKE3-Servil from, and the crate's place in the checkout.
    #[test]
    fn the_patch_names_the_manifests_repository_and_the_crate() {
        let dir = std::env::temp_dir().join(format!("bench-check-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (copy, checkout) = (dir.join("copy"), dir.join("checkout"));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::create_dir_all(checkout.join("threads")).unwrap();
        std::fs::write(
            copy.join("Cargo.toml"),
            "[package]\nname = \"bench-hashes\"\n\n[dependencies.blake3-servil]\ngit = \"https://example.org/B3\"\nrev = \"abc\"\n",
        )
        .unwrap();
        std::fs::write(
            checkout.join("Cargo.toml"),
            "[package]\nname = \"blake3-servil-core\"\n",
        )
        .unwrap();
        std::fs::write(
            checkout.join("threads/Cargo.toml"),
            "[package]\nname = \"blake3-servil\"\n",
        )
        .unwrap();
        assert_eq!(
            super::fork_patch(&copy, &checkout),
            format!(
                "patch.\"https://example.org/B3\".blake3-servil.path=\"{}\"",
                checkout
                    .join("threads")
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            )
        );
        // Post-BLAKE3#852 checkout where threads/ is named `blake3-servil-multithreaded`:
        std::fs::write(
            checkout.join("threads/Cargo.toml"),
            "[package]\nname = \"blake3-servil-multithreaded\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(copy.join("default-profile-probe")).unwrap();
        std::fs::write(
            copy.join("default-profile-probe/Cargo.toml"),
            "[package]\nname = \"default-profile-probe\"\n\n[dependencies]\nblake3-servil = { git = \"https://example.org/B3\", rev = \"abc\" }\n",
        )
        .unwrap();
        super::retarget_copy_manifests(&copy, "blake3-servil-multithreaded");
        assert!(std::fs::read_to_string(copy.join("Cargo.toml"))
            .unwrap()
            .contains("package = \"blake3-servil-multithreaded\""));
        assert!(
            std::fs::read_to_string(copy.join("default-profile-probe/Cargo.toml"))
                .unwrap()
                .contains("blake3-servil = { package = \"blake3-servil-multithreaded\", ")
        );
        assert_eq!(
            super::fork_patch(&copy, &checkout),
            format!(
                "patch.\"https://example.org/B3\".blake3-servil-multithreaded.path=\"{}\"",
                checkout
                    .join("threads")
                    .display()
                    .to_string()
                    .replace('\\', "\\\\")
            )
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A check pins its pairs, with an older bench on one side as without:
    /// only `--unpinned` leaves the runs to the OS.
    #[test]
    fn a_check_pins_unless_asked_otherwise() {
        assert!(super::pinning(false).is_empty());
        assert_eq!(super::pinning(true), ["--unpinned"]);
    }

    /// `--contenders` takes BLAKE3-Servil's own contenders, in their own
    /// order whatever order they are named in, and names a key that is
    /// none of them.
    #[test]
    fn contenders_are_chosen_among_blake3_servils() {
        assert_eq!(
            super::chosen_subjects("blake3-servil-st"),
            Ok(vec!["blake3-servil-st"])
        );
        assert_eq!(
            super::chosen_subjects("blake3-servil-mt,blake3-servil-st"),
            Ok(super::SUBJECTS.to_vec())
        );
        assert_eq!(
            super::chosen_subjects("blake3-servil-st,sha256"),
            Err("sha256".to_owned())
        );
    }

    #[test]
    fn regression_subjects_cover_library_contenders() {
        let expected: Vec<_> = crate::Algorithm::ALL
            .into_iter()
            .map(crate::Algorithm::key)
            .filter(|key| key.starts_with("blake3-servil-"))
            .collect();
        assert_eq!(
            super::SUBJECTS.to_vec(),
            expected,
            "all BLAKE3-Servil contenders participate in regression checks"
        );
    }

    #[test]
    fn every_cell_key_names_the_point_that_measures_it() {
        for (index, point) in super::super::POINTS.iter().enumerate() {
            let label = super::point_label(&format!("{:?}", point.use_case), point.label)
                .expect("this bench's use case");
            assert_eq!(super::super::point_named(&label), index, "{label}");
        }
    }

    #[test]
    fn stage2_measures_exact_suspect_cells_unless_old_bench() {
        let suspects = vec![
            "blake3-servil-st|solo|OneMessage|64 B".to_owned(),
            "blake3-servil-mt|solo|ManyMessages|1024".to_owned(),
            "blake3-servil-mt|shared-smt|ManyMessages|1024".to_owned(),
        ];
        assert_eq!(
            super::stage2_scope_args(&suspects, false),
            vec!["--cells", "blake3-servil-mt|1024;blake3-servil-st|64 B",]
        );
        assert_eq!(
            super::stage2_scope_args(&suspects, true),
            vec![
                "--contenders",
                "blake3-servil-mt,blake3-servil-st",
                "--points",
                "1024,64 B",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn child_killed_by_signal_reports_signal_and_stopped_exit_code() {
        let exe = std::path::Path::new("/bin/sh");
        let args = vec![
            "-c".to_owned(),
            "printf 'before-crash\\n'; kill -ABRT $$".to_owned(),
        ];
        let (code, text) = super::run_regress(exe, std::path::Path::new("."), &args);
        assert_eq!(code, super::super::REGRESS_STOPPED);
        assert_eq!(text, "before-crash\n");

        let status = std::process::Command::new(exe)
            .args(["-c", "kill -ABRT $$"])
            .status()
            .expect("sh runs");
        let (code, note) = super::child_exit_code(exe, status);
        assert_eq!(code, super::super::REGRESS_STOPPED);
        let note = note.expect("signal diagnostic");
        assert!(note.contains("signal 6"), "expected signal 6 in {note:?}");
        assert!(note.contains("/bin/sh"), "expected exe path in {note:?}");
    }

    #[cfg(unix)]
    #[test]
    fn child_normal_exit_codes_pass_through_unchanged() {
        let exe = std::path::Path::new("/bin/sh");
        for expected in [0, 1, 2, 3] {
            let status = std::process::Command::new(exe)
                .args(["-c", &format!("exit {expected}")])
                .status()
                .expect("sh runs");
            assert_eq!(super::child_exit_code(exe, status), (expected, None));
        }
    }

    #[test]
    fn parse_check_args_preserves_explicit_layouts_and_supports_cell_scopes() {
        let args = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

        // `--layouts` before OR after `--probe` keeps the requested count.
        let before = super::parse_check_args(&args(&[
            "--fork",
            "../BLAKE3",
            "--layouts",
            "16",
            "--probe",
            "continuous 64 B",
        ]));
        let after = super::parse_check_args(&args(&[
            "--fork",
            "../BLAKE3",
            "--probe",
            "continuous 64 B",
            "--layouts",
            "16",
        ]));
        assert_eq!(before.layouts_a_side, 16);
        assert_eq!(after.layouts_a_side, 16);
        assert!(before.is_probe && after.is_probe);
        assert_eq!(
            before.scope,
            super::CheckScope::Points("continuous 64 B".into())
        );

        // Default probe without `--layouts` uses PROBE_LAYOUTS (3).
        let default_probe = super::parse_check_args(&args(&["--probe", "continuous 64 B"]));
        assert_eq!(default_probe.layouts_a_side, super::PROBE_LAYOUTS);
        assert!(default_probe.is_probe);

        // Cell-scoped `--probe` and `--cells` both select CheckScope::Cells.
        let cell_probe = super::parse_check_args(&args(&[
            "--layouts",
            "8",
            "--probe",
            "blake3-servil-mt|continuous 64 B;blake3-servil-st|4 KiB",
        ]));
        assert_eq!(cell_probe.layouts_a_side, 8);
        assert!(cell_probe.is_probe);
        assert_eq!(
            cell_probe.scope,
            super::CheckScope::Cells(
                "blake3-servil-mt|continuous 64 B;blake3-servil-st|4 KiB".into()
            )
        );

        let cell_gate =
            super::parse_check_args(&args(&["--cells", "blake3-servil-mt|continuous 64 B"]));
        assert_eq!(cell_gate.layouts_a_side, super::LAYOUTS);
        assert!(!cell_gate.is_probe);
        assert_eq!(
            cell_gate.scope,
            super::CheckScope::Cells("blake3-servil-mt|continuous 64 B".into())
        );

        let all_gate = super::parse_check_args(&args(&[
            "--cells",
            "all",
            "--variance-prior",
            "prior-9700x.tsv",
        ]));
        assert_eq!(all_gate.scope, super::CheckScope::All);
        assert_eq!(all_gate.layouts_a_side, super::LAYOUTS);
        assert_eq!(
            all_gate.variance_prior,
            Some(std::path::PathBuf::from("prior-9700x.tsv"))
        );

        // Combining `--contenders` with cell-scoped `--cells` or `--probe` fails stop.
        assert!(std::panic::catch_unwind(|| {
            super::parse_check_args(&args(&[
                "--contenders",
                "blake3-servil-mt",
                "--cells",
                "blake3-servil-mt|continuous 64 B",
            ]))
        })
        .is_err());
    }

    /// `has_defined_text_symbol` accepts Linux and macOS defined text symbols
    /// and rejects data-only symbols, undefined symbols, and binaries that carry
    /// the kernel name only as a literal in rodata.
    #[test]
    fn sme2_kernel_check_requires_a_defined_text_symbol() {
        let data_and_undef = "\
0000000000002000 D sme2_hash16_chunks_512
0000000000002010 R blake3_servil_sme2_hash16_chunks_512
                 U blake3_servil_sme2_hash16_chunks_512
0000000000001000 T main
";
        assert!(!super::has_defined_text_symbol(
            data_and_undef,
            "sme2_hash16_chunks_512"
        ));
        assert!(super::has_defined_text_symbol(
            "0000000000001040 T blake3_servil_sme2_hash16_chunks_512\n",
            "sme2_hash16_chunks_512"
        ));
        assert!(super::has_defined_text_symbol(
            "0000000100001040 t _blake3_servil_sme2_hash16_chunks_512\n",
            "sme2_hash16_chunks_512"
        ));

        // Real compiled fixtures via Unix `cc` + `nm`: rodata literal alone must fail, real function must pass.
        #[cfg(unix)]
        {
            let dir = std::env::temp_dir().join(format!("bench-check-sme2-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();

            let data_c = dir.join("data_only.c");
            let data_exe = dir.join("data_only");
            std::fs::write(
                &data_c,
                "const char msg[] = \"blake3_servil_sme2_hash16_chunks_512\";\n\
             int main(void) { return msg[0] == 0; }\n",
            )
            .unwrap();
            let status = std::process::Command::new("cc")
                .args(["-O0", "-o"])
                .arg(&data_exe)
                .arg(&data_c)
                .status()
                .expect("cc runs");
            assert!(status.success(), "cc failed on data_only.c");
            let raw = std::fs::read(&data_exe).unwrap();
            let needle = b"sme2_hash16_chunks_512";
            assert!(
                raw.windows(needle.len()).any(|w| w == needle),
                "fixture must carry the name in raw executable bytes"
            );
            let data_nm = super::nm_output(&data_exe);
            assert!(
                !super::has_defined_text_symbol(&data_nm, "sme2_hash16_chunks_512"),
                "data-only literal must not satisfy the defined-text-symbol check"
            );

            let fn_c = dir.join("real_fn.c");
            let fn_exe = dir.join("real_fn");
            std::fs::write(
                &fn_c,
                "int blake3_servil_sme2_hash16_chunks_512(void) { return 42; }\n\
             int main(void) { return blake3_servil_sme2_hash16_chunks_512() == 0; }\n",
            )
            .unwrap();
            let status = std::process::Command::new("cc")
                .args(["-O0", "-o"])
                .arg(&fn_exe)
                .arg(&fn_c)
                .status()
                .expect("cc runs");
            assert!(status.success(), "cc failed on real_fn.c");
            let fn_nm = super::nm_output(&fn_exe);
            assert!(
                super::has_defined_text_symbol(&fn_nm, "sme2_hash16_chunks_512"),
                "real defined function must satisfy the check"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Realized-layout verification passes when functions moved relative to each
    /// other and fails when the linker left them in the same relative order (even
    /// if shifted uniformly) or when `nm` finds no functions.
    #[test]
    fn realized_layout_check_detects_identical_order_and_empty_symbols() {
        let layout_a = "\
0000000000002000 T beta
0000000000001000 T alpha
0000000000003000 t gamma
";
        let layout_b = "\
0000000000001000 T beta
0000000000002000 T alpha
0000000000003000 t gamma
";
        let same_shifted = "\
0000000000001040 T alpha
0000000000002040 T beta
0000000000003040 t gamma
";
        assert_eq!(
            super::defined_function_order(layout_a),
            ["alpha", "beta", "gamma"]
        );
        assert_eq!(
            super::defined_function_order(layout_b),
            ["beta", "alpha", "gamma"]
        );
        super::assert_distinct_realized_orders(
            layout_a,
            layout_b,
            std::path::Path::new("seed-0"),
            std::path::Path::new("seed-1"),
        );

        // An ignored order file (same relative order, even uniformly shifted) must fail.
        assert!(std::panic::catch_unwind(|| {
            super::assert_distinct_realized_orders(
                layout_a,
                same_shifted,
                std::path::Path::new("seed-0"),
                std::path::Path::new("seed-1"),
            );
        })
        .is_err());

        // Empty symbol output must fail.
        assert!(std::panic::catch_unwind(|| {
            super::assert_distinct_realized_orders(
                "",
                layout_b,
                std::path::Path::new("seed-0"),
                std::path::Path::new("seed-1"),
            );
        })
        .is_err());
    }

    /// Windows `/MAP:` parsing emits canonical `nm` lines for `CODE` public and
    /// static symbols while skipping `DATA` sections and entry-point trailers.
    #[test]
    fn windows_map_parser_extracts_code_public_and_static_symbols() {
        let map = "\
 p0\n\
\n\
 Timestamp is 00000000 (Repro mode)\n\
\n\
 Preferred load address is 0000000140000000\n\
\n\
 Start         Length     Name                   Class\n\
 0001:00000000 00000057H .text                   CODE\n\
 0002:0000001c 0000000cH .xdata                  DATA\n\
\n\
  Address         Publics by Value              Rva+Base               Lib:Object\n\
\n\
 0001:00000010       entry                      0000000140001010     a.obj\n\
 0001:00000040       fn_alpha                   0000000140001040     a.obj\n\
 0002:00000000       const_data                 0000000140002000     a.obj\n\
\n\
 entry point at         0001:00000010\n\
\n\
 Static symbols\n\
\n\
 0001:00000000       _RNvC1a7fn_priv            0000000140001000     a.obj\n\
";
        let nm = super::parse_msvc_map(map);
        assert_eq!(
            super::functions_named(&nm),
            ["_RNvC1a7fn_priv", "entry", "fn_alpha"]
        );
        assert_eq!(
            super::defined_function_order(&nm),
            ["_RNvC1a7fn_priv", "entry", "fn_alpha"]
        );
        assert!(!nm.contains("const_data"));
    }

    /// Windows `@response-file` UTF-16LE BOM and UTF-8 decoding + `/OUT:` extraction.
    #[test]
    fn windows_rsp_decoding_and_out_extraction() {
        let content = "\"/NOLOGO\"\n\"/OUT:C:\\work\\bench_hashes-abc.exe\"\n/OPT:REF,NOICF\n";
        let mut utf16 = vec![0xFFu8, 0xFEu8];
        for u in content.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(super::decode_rsp_bytes(&utf16), content);
        assert_eq!(super::decode_rsp_bytes(content.as_bytes()), content);
        assert_eq!(
            super::extract_windows_out_path(&[], &[content.to_owned()]).as_deref(),
            Some(r"C:\work\bench_hashes-abc.exe")
        );
        assert_eq!(
            super::extract_windows_out_path(&["/out:C:\\x\\a.exe".into()], &[]).as_deref(),
            Some(r"C:\x\a.exe")
        );
        // Multi-arg line with spaces inside quoted /OUT: value and non-ASCII prefix safety.
        assert_eq!(
            super::extract_windows_out_path(
                &["ééé".into()],
                &["/NOLOGO /OUT:\"C:\\Build Output\\bench.exe\" /OPT:REF".into()],
            )
            .as_deref(),
            Some(r"C:\Build Output\bench.exe")
        );
        assert!(
            super::version_key(std::path::Path::new("10.0.26100.0"))
                > super::version_key(std::path::Path::new("10.0.9999.0"))
        );
        assert_eq!(
            super::strip_windows_verbatim(r"\\?\C:\Users\john\work\BLAKE3"),
            r"C:\Users\john\work\BLAKE3"
        );
        assert_eq!(
            super::strip_windows_verbatim(r"\\?\UNC\server\share\BLAKE3"),
            r"\\server\share\BLAKE3"
        );
        assert_eq!(
            super::strip_windows_verbatim(r"C:\Users\john\work\BLAKE3"),
            r"C:\Users\john\work\BLAKE3"
        );
    }

    /// Live end-to-end Windows `rust-lld` relinking test: compiles a small
    /// `no_std` object, links seed 0 through `keeping_cc` (`keeping-linker.exe`
    /// -> `rust-lld.exe -flavor link /ORDER:@ /MAP: /BREPRO /OPT:REF,NOICF`),
    /// verifies byte-for-byte reproduction on repeated relink, and verifies a
    /// different order file produces a distinct realized function order.
    #[cfg(windows)]
    #[test]
    fn windows_rust_lld_relink_reorders_functions_and_reproduces_bytes() {
        let dir =
            std::env::temp_dir().join(format!("bench-check-winrelink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("tiny.rs");
        let obj = dir.join("tiny.obj");
        std::fs::write(
            &src,
            "#![no_std]\n#![crate_type = \"lib\"]\n\
             #[inline(never)] #[unsafe(no_mangle)] pub extern \"C\" fn fn_alpha(x: u32) -> u32 { x.wrapping_mul(3).wrapping_add(1) }\n\
             #[inline(never)] #[unsafe(no_mangle)] pub extern \"C\" fn fn_beta(x: u32) -> u32 { x.wrapping_mul(5).wrapping_add(2) }\n\
             #[inline(never)] #[unsafe(no_mangle)] pub extern \"C\" fn fn_gamma(x: u32) -> u32 { x.wrapping_mul(7).wrapping_add(3) }\n\
             #[unsafe(no_mangle)] pub extern \"C\" fn entry(x: u32) -> u32 { fn_alpha(x) + fn_beta(x) + fn_gamma(x) }\n",
        )
        .unwrap();
        let compile = std::process::Command::new("rustc")
            .args(["-C", "opt-level=2", "--emit=obj", "-o"])
            .arg(&obj)
            .arg(&src)
            .output()
            .expect("rustc compiles tiny.rs");
        assert!(
            compile.status.success(),
            "rustc tiny.rs failed: {}",
            String::from_utf8_lossy(&compile.stderr)
        );

        let link_dir = dir.join("link");
        let bench_exe = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("bench-hashes.exe");
        assert!(
            bench_exe.is_file(),
            "expected compiled bench-hashes.exe at {}",
            bench_exe.display()
        );
        let wrapper = super::keeping_cc_with(&link_dir, &bench_exe);
        let ord0 = dir.join("order-0.txt");
        let ord1 = dir.join("order-1.txt");
        std::fs::write(&ord0, "fn_gamma\nfn_alpha\nfn_beta\nentry\n").unwrap();
        std::fs::write(&ord1, "fn_beta\nentry\nfn_gamma\nfn_alpha\n").unwrap();
        let built = dir.join("built.exe");
        let exe0 = dir.join("seed-0.exe");
        let map0 = exe0.with_extension("map");
        let again = dir.join("again.exe");
        let again_map = again.with_extension("map");
        let exe1 = dir.join("seed-1.exe");
        let map1 = exe1.with_extension("map");

        // Feed arguments through a UTF-16LE BOM response file, matching rustc.
        let rsp_in = dir.join("in.rsp");
        let rsp_body = format!(
            "/BREPRO\n/OPT:REF,NOICF\n/SUBSYSTEM:CONSOLE\n/ENTRY:entry\n\"/ORDER:@{}\"\n\"/MAP:{}\"\n\"/OUT:{}\"\n\"{}\"\n",
            ord0.display(),
            map0.display(),
            built.display(),
            obj.display(),
        );
        let mut utf16 = vec![0xFFu8, 0xFEu8];
        for u in rsp_body.encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&rsp_in, utf16).unwrap();

        let status = std::process::Command::new(&wrapper)
            .arg(format!("@{}", rsp_in.display()))
            .status()
            .expect("keeping-linker runs");
        assert!(status.success(), "keeping-linker initial link failed");
        std::fs::copy(&built, &exe0).unwrap();
        // Remove the ephemeral input rsp (just as rustc does) to prove relink uses its kept copy.
        std::fs::remove_file(&rsp_in).unwrap();

        super::relink(&link_dir, &dir, &ord0, &ord0, &map0, &again_map, &again);
        assert_eq!(
            std::fs::read(&exe0).unwrap(),
            std::fs::read(&again).unwrap(),
            "repeated relink with identical order must match byte for byte"
        );

        super::relink(&link_dir, &dir, &ord0, &ord1, &map0, &map1, &exe1);
        let nm0 = super::symbol_table_output(&exe0);
        let nm1 = super::symbol_table_output(&exe1);
        super::assert_distinct_realized_orders(&nm0, &nm1, &exe0, &exe1);
        assert_eq!(
            super::defined_function_order(&nm0),
            ["fn_gamma", "fn_alpha", "fn_beta", "entry"]
        );
        assert_eq!(
            super::defined_function_order(&nm1),
            ["fn_beta", "entry", "fn_gamma", "fn_alpha"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn combine_stage_codes_is_fail_closed() {
        assert_eq!(super::combine_stage_codes(0, 0), 0);
        assert_eq!(super::combine_stage_codes(0, 1), 1);
        assert_eq!(super::combine_stage_codes(1, 0), 1);
        assert_eq!(super::combine_stage_codes(1, 1), 1);
        assert_eq!(super::combine_stage_codes(0, 2), 2);
        assert_eq!(super::combine_stage_codes(1, 2), 2);
        assert_eq!(super::combine_stage_codes(0, 3), 3);
        assert_eq!(super::combine_stage_codes(1, 3), 3);
    }

    #[test]
    fn stage1_layout_count_scales_only_for_active_adaptive_subjects() {
        use clocks::summary::VariancePrior;
        let mut entries = std::collections::BTreeMap::new();
        entries.insert(
            "blake3-servil-mt|solo|ContinuousBatches|1024".into(),
            VariancePrior {
                log_var: 0.14 * 0.14,
                df: 20,
            },
        );
        entries.insert(
            "blake3-servil-st|solo|OneMessage|64 B".into(),
            VariancePrior {
                log_var: 0.07 * 0.07,
                df: 20,
            },
        );
        let prior = crate::prior::VariancePriorFile {
            cpu_type: "TestCPU".into(),
            pooled_pairs: 20,
            pooled_runs: 5,
            entries,
        };
        assert_eq!(
            super::stage1_layout_count(Some(&prior), &["blake3-servil-mt"], 4, false),
            4
        );
        assert_eq!(
            super::stage1_layout_count(None, &["blake3-servil-mt"], 4, true),
            4
        );
        assert_eq!(
            super::stage1_layout_count(Some(&prior), &["blake3-servil-st"], 4, true),
            16
        );
        assert_eq!(
            super::stage1_layout_count(
                Some(&prior),
                &["blake3-servil-st", "blake3-servil-mt"],
                4,
                true
            ),
            32
        );
        assert_eq!(
            super::stage1_layout_count(Some(&prior), &["blake3-official"], 4, true),
            4
        );
    }

    #[test]
    fn parse_record_args_defaults_and_forwarding() {
        let a = super::parse_record_args(&["--all".into()]);
        assert_eq!(a.layouts, 4);
        assert!(a.fork.is_none());
        assert!(!a.when_quiet);
        assert!(a.keep.is_none());
        assert!(a.sizes.is_none());
        assert_eq!(a.bench_args, vec!["--all"]);

        let b = super::parse_record_args(&[
            "--fork".into(),
            "/tmp/b3".into(),
            "--layouts".into(),
            "6".into(),
            "--when-quiet".into(),
            "--keep".into(),
            "/tmp/out".into(),
            "--sizes".into(),
            "sizes.txt".into(),
            "--all".into(),
            "--expect-servil".into(),
            "0".repeat(40),
        ]);
        assert_eq!(b.layouts, 6);
        assert_eq!(b.fork.as_deref(), Some(std::path::Path::new("/tmp/b3")));
        assert!(b.when_quiet);
        assert_eq!(b.keep.as_deref(), Some(std::path::Path::new("/tmp/out")));
        assert_eq!(b.sizes.as_deref(), Some(std::path::Path::new("sizes.txt")));
        assert_eq!(b.bench_args.len(), 3);
    }

    #[test]
    fn parse_record_args_rejects_invalid_layouts_and_managed_flags() {
        for bad_n in ["0", "1", "5", "7", "8", "13", "24"] {
            assert!(
                std::panic::catch_unwind(|| {
                    super::parse_record_args(&["--layouts".into(), bad_n.into()])
                })
                .is_err(),
                "expected --layouts {bad_n} to fail"
            );
        }
        for good_n in ["2", "3", "4", "6", "12"] {
            assert_eq!(
                super::parse_record_args(&["--layouts".into(), good_n.into()]).layouts,
                good_n.parse::<usize>().unwrap()
            );
        }
        for flag in [
            "--layout-slot",
            "--nonstop-visits",
            "--train",
            "--calibrate-only",
            "--visits",
            "--rounds",
            "--for-regression-check",
        ] {
            assert!(
                std::panic::catch_unwind(|| super::parse_record_args(&[flag.into()])).is_err(),
                "expected {flag} to be rejected by record"
            );
        }
    }

    #[test]
    fn record_keep_refuses_nonempty_and_sizes_resolves_relative_paths() {
        let base = std::env::temp_dir().join(format!("bench-record-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cache = base.join("cache");
        let empty_keep = base.join("empty-keep");
        let nonempty_keep = base.join("nonempty-keep");
        std::fs::create_dir_all(&empty_keep).unwrap();
        std::fs::create_dir_all(&nonempty_keep).unwrap();
        std::fs::write(nonempty_keep.join("precious.txt"), "keep me").unwrap();

        let prepared = super::prepare_record_run_root(Some(&empty_keep), &cache);
        assert_eq!(prepared, super::canonicalize_path(&empty_keep).unwrap());
        assert!(
            std::panic::catch_unwind(|| {
                super::prepare_record_run_root(Some(&nonempty_keep), &cache)
            })
            .is_err(),
            "non-empty --keep directory must be rejected"
        );
        assert!(
            nonempty_keep.join("precious.txt").is_file(),
            "rejected --keep directory contents must remain intact"
        );

        let sizes_file = base.join("sizes.txt");
        std::fs::write(&sizes_file, "ok\n").unwrap();
        let resolved = super::resolve_record_sizes_path(std::path::Path::new("sizes.txt"), &base);
        assert_eq!(resolved, super::canonicalize_path(&sizes_file).unwrap());

        std::fs::remove_dir_all(&base).unwrap();
    }
}
