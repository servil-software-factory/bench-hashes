//! Paired comparison (`bench-hashes compare`) and regression judging (`bench-hashes regress`).

use crate::*;

/*
 * `bench-hashes compare OLD... -- NEW...`: the runs in pairs, the i-th old
 * with the i-th new (as they ran, back to back in alternating order), and
 * every cell both measured judged at once (clocks::summary::discoveries:
 * a paired t-test per cell, the false discovery rate held to
 * COMPARE_Q_PERMILLE over all cells, the regression check's margin): each
 * side's mean (the geometric mean of its runs'), the ratio judged (the
 * geometric mean of the pairs' ratios, new over old, which is the two
 * sides' figures' ratio), the verdict, and how many pairs ran faster. At least
 * three pairs. For two builds, `regress` (through BLAKE3-Servil's
 * tools/perf_regress.py, which relinks each side with a fresh layout per
 * pair) runs and judges the pairs itself: link layout moves cold calls'
 * cells by itself (audit/variance-on-unchanged-code.md at aadeca9d).
 */
/// The false discovery rate `compare` holds its verdicts to, over all the
/// cells it judges.
pub(crate) const COMPARE_Q_PERMILLE: u64 = 50;

pub(crate) fn compare_command(arguments: &[String]) {
    let usage = "usage: bench-hashes compare [--markdown] [--variance-prior FILE] OLD.tsv... -- NEW.tsv... (one new run for each old run, in the order they ran)";
    // --markdown: the cells as a Markdown table, for a post or a record, so
    // that no figure in one is typed by hand.
    let mut arguments = arguments;
    let mut markdown = false;
    let mut prior_path: Option<std::path::PathBuf> = None;
    while let Some(arg) = arguments
        .first()
        .filter(|a| a.starts_with("--") && *a != "--")
    {
        match arg.as_str() {
            "--markdown" => {
                markdown = true;
                arguments = &arguments[1..];
            }
            "--variance-prior" => {
                assert!(
                    arguments.len() > 1,
                    "--variance-prior needs a path\n{usage}"
                );
                prior_path = Some(std::path::PathBuf::from(&arguments[1]));
                arguments = &arguments[2..];
            }
            other => panic!("unknown option {other}\n{usage}"),
        }
    }
    let prior = prior_path
        .as_deref()
        .map(crate::prior::VariancePriorFile::read);
    let split = arguments
        .iter()
        .position(|argument| argument == "--")
        .expect(usage);
    let (old, new) = (&arguments[..split], &arguments[split + 1..]);
    assert!(
        old.len() >= 3 && old.len() == new.len(),
        "{usage}; at least three pairs"
    );
    // Each cell's mean wall time per unit, and (where its samples carry
    // them) its CPU time, energy, and hardware counts per unit: all the
    // samples' totals over their units, in the same fixed point.
    let (mut old_builds, mut new_builds) = (Vec::new(), Vec::new());
    let means = |path: &String, builds: &mut Vec<String>| {
        let file = read_samples(path);
        if let (Some(prior), Some(pp)) = (prior.as_ref(), prior_path.as_deref()) {
            let cpu = crate::prior::header_cpu_type(&file).unwrap_or_else(|| {
                panic!("{path}: missing `# cpu type:` header for --variance-prior")
            });
            prior.verify_cpu(cpu, pp);
        }
        let build = file_provenance(&file);
        if !builds.contains(&build) {
            builds.push(build);
        }
        if clocks::load::MEASURED && !file.load.starts_with("quiet") {
            println!(
                "{path}: {}: its samples are no evidence of speed",
                file.load
            );
        }
        cell_means(file)
    };
    // Every cell's means a pair, wall time and (where both sides carry them)
    // CPU time, energy, and hardware counts, in the first old run's order.
    type Pairs = Vec<(u128, u128)>;
    let old_runs: Vec<Vec<CellSummary>> = old.iter().map(|p| means(p, &mut old_builds)).collect();
    let new_runs: Vec<Vec<CellSummary>> = new.iter().map(|p| means(p, &mut new_builds)).collect();
    let (order, cells) = collect_compare_cells(&old_runs, &new_runs);
    print_sides("compare", &old_builds, &new_builds);
    let tested: Vec<Pairs> = order.iter().map(|key| cells[key].wall.clone()).collect();
    let priors: Vec<Option<clocks::summary::VariancePrior>> = match &prior {
        Some(p) => p.lookup_for(&order),
        None => vec![None; order.len()],
    };
    let (judged, _) = judge_once_with_priors(&tested, &priors);
    let times = |permille: u64| format!("x{}.{:03}", permille / 1000, permille % 1000);
    if markdown {
        println!("| cell | old ns/unit | new ns/unit | new/old | verdict | pairs faster | CPU time | energy | cycles | instructions | cache misses |");
        println!("|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---:|");
    }
    for (key, judgment) in order.into_iter().zip(judged) {
        let cell = &cells[&key];
        let wall = &cell.wall;
        let verdict = match judgment.verdict {
            clocks::summary::Verdict::Slower => "slower",
            clocks::summary::Verdict::Faster => "faster",
            clocks::summary::Verdict::Level => "level",
        };
        let faster = wall.iter().filter(|(old, new)| new < old).count();
        // CPU time, energy, and hardware counts beside wall time, by the same
        // ratio, with no verdict (the rule judges wall time), where every pair
        // has them.
        let beside = |name: &str, pairs: &Pairs| {
            if pairs.len() == wall.len() {
                format!(
                    "; {name} {}",
                    times(clocks::summary::geometric_mean_permille(pairs))
                )
            } else {
                String::new()
            }
        };
        let (a, b) = (
            geometric_mean(wall.iter().map(|p| p.0)),
            geometric_mean(wall.iter().map(|p| p.1)),
        );
        if markdown {
            let column = |pairs: &Pairs| {
                if pairs.len() == wall.len() {
                    times(clocks::summary::geometric_mean_permille(pairs))
                } else {
                    "-".to_owned()
                }
            };
            println!(
                "| {} | {} | {} | {} | {verdict} | {faster} of {} | {} | {} | {} | {} | {} |",
                key.replace('|', " / "),
                Fixed(a).format_ns(),
                Fixed(b).format_ns(),
                times(judgment.ratio_permille),
                wall.len(),
                column(&cell.cpu),
                column(&cell.energy),
                column(&cell.cycles),
                column(&cell.instructions),
                column(&cell.misses)
            );
            continue;
        }
        let extra = beside("CPU time", &cell.cpu)
            + &beside("energy", &cell.energy)
            + &beside("cycles", &cell.cycles)
            + &beside("instructions", &cell.instructions)
            + &beside("cache misses", &cell.misses);
        println!(
            "{key}: {} -> {} ns/unit  {} {verdict}, {faster} of {} pairs faster{extra}",
            Fixed(a).format_ns(),
            Fixed(b).format_ns(),
            times(judgment.ratio_permille),
            wall.len()
        );
    }
}

type Pairs = Vec<(u128, u128)>;

#[derive(Default)]
struct CompareCell {
    old_present: usize,
    new_present: usize,
    wall: Pairs,
    cpu: Pairs,
    energy: Pairs,
    cycles: Pairs,
    instructions: Pairs,
    misses: Pairs,
}

/// Pair old and new per-run cell summaries, preserving `old`'s first-seen order
/// and retaining every cell symmetrically present on both sides across >= 3
/// pairs (supporting both uniform runs and adaptive noisy-cell runs).
fn collect_compare_cells(
    old_runs: &[Vec<CellSummary>],
    new_runs: &[Vec<CellSummary>],
) -> (Vec<String>, crate::Map<String, CompareCell>) {
    let mut order: Vec<String> = Vec::new();
    let mut cells: crate::Map<String, CompareCell> = crate::Map::default();
    for (old_list, new_list) in old_runs.iter().zip(new_runs) {
        let new_means: crate::Map<&str, &CellSummary> =
            new_list.iter().map(|s| (s.key.as_str(), s)).collect();
        for &key in new_means.keys() {
            cells.entry(key.to_owned()).or_default().new_present += 1;
        }
        for old_cell in old_list {
            let entry = cells.entry(old_cell.key.clone()).or_default();
            if entry.old_present == 0 {
                order.push(old_cell.key.clone());
            }
            entry.old_present += 1;
            let Some(new_cell) = new_means.get(old_cell.key.as_str()) else {
                continue;
            };
            entry.wall.push((old_cell.wall, new_cell.wall));
            if let (Some(o), Some(n)) = (old_cell.cpu, new_cell.cpu) {
                entry.cpu.push((o, n));
            }
            if let (Some(o), Some(n)) = (old_cell.energy, new_cell.energy) {
                entry.energy.push((o, n));
            }
            if let (Some(o), Some(n)) = (old_cell.counters.cycles, new_cell.counters.cycles) {
                entry.cycles.push((o, n));
            }
            if let (Some(o), Some(n)) = (
                old_cell.counters.instructions,
                new_cell.counters.instructions,
            ) {
                entry.instructions.push((o, n));
            }
            if let (Some(o), Some(n)) = (
                old_cell.counters.cache_misses,
                new_cell.counters.cache_misses,
            ) {
                entry.misses.push((o, n));
            }
        }
    }
    order.retain(|key| {
        let cell = &cells[key];
        cell.wall.len() >= 3
            && cell.old_present == cell.wall.len()
            && cell.new_present == cell.wall.len()
    });
    (order, cells)
}

/// Every cell judged at once (clocks::summary::discoveries), each
/// measurement once: cells whose means agree in every pair, on both sides,
/// are one measurement (an owned cell measured as its lent twin,
/// lent_twin), judged as one and given its verdict on each row, so the
/// family the false discovery rate is controlled over counts it once
/// (bench-hashes #98, Devon Jonte). Returns each row's judgment and the
/// first row holding its measurement.
#[cfg(test)]
pub(crate) fn judge_once(
    tested: &[Vec<(u128, u128)>],
) -> (Vec<clocks::summary::Judgment>, Vec<usize>) {
    let none = vec![None; tested.len()];
    judge_once_with_priors(tested, &none)
}

pub(crate) fn judge_once_with_priors(
    tested: &[Vec<(u128, u128)>],
    priors: &[Option<clocks::summary::VariancePrior>],
) -> (Vec<clocks::summary::Judgment>, Vec<usize>) {
    assert_eq!(tested.len(), priors.len(), "one optional prior per cell");
    type DedupKey<'a> = (&'a Vec<(u128, u128)>, Option<(u64, usize)>);
    let mut first: std::collections::BTreeMap<DedupKey<'_>, usize> = Default::default();
    let mut unique: Vec<Vec<(u128, u128)>> = Vec::new();
    let mut unique_priors: Vec<Option<clocks::summary::VariancePrior>> = Vec::new();
    let mut of = Vec::new();
    let mut held = Vec::new();
    for (i, pairs) in tested.iter().enumerate() {
        let prior_key = priors[i].map(|p| (p.log_var.to_bits(), p.df));
        let k = *first.entry((pairs, prior_key)).or_insert_with(|| {
            unique.push(pairs.clone());
            unique_priors.push(priors[i]);
            held.push(i);
            unique.len() - 1
        });
        of.push(k);
    }
    let judged = clocks::summary::discoveries_with_priors(
        &unique,
        &unique_priors,
        COMPARE_Q_PERMILLE,
        REGRESS_MARGIN_PERMILLE,
    );
    (
        of.iter().map(|&k| judged[k]).collect(),
        of.iter().map(|&k| held[k]).collect(),
    )
}

/// The geometric mean of some positive Q64.64 values: each side's figure in
/// compare, whose ratio is the ratio judged. For display only.
pub(crate) fn geometric_mean(values: impl Iterator<Item = u128>) -> u128 {
    let logs: Vec<f64> = values.map(|v| (v as f64).ln()).collect();
    assert!(!logs.is_empty(), "a mean needs values");
    (logs.iter().sum::<f64>() / logs.len() as f64).exp().round() as u128
}

/*
 * `bench-hashes regress [--contenders A,B [--points P,Q]] OLD... -- NEW...`:
 * whether the new build is slower than the old, measured on this machine.
 * `bench-hashes check` builds the two sides and runs the cells its caller
 * names, then calls this (src/check.rs); it is also callable by hand with builds of
 * one's own. REGRESS_PAIRS pairs of runs, pair i running the i-th
 * executable of each side (round robin), back to back in alternating order
 * (A B, B A, ...), each at the regression check's visits
 * (TO_CHECK_FOR_REGRESSIONS) over every cell of the default contenders,
 * or with --contenders (and --points) what a run with them measures, every
 * cell judged. Each pair gives each cell one ratio, new mean over old; the
 * cells are judged all at once by clocks::summary::discoveries (a false
 * discovery rate of 5% over them, a 5% margin). Calibrated on the Mac (fork
 * NOTES, "The regression check, calibrated"). Exit 0: no cell slower; 1: a
 * cell slower; 2: no verdict, when a run's load was busy or unobserved
 * (clocks::load).
 */
pub(crate) const REGRESS_ROUNDS: usize = 24;
pub(crate) const REGRESS_PAIRS: usize = 8;
/// This invocation owns a new or empty record directory. Check before setup:
/// overwriting old run numbers loses evidence, and leftovers mix into probes.
pub(crate) fn prepare_keep_dir(keep: &std::path::Path) {
    fs::create_dir_all(keep)
        .unwrap_or_else(|error| panic!("cannot create {}: {error}", keep.display()));
    assert!(
        fs::read_dir(keep)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", keep.display()))
            .next()
            .is_none(),
        "--keep {} must be new or empty; existing records are preserved",
        keep.display()
    );
}

/// Preserve abandoned attempts as diagnostics. Probe comparisons read only
/// the accepted top-level pairs, while the full raw record stays available.
pub(crate) fn keep_retried_pair(old: Option<&std::path::Path>, new: Option<&std::path::Path>) {
    for path in [old, new].into_iter().flatten() {
        let dir = path.parent().unwrap().join("retried");
        fs::create_dir_all(&dir).expect("the retried pair's diagnostic directory");
        fs::rename(path, dir.join(path.file_name().unwrap()))
            .expect("keep the retried pair outside the comparison");
    }
}

/// How many times a pair runs again when one of its runs is no evidence.
pub(crate) const REGRESS_REPEATS: usize = 3;

/// Run one `(old, new)` pair in the order selected by `old_first`, retrying up
/// to `max_repeats` times when external load contaminates a run. When the first
/// side is already busy and retries remain, skips the second side so the pair
/// does not spend another full run only to discard both sides. On the final
/// allowed attempt, both sides run and any busy reasons are returned so the
/// caller records the pair as unreliable.
fn run_pair_with_retries<T, P>(
    old_first: bool,
    max_repeats: usize,
    mut run_side: impl FnMut(bool) -> (T, Option<String>, Option<P>),
    mut on_retry: impl FnMut(Option<&P>, Option<&P>, &[String]),
) -> (T, T, Vec<String>) {
    let mut attempt = 0;
    loop {
        let ((old, a, old_path), (new, b, new_path)) = if old_first {
            let (old, a, old_path) = run_side(true);
            if attempt < max_repeats {
                if let Some(reason) = a {
                    attempt += 1;
                    on_retry(old_path.as_ref(), None, &[reason]);
                    continue;
                }
            }
            ((old, a, old_path), run_side(false))
        } else {
            let (new, b, new_path) = run_side(false);
            if attempt < max_repeats {
                if let Some(reason) = b {
                    attempt += 1;
                    on_retry(None, new_path.as_ref(), &[reason]);
                    continue;
                }
            }
            (run_side(true), (new, b, new_path))
        };
        let busy: Vec<String> = a.into_iter().chain(b).collect();
        if busy.is_empty() {
            return (old, new, Vec::new());
        }
        attempt += 1;
        if attempt > max_repeats {
            return (old, new, busy);
        }
        on_retry(old_path.as_ref(), new_path.as_ref(), &busy);
    }
}

/// Distinct invocation paths used by round-robin runs. A repeated list or
/// repeated execution adds runs, while retaining the same program paths.
pub(crate) fn executable_paths_used(exes: &[String], runs: usize) -> usize {
    exes.iter()
        .take(runs.min(exes.len()))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// The margin a cell's verdict uses, in the regression check and in the
/// b3sum suite: 5% since November 18, 2026 (Zooko: marks between 3% and
/// 5% were too often false or too costly to chase), 3% before.
pub(crate) const REGRESS_MARGIN_PERMILLE: u64 = 50;
/// The most level cells a regression run names as suspects for a second
/// stage, and so the largest family that stage judges (bench-hashes #66).
pub(crate) const REGRESS_SUSPECTS: usize = 8;
/// The second stage's suspects, at most REGRESS_SUSPECTS: the level cells
/// whose instruction counts moved (`moved`, the largest move first) and
/// the level cells slower beyond the margin (`slower`, the strongest
/// evidence first), taken in turn, a moved count first. Each kind keeps
/// places of its own: when the moved counts alone took every place, as
/// they did before every wall-ranked cell, a release check's 17 moved
/// counts left no place for a cell 38% slower in every pair, and the
/// check read "no cell slower" (bench-hashes #166).
pub(crate) fn suspects_in_turn<'a>(moved: &[&'a str], slower: &[&'a str]) -> Vec<&'a str> {
    let mut suspects = Vec::new();
    for i in 0..moved.len().max(slower.len()) {
        suspects.extend(moved.get(i));
        suspects.extend(slower.get(i));
    }
    suspects.truncate(REGRESS_SUSPECTS);
    suspects
}

/// Historical per-host log-ratio SD thresholds for a priori adaptive pair
/// allocation (validated across archived fleet runs: ~4-12% of cells, ~1.7-6.2%
/// extra timed wall, lifting +25% detection on 14%-SD cells from 0.2% to >91%).
pub(crate) const ADAPTIVE_MED_SD: f64 = 0.05;
pub(crate) const ADAPTIVE_HIGH_SD: f64 = 0.10;
pub(crate) const ADAPTIVE_MED_PAIRS: usize = 16;
pub(crate) const ADAPTIVE_HIGH_PAIRS: usize = 32;

/// Target total pair count for one cell given its historical per-host variance
/// prior (determined strictly a priori before inspecting today's measurements).
pub(crate) fn adaptive_target_pairs(
    prior: Option<clocks::summary::VariancePrior>,
    base_pairs: usize,
) -> usize {
    let Some(p) = prior else { return base_pairs };
    if p.df < clocks::summary::PRIOR_MIN_DF || !p.log_var.is_finite() || p.log_var <= 0.0 {
        return base_pairs;
    }
    let sd = p.log_var.sqrt();
    if sd > ADAPTIVE_HIGH_SD {
        base_pairs.max(ADAPTIVE_HIGH_PAIRS)
    } else if sd > ADAPTIVE_MED_SD {
        base_pairs.max(ADAPTIVE_MED_PAIRS)
    } else {
        base_pairs
    }
}

/// One adaptive extra-pair wave: `(target_pairs, extra_pairs_to_run, cells_spec)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdaptiveTier {
    pub(crate) target_pairs: usize,
    pub(crate) extra_pairs: usize,
    pub(crate) cells_spec: String,
}

/// Plan a priori adaptive extra-pair waves over the cells measured in the base
/// pairs, grouping by `(contender, point_label)` so every scenario measured by
/// `--cells` reaches an exact, consistent pair count.
pub(crate) fn plan_adaptive_tiers(
    base_keys: &[String],
    prior: &crate::prior::VariancePriorFile,
    base_pairs: usize,
) -> (std::collections::BTreeMap<String, usize>, Vec<AdaptiveTier>) {
    // Map each cell key to its `--cells` selector (`contender|point_label`), and
    // take the maximum a priori target pair count across scenarios sharing that selector.
    let mut selector_target: std::collections::BTreeMap<String, usize> = Default::default();
    let mut cell_selector: std::collections::BTreeMap<String, Option<String>> = Default::default();
    for key in base_keys {
        let target = adaptive_target_pairs(prior.entries.get(key).copied(), base_pairs);
        let mut fields = key.split('|');
        let sel = match (fields.next(), fields.next(), fields.next(), fields.next()) {
            (Some(contender), Some(_scenario), Some(use_case), Some(point)) => {
                crate::check::point_label(use_case, point).map(|lbl| format!("{contender}|{lbl}"))
            }
            _ => None,
        };
        if let Some(ref s) = sel {
            let entry = selector_target.entry(s.clone()).or_insert(base_pairs);
            *entry = (*entry).max(target);
        }
        cell_selector.insert(key.clone(), sel);
    }

    let expected_pairs: std::collections::BTreeMap<String, usize> = base_keys
        .iter()
        .map(|k| {
            let t = cell_selector[k]
                .as_ref()
                .and_then(|s| selector_target.get(s))
                .copied()
                .unwrap_or(base_pairs);
            (k.clone(), t)
        })
        .collect();

    let mut tiers = Vec::new();
    let mut prev = base_pairs;
    for tier_target in [ADAPTIVE_MED_PAIRS, ADAPTIVE_HIGH_PAIRS] {
        if tier_target <= prev {
            continue;
        }
        let selectors: Vec<String> = selector_target
            .iter()
            .filter(|(_, &t)| t >= tier_target)
            .map(|(s, _)| s.clone())
            .collect();
        if !selectors.is_empty() {
            tiers.push(AdaptiveTier {
                target_pairs: tier_target,
                extra_pairs: tier_target - prev,
                cells_spec: selectors.join(";"),
            });
            prev = tier_target;
        }
    }
    (expected_pairs, tiers)
}

/// The margin beyond which a level cell's instructions, moved, name it a
/// suspect beside the wall-ranked ones (Zooko, November 4, 2026, on
/// John's rule; bench-hashes #127): instructions retired are the same
/// count whatever the core's clock or state, so a move is the code's,
/// and #119's cold code moved them 1.2% in every pair where wall missed
/// it three times. Wall still decides, on the second stage's fresh pairs.
/// The rule reads the solo cells of the single-threaded contenders
/// alone, where the calling thread does the whole work: a pool's caller
/// spins while it waits, and its count moved 1-9% between two runs of
/// the same code (data branch, 2026-11-04/judge2-i7).
pub(crate) const INSTRUCTIONS_MARGIN_PERMILLE: u64 = 5;

/// What each of the check's runs measures, and which of its cells are
/// judged: the regress points' solo cells; a default run's every cell
/// (--full); or the cells a run with the caller's --contenders (and
/// --points) measures, every one judged.
pub(crate) enum RegressScope {
    Full,
    Chosen {
        contenders: String,
        points: Option<String>,
    },
    Cells(String),
}

impl RegressScope {
    /// The run's arguments, `rounds` rounds (0: a default run, its own).
    pub(crate) fn arguments(&self, rounds: usize) -> Vec<String> {
        let count = rounds;
        let rounds = || {
            vec![
                "--for-regression-check".to_string(),
                "--rounds".to_string(),
                count.to_string(),
            ]
        };
        match self {
            RegressScope::Full => {
                let contenders: Vec<&str> = DEFAULT_CONTENDERS.iter().map(|a| a.key()).collect();
                [vec!["--contenders".into(), contenders.join(",")], rounds()].concat()
            }
            RegressScope::Chosen { contenders, points } => {
                let points = points
                    .iter()
                    .flat_map(|p| ["--points".to_string(), p.clone()])
                    .collect();
                [
                    vec!["--contenders".into(), contenders.clone()],
                    points,
                    rounds(),
                ]
                .concat()
            }
            RegressScope::Cells(cells) => {
                [vec!["--cells".into(), cells.clone()], rounds()].concat()
            }
        }
    }

    pub(crate) fn describe(&self) -> String {
        match self {
            RegressScope::Full => "every cell of a default run".to_string(),
            RegressScope::Chosen { contenders, points } => format!(
                "--contenders {contenders}{}",
                points
                    .as_ref()
                    .map_or(String::new(), |p| format!(" --points {p:?}"))
            ),
            RegressScope::Cells(cells) => format!("--cells {cells:?}"),
        }
    }
}

/// Two sizes files as one: every cell of `old`, with its size, and the cells
/// only `new` has, with theirs.
pub(crate) fn merge_sizes(old: &str, new: &str) -> String {
    let cell = |line: &str| {
        line.rsplit_once('\t')
            .map(|(cell, _)| cell.to_owned())
            .unwrap_or_default()
    };
    let old_cells: crate::Set<String> = old.lines().skip(1).map(cell).collect();
    old.lines()
        .chain(
            new.lines()
                .skip(1)
                .filter(|line| !old_cells.contains(&cell(line))),
        )
        .map(|line| format!("{line}\n"))
        .collect()
}

/// Flush stdio before leaving via `std::process::exit`: when stdout is
/// redirected to a pipe or log file (block-buffered), `process::exit` alone
/// discards buffered lines such as `regress` diagnostics.
pub(crate) fn exit_with(code: i32) -> ! {
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let _ = std::io::Write::flush(&mut std::io::stderr());
    std::process::exit(code);
}

/// `regress`'s exit code when a side's run stopped (a panic, a crash):
/// beside 0 (no cell slower), 1 (a cell slower) and 2 (no verdict: the
/// load).
pub(crate) const REGRESS_STOPPED: i32 = 3;

/// What `regress` prints when a side's run stops: which side, its build,
/// how it ended, and its own last words (its stderr without the progress
/// display, the last twelve lines), then where the whole stderr is kept.
/// No speed verdict follows a stopped side. (The 0.21 release candidate's
/// gate of BLAKE3 #331: the old side panicked in a pipeline cell, and the
/// check said so with a panic of its own, the message under a screen of
/// progress lines.)
pub(crate) fn stopped_report(
    side: &str,
    exe: &str,
    build: Option<&str>,
    ended: &str,
    stderr: &str,
    record: &str,
) -> String {
    // A progress line starts "[ 12.3s] "; Rust's backtrace hint says
    // nothing about this run.
    let progress = |line: &str| {
        line.strip_prefix('[')
            .and_then(|rest| rest.split_once("s] "))
            .is_some_and(|(time, _)| time.trim().parse::<f64>().is_ok())
    };
    let words: Vec<&str> = stderr
        .lines()
        .filter(|line| {
            !line.trim().is_empty() && !progress(line) && !line.contains("RUST_BACKTRACE")
        })
        .collect();
    let mut text = format!(
        "regress: the {side} side STOPPED: {exe}{} ended with {ended}\n",
        build.map_or(String::new(), |build| format!(" ({build})"))
    );
    if words.is_empty() {
        text += "regress:   it wrote nothing to stderr beside its progress\n";
    }
    for line in &words[words.len().saturating_sub(12)..] {
        text += &format!("regress:   {line}\n");
    }
    text += &format!("regress: its whole stderr: {record}\n");
    text += &format!(
        "regress: STOPPED: a side's run failed. No speed verdict (exit {REGRESS_STOPPED}): the failure is the finding.\n"
    );
    text
}

/// One run of `exe` over `scope`, `rounds` rounds (0: a default run's
/// own), its samples sized by the file at `sizes`: its samples file, also
/// copied to `keep`, and the load this process saw while it ran
/// ([`regress_load`]). The run is this process's
/// child (clocks::child::run), so its CPU time is this process's own and
/// the windows around it stay a second long: a run needs no least length,
/// and its own load line (of windows inside it) goes unread.
pub(crate) fn regress_run(
    exe: &str,
    side: &str,
    rounds: usize,
    scope: &RegressScope,
    sizes: &std::path::Path,
    keep: Option<&std::path::Path>,
    pin: Option<usize>,
    adaptive_tier: Option<usize>,
) -> (SamplesFile, String) {
    let directory = std::env::temp_dir().join(format!(
        "bench-hashes-regress-{}-{}",
        std::process::id(),
        clocks::load::now_ns()
    ));
    fs::create_dir_all(&directory).unwrap();
    let stderr_path = directory.join("stderr.txt");
    let stderr = fs::File::create(&stderr_path).unwrap();
    let mut command = std::process::Command::new(exe);
    // Only the supervising process diagnoses the windows regress judges.
    #[cfg(windows)]
    command.env_remove("CLOCKS_BUSY_PROCESSES");
    match pin {
        Some(cpu) => command.env(PIN_CPU_VARIABLE, cpu.to_string()),
        None => command.env_remove(PIN_CPU_VARIABLE),
    };
    let run = clocks::child::run(
        command
            .args(scope.arguments(rounds))
            .arg("--sizes")
            .arg(sizes)
            .current_dir(&directory)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(stderr),
    );
    if !run.success() {
        // A side that stops is the gravest finding a comparison can make:
        // said in lines of its own, with an exit code of its own.
        let record = match keep {
            Some(kept) => {
                let record = kept.with_extension("stderr.txt");
                fs::copy(&stderr_path, &record).unwrap_or_else(|error| {
                    panic!(
                        "cannot keep the stopped run's stderr at {}: {error}",
                        record.display()
                    )
                });
                record
            }
            None => stderr_path.clone(),
        };
        let build = std::process::Command::new(exe)
            .arg("provenance")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        print!(
            "{}",
            stopped_report(
                side,
                exe,
                build.as_deref(),
                &run.ended.to_string(),
                &fs::read_to_string(&stderr_path).unwrap_or_default(),
                &record.display().to_string(),
            )
        );
        exit_with(REGRESS_STOPPED);
    }
    let found: Vec<_> = fs::read_dir(directory.join("benchmark-results"))
        .unwrap()
        .map(|entry| entry.unwrap().path().join("bench-hashes.samples.tsv"))
        .collect();
    assert_eq!(found.len(), 1, "one samples file");
    let file = read_samples(found[0].to_str().unwrap());
    // Both sides of a pair on its CPU, or neither: a build that ignores the
    // variable (one older than pinning) would measure unpinned beside a
    // pinned one, a difference between the sides that is no change of theirs.
    if let Some(cpu) = pin {
        let text = fs::read_to_string(&found[0]).unwrap();
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("# measuring thread: "))
            .unwrap_or("not stated");
        assert!(
            line.starts_with(&format!("pinned to CPU {cpu} ")),
            "{exe}: asked to pin its measuring thread to CPU {cpu}, its samples say \"{line}\" (a bench older than pinning: run check or regress with --unpinned)"
        );
    }
    let load = regress_load(run.started_ns, run.started_ns + run.wall_ns);
    if let Some(keep) = keep {
        // The kept file says what regress judged the run by: its load line
        // the windows around the run, which compare reads in turn (the
        // windows listed stay the run's own, on its samples' clock).
        let text = fs::read_to_string(&found[0]).unwrap();
        let tier_line = adaptive_tier
            .map(|t| format!("# adaptive tier: {t}\n"))
            .unwrap_or_default();
        let mut saw_load = false;
        let kept: String = text.lines().map(|line| match line.strip_prefix("# load: ") {
            Some(_) => {
                saw_load = true;
                format!("# load: {load}\n# load measured by: bench-hashes regress, around the run (the windows below are the run's own)\n{tier_line}")
            }
            None => format!("{line}\n"),
        }).collect();
        assert!(
            saw_load,
            "kept samples file {} is missing `# load:` header",
            keep.display()
        );
        fs::write(keep, kept)
            .unwrap_or_else(|error| panic!("cannot keep {}: {error}", keep.display()));
    }
    fs::remove_dir_all(&directory).unwrap();
    (file, load)
}

/// Maximum local wait for load windows to cover a finished child run before
/// treating background load as unavailable instead of spinning indefinitely.
const REGRESS_LOAD_DEADLINE_NS: u64 = 2 * clocks::load::WINDOW_NS;

fn regress_load_with(
    start_ns: u64,
    end_ns: u64,
    measured: bool,
    deadline_ns: u64,
    mut poll: impl FnMut() -> (Vec<clocks::load::Window>, bool, u64),
    mut sleep_step: impl FnMut(),
) -> String {
    if !measured {
        return clocks::load::describe(&[]);
    }
    loop {
        let (windows, available, elapsed_ns) = poll();
        if windows.last().is_some_and(|last| last.end_ns >= end_ns) {
            let overlapping: Vec<clocks::load::Window> = windows
                .into_iter()
                .filter(|w| w.end_ns > start_ns && w.start_ns < end_ns)
                .collect();
            return clocks::load::describe(&overlapping);
        }
        if !available || elapsed_ns >= deadline_ns {
            return "unavailable: background load windows did not cover the run".to_owned();
        }
        sleep_step();
    }
}

/// The load in the windows of this process overlapping `start_ns` to
/// `end_ns` (clocks::load's line for them), once a window covers the end:
/// stops with an unavailable (non-quiet) line if the load instrument stops
/// responding or fails to cover `end_ns` within `REGRESS_LOAD_DEADLINE_NS`.
pub(crate) fn regress_load(start_ns: u64, end_ns: u64) -> String {
    let started = clocks::now();
    regress_load_with(
        start_ns,
        end_ns,
        clocks::load::MEASURED,
        REGRESS_LOAD_DEADLINE_NS,
        || {
            (
                clocks::load::windows(),
                clocks::load::available(),
                clocks::since_ns(started),
            )
        },
        || std::thread::sleep(std::time::Duration::from_millis(50)),
    )
}

/// A ratio in thousandths as the signed change it is: 1,206 is "+20.6%".
pub(crate) fn percent(permille: u64) -> String {
    let d = permille as i64 - 1000;
    format!(
        "{}{}.{}%",
        if d < 0 { "-" } else { "+" },
        d.abs() / 10,
        d.abs() % 10
    )
}

/// Hardware-counter summary appended to a judged `regress` line when every
/// pair carries non-zero counts on both sides.
pub(crate) fn counter_note(
    cycles: &[(u128, u128)],
    instructions: &[(u128, u128)],
    misses: &[(u128, u128)],
    pairs: usize,
) -> String {
    let mut parts = Vec::new();
    for (name, series) in [
        ("cycles", cycles),
        ("instructions", instructions),
        ("cache misses", misses),
    ] {
        if series.len() == pairs && pairs > 0 {
            parts.push(format!(
                "{name} {}",
                percent(clocks::summary::geometric_mean_permille(series))
            ));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", parts.join(", "))
    }
}

/// A judged cell's line: its verdict and the ratio judged, then how far
/// the pairs spread (each pair is its own link layout, so the spread is
/// what a layout and a run can move this cell), then every pair.
pub(crate) fn judged_line(word: &str, key: &str, ratio_permille: u64, pairs: &[u64]) -> String {
    let (least, most) = (
        pairs
            .iter()
            .copied()
            .min()
            .expect("a judged cell has pairs"),
        pairs
            .iter()
            .copied()
            .max()
            .expect("a judged cell has pairs"),
    );
    let all: Vec<String> = pairs.iter().map(|&r| percent(r)).collect();
    format!(
        "  {word} {key}: {} (the pairs' geometric mean; {} pairs, from {} to {}: {})",
        percent(ratio_permille),
        pairs.len(),
        percent(least),
        percent(most),
        all.join(" ")
    )
}

pub(crate) fn regress_command(arguments: &[String]) -> i32 {
    let usage = "usage: bench-hashes regress [--contenders A,B [--points P,Q] | --cells KEY|P;...] [--judge CELL;CELL] [--pairs N] [--rounds K] [--keep DIR] [--variance-prior FILE] [--adaptive-noisy] [--unpinned] OLD_EXE... -- NEW_EXE... (pair i runs the i-th of each, round robin; bench-hashes check builds the sides and runs the cells its caller names; each pair's runs take their samples after a gap on one CPU, pairs alternating core parity, unless --unpinned)";
    let mut arguments = arguments;
    let (mut contenders, mut points, mut cells, mut pairs, mut chosen_rounds, mut keep) =
        (None, None, None, REGRESS_PAIRS, None, None);
    let mut prior_path: Option<std::path::PathBuf> = None;
    let mut adaptive_noisy = false;
    let mut only: Option<Vec<String>> = None;
    let mut unpinned = false;
    while let Some(name) = arguments
        .first()
        .filter(|a| a.starts_with("--") && *a != "--")
    {
        if name == "--unpinned" {
            unpinned = true;
            arguments = &arguments[1..];
            continue;
        }
        if name == "--adaptive-noisy" {
            adaptive_noisy = true;
            arguments = &arguments[1..];
            continue;
        }
        assert!(arguments.len() > 1, "{name} needs a value\n{usage}");
        let value = arguments[1].clone();
        let count = || {
            value
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .unwrap_or_else(|| panic!("{name} takes a positive count\n{usage}"))
        };
        match name.as_str() {
            "--contenders" => contenders = Some(value.clone()),
            "--points" => points = Some(value.clone()),
            "--cells" => cells = Some(value.clone()),
            "--pairs" => pairs = count(),
            "--rounds" => chosen_rounds = Some(count()),
            "--keep" => keep = Some(std::path::PathBuf::from(&value)),
            "--variance-prior" => prior_path = Some(std::path::PathBuf::from(&value)),
            "--judge" => only = Some(value.split(';').map(str::to_string).collect()),
            _ => panic!("unknown option {name}\n{usage}"),
        }
        arguments = &arguments[2..];
    }
    let prior = prior_path
        .as_deref()
        .map(crate::prior::VariancePriorFile::read);
    assert!(
        !adaptive_noisy || prior.is_some(),
        "--adaptive-noisy requires --variance-prior FILE\n{usage}"
    );
    assert!(
        !adaptive_noisy || only.is_none(),
        "--adaptive-noisy cannot be combined with --judge\n{usage}"
    );
    assert!(
        pairs >= 3,
        "--pairs: the rule needs at least three pairs\n{usage}"
    );
    if let Some(keep) = &keep {
        prepare_keep_dir(keep);
    }
    // The machine first: a run on a busy machine abstains at its end; ten
    // quiet seconds now say so before it (check asks the same before its
    // build), tried for up to two minutes, since check's builds leave load
    // behind them for a few seconds.
    if let Err(reason) = clocks::load::quiet_within(120) {
        println!(
            "regress: {reason}. No verdict (exit 2); run when nothing else runs on the machine."
        );
        return 2;
    }
    assert!(
        cells.is_none() || (contenders.is_none() && points.is_none()),
        "--cells stands in place of --contenders and --points\n{usage}"
    );
    assert!(
        points.is_none() || contenders.is_some(),
        "--points narrows a --contenders check\n{usage}"
    );
    let scope = match (cells, contenders) {
        (Some(cells), _) => RegressScope::Cells(cells),
        (None, Some(contenders)) => RegressScope::Chosen { contenders, points },
        (None, None) => RegressScope::Full,
    };
    let split = arguments.iter().position(|a| a == "--").expect(usage);
    let (old_exes, new_exes) = (&arguments[..split], &arguments[split + 1..]);
    assert!(!old_exes.is_empty() && !new_exes.is_empty(), "{usage}");
    let rounds = chosen_rounds.unwrap_or(REGRESS_ROUNDS);
    // Each pair's CPU (bench-hashes #69): its two runs take their samples
    // after a gap there, so the core is no difference between the sides.
    let allowed = allowed_cpu();
    let pin_for = |pair: usize| -> Option<usize> {
        if unpinned {
            None
        } else {
            topology().measuring_cpu(pair, &allowed)
        }
    };
    let base_pins: Vec<Option<usize>> = (0..pairs).map(&pin_for).collect();
    match (unpinned, base_pins.iter().flatten().count()) {
        (true, _) => eprintln!("regress: --unpinned: the OS places every run's measuring thread"),
        (false, 0) => eprintln!("regress: no CPU to pin to (no thread affinity or topology here): the OS places every run's measuring thread"),
        (false, _) => {
            let mut cpus: Vec<usize> = base_pins.iter().flatten().copied().collect();
            cpus.sort();
            cpus.dedup();
            eprintln!("regress: each pair's runs take their samples after a gap on one CPU, the pairs alternating core parity over the cache domains: CPUs {}", cpus.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(","));
        }
    }
    eprintln!(
        "regress: {pairs} run pairs using {} distinct new executable paths and {} old, over {}{}",
        executable_paths_used(new_exes, pairs),
        executable_paths_used(old_exes, pairs),
        scope.describe(),
        chosen_rounds.map_or(String::new(), |k| format!(", {k} rounds a run"))
    );
    let mut run_index = 0;
    // One calibration a side, by its first build, for the whole check: every
    // run takes the sizes (Sizes). A cell both sides measure takes the old
    // side's size, so both do the same work a sample; a cell only one side
    // measures (a --bench comparison whose cells changed), its own side's.
    // Each side reads a file of its own: the old side's builds its own
    // calibration (an older bench rejects a size for a cell it lacks, such
    // as one this bench added), the new side's the merged file.
    let sizes = std::env::temp_dir().join(format!(
        "bench-hashes-regress-sizes-{}.tsv",
        std::process::id()
    ));
    let old_sizes = std::env::temp_dir().join(format!(
        "bench-hashes-regress-sizes-{}-old-side.tsv",
        std::process::id()
    ));
    let calibrate = |exe: &str, side: &str| -> String {
        let path = std::env::temp_dir().join(format!(
            "bench-hashes-regress-sizes-{}-{side}.tsv",
            std::process::id()
        ));
        let calibration = std::process::Command::new(exe)
            .args(scope.arguments(rounds))
            .arg("--calibrate-only")
            .arg(&path)
            .stdout(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|error| panic!("failed to run {exe}: {error}"));
        assert!(
            calibration.status.success(),
            "{exe} --calibrate-only failed\n{}",
            String::from_utf8_lossy(&calibration.stderr).trim_end()
        );
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        text
    };
    let old_calibration = calibrate(&old_exes[0], "old");
    let merged = merge_sizes(&old_calibration, &calibrate(&new_exes[0], "new"));
    fs::write(&sizes, merged)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", sizes.display()));
    fs::write(&old_sizes, old_calibration)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", old_sizes.display()));
    if let Some(keep) = &keep {
        fs::copy(&sizes, keep.join("sizes.tsv"))
            .unwrap_or_else(|error| panic!("cannot keep the sizes: {error}"));
    }
    let mut unreliable = Vec::new();
    let mut powers: Vec<String> = Vec::new();
    let (mut old_builds, mut new_builds): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut ratios: std::collections::BTreeMap<String, Vec<u64>> =
        std::collections::BTreeMap::new();
    let mut pairs_means: std::collections::BTreeMap<String, Vec<(u128, u128)>> =
        std::collections::BTreeMap::new();
    // A run's means, and its load line when clocks found it no evidence
    // (other programs busy, or no load window).
    let mut instruction_ratios: std::collections::BTreeMap<String, Vec<u64>> =
        std::collections::BTreeMap::new();
    let mut cycle_pairs: std::collections::BTreeMap<String, Vec<(u128, u128)>> =
        std::collections::BTreeMap::new();
    let mut instruction_pairs: std::collections::BTreeMap<String, Vec<(u128, u128)>> =
        std::collections::BTreeMap::new();
    let mut miss_pairs: std::collections::BTreeMap<String, Vec<(u128, u128)>> =
        std::collections::BTreeMap::new();
    // A run's means (wall, and hardware counts a unit where the machine
    // counts them), and its load line when clocks found it no evidence
    // (other programs busy, or no load window).
    let mut means = |exe: &str,
                     side: &str,
                     pin: Option<usize>,
                     run_scope: &RegressScope,
                     adaptive_tier: Option<usize>|
     -> (
        crate::Map<String, u128>,
        crate::Map<String, CellCounters>,
        Option<String>,
        Option<std::path::PathBuf>,
    ) {
        run_index += 1;
        let kept = keep
            .as_ref()
            .map(|dir| dir.join(format!("run-{run_index:03}-{side}.tsv")));
        let side_sizes = if side == "old" { &old_sizes } else { &sizes };
        let (file, load) = regress_run(
            exe,
            side,
            rounds,
            run_scope,
            side_sizes,
            kept.as_deref(),
            pin,
            adaptive_tier,
        );
        if let (Some(prior), Some(pp)) = (prior.as_ref(), prior_path.as_deref()) {
            let cpu = crate::prior::header_cpu_type(&file).unwrap_or_else(|| {
                panic!("{exe}: missing `# cpu type:` header for --variance-prior")
            });
            prior.verify_cpu(cpu, pp);
        }
        let builds = if side == "old" {
            &mut old_builds
        } else {
            &mut new_builds
        };
        let build = file_provenance(&file);
        if !builds.contains(&build) {
            builds.push(build);
        }
        if !powers.contains(&file.power) {
            powers.push(file.power.clone());
        }
        // Where clocks measures no load (macOS: clocks::load's doc), a run's
        // line says "not measured", and the run is evidence: keep that
        // machine quiet by hand while it measures.
        let busy = (clocks::load::MEASURED && !load.starts_with("quiet")).then_some(load);
        let counters = cell_counters(&file);
        (
            file.cells
                .into_iter()
                .map(|(key, samples)| (key, Mean::of(&samples).fixed().0))
                .collect(),
            counters,
            busy,
            kept,
        )
    };
    let mut run_pair =
        |pair_idx: usize,
         label: &str,
         run_scope: &RegressScope,
         adaptive_tier: Option<usize>,
         unreliable: &mut Vec<String>,
         ratios: &mut std::collections::BTreeMap<String, Vec<u64>>,
         pairs_means: &mut std::collections::BTreeMap<String, Vec<(u128, u128)>>,
         instruction_ratios: &mut std::collections::BTreeMap<String, Vec<u64>>,
         cycle_pairs: &mut std::collections::BTreeMap<String, Vec<(u128, u128)>>,
         instruction_pairs: &mut std::collections::BTreeMap<String, Vec<(u128, u128)>>,
         miss_pairs: &mut std::collections::BTreeMap<String, Vec<(u128, u128)>>| {
            let began = clocks::now();
            // A pair with a run that is no evidence runs again, in the same
            // order, up to REGRESS_REPEATS times (a process launch on macOS
            // now and then costs other programs about 1.7 CPU-seconds inside
            // a run's window: fork runner jobs 1304-1305, October 5, 2026).
            // When the first side is already busy and retries remain, skip the
            // second side rather than spending a full run only to discard both.
            let (old_exe, new_exe) = (
                &old_exes[pair_idx % old_exes.len()],
                &new_exes[pair_idx % new_exes.len()],
            );
            let pin = pin_for(pair_idx);
            let ((old, old_counters), (new, new_counters), pair_unreliable) = run_pair_with_retries(
                pair_idx % 2 == 0,
                REGRESS_REPEATS,
                |is_old| {
                    let (exe, side) = if is_old {
                        (old_exe, "old")
                    } else {
                        (new_exe, "new")
                    };
                    let (m, c, busy, path) = means(exe, side, pin, run_scope, adaptive_tier);
                    ((m, c), busy, path)
                },
                |old_path, new_path, busy| {
                    keep_retried_pair(
                        old_path.map(std::path::PathBuf::as_path),
                        new_path.map(std::path::PathBuf::as_path),
                    );
                    eprintln!("regress: {label} again: {}", busy.join("; "));
                },
            );
            unreliable.extend(pair_unreliable);
            for (key, old_count) in &old_counters {
                let Some(new_count) = new_counters.get(key) else {
                    continue;
                };
                if let (Some(o), Some(n)) = (old_count.cycles, new_count.cycles) {
                    cycle_pairs.entry(key.clone()).or_default().push((o, n));
                }
                if let (Some(o), Some(n)) = (old_count.instructions, new_count.instructions) {
                    instruction_ratios
                        .entry(key.clone())
                        .or_default()
                        .push(clocks::summary::ratio_permille(n, o));
                    instruction_pairs
                        .entry(key.clone())
                        .or_default()
                        .push((o, n));
                }
                if let (Some(o), Some(n)) = (old_count.cache_misses, new_count.cache_misses) {
                    miss_pairs.entry(key.clone()).or_default().push((o, n));
                }
            }
            for (key, old_mean) in &old {
                let Some(&new_mean) = new.get(key) else {
                    continue;
                };
                ratios
                    .entry(key.clone())
                    .or_default()
                    .push(clocks::summary::ratio_permille(new_mean, *old_mean));
                pairs_means
                    .entry(key.clone())
                    .or_default()
                    .push((*old_mean, new_mean));
            }
            let tenths = (clocks::since_ns(began) + 50_000_000) / 100_000_000;
            eprintln!("regress: {label} in {}.{} s", tenths / 10, tenths % 10);
        };
    for pair in 0..pairs {
        let label = format!("pair {} of {pairs}", pair + 1);
        run_pair(
            pair,
            &label,
            &scope,
            None,
            &mut unreliable,
            &mut ratios,
            &mut pairs_means,
            &mut instruction_ratios,
            &mut cycle_pairs,
            &mut instruction_pairs,
            &mut miss_pairs,
        );
    }
    let base_keys: Vec<String> = pairs_means
        .iter()
        .filter(|(_, m)| m.len() == pairs)
        .map(|(k, _)| k.clone())
        .collect();
    let expected_pairs: std::collections::BTreeMap<String, usize> = if adaptive_noisy
        && unreliable.is_empty()
    {
        assert_eq!(
                base_keys.len(),
                pairs_means.len(),
                "--adaptive-noisy: every paired cell must appear in all {pairs} base pairs (found {} incomplete)",
                pairs_means.len() - base_keys.len()
            );
        let (expected, tiers) = plan_adaptive_tiers(&base_keys, prior.as_ref().unwrap(), pairs);
        let mut pair_idx = pairs;
        for tier in &tiers {
            let tier_scope = RegressScope::Cells(tier.cells_spec.clone());
            eprintln!(
                "regress: adaptive tier {} pairs: {} extra pairs over {}",
                tier.target_pairs, tier.extra_pairs, tier.cells_spec
            );
            for extra in 0..tier.extra_pairs {
                let label = format!(
                    "adaptive tier-{} pair {} of {}",
                    tier.target_pairs,
                    extra + 1,
                    tier.extra_pairs
                );
                run_pair(
                    pair_idx,
                    &label,
                    &tier_scope,
                    Some(tier.target_pairs),
                    &mut unreliable,
                    &mut ratios,
                    &mut pairs_means,
                    &mut instruction_ratios,
                    &mut cycle_pairs,
                    &mut instruction_pairs,
                    &mut miss_pairs,
                );
                pair_idx += 1;
            }
        }
        expected
    } else {
        base_keys.into_iter().map(|k| (k, pairs)).collect()
    };
    print_sides("regress", &old_builds, &new_builds);
    let power = format!("regress: power during the check: {}", powers.join("; "));
    if !unreliable.is_empty() {
        println!("regress: other programs kept the machine busy, or clocks saw no load window, during {} runs. No verdict (exit 2); run again when nothing else runs on the machine.", unreliable.len());
        for load in &unreliable {
            println!("  {load}");
        }
        println!("{power}");
        return 2;
    }
    // The cells judged (the points' solo cells; with --full or a chosen
    // selection, every cell every pair measured), all at once
    // (clocks::summary::discoveries).
    // With --judge, those cells alone: a second stage's family (check).
    let judged: Vec<&String> = pairs_means
        .iter()
        .filter(|(k, m)| expected_pairs.get(*k).is_some_and(|&exp| m.len() == exp))
        .map(|(k, _)| k)
        .filter(|k| only.as_ref().is_none_or(|only| only.contains(k)))
        .collect();
    if let Some(only) = &only {
        assert_eq!(
            judged.len(),
            only.len(),
            "--judge: every cell named is measured in every pair"
        );
    } else if adaptive_noisy {
        assert_eq!(
            judged.len(),
            expected_pairs.len(),
            "--adaptive-noisy: every base cell must complete its planned pair count"
        );
    }
    let tested: Vec<Vec<(u128, u128)>> = judged.iter().map(|k| pairs_means[*k].clone()).collect();
    let judged_keys: Vec<String> = judged.iter().map(|k| (*k).clone()).collect();
    let priors: Vec<Option<clocks::summary::VariancePrior>> = match &prior {
        Some(p) => p.lookup_for(&judged_keys),
        None => vec![None; judged_keys.len()],
    };
    if let Some(pp) = prior_path.as_deref() {
        let active = priors
            .iter()
            .filter(|p| p.is_some_and(|v| v.df >= clocks::summary::PRIOR_MIN_DF))
            .count();
        eprintln!(
            "regress: variance prior {} active on {active} of {} judged cells (df >= {}, capped at {})",
            pp.display(),
            judged_keys.len(),
            clocks::summary::PRIOR_MIN_DF,
            clocks::summary::PRIOR_MAX_DF
        );
    }
    let (judgments, measurement) = judge_once_with_priors(&tested, &priors);
    let mut slower = 0;
    // The level cells a second stage may take: those whose instructions
    // moved beyond their margin (the code's doing), by their place among
    // the moved, and those slower beyond the wall margin, by their rank.
    let mut moved_suspects: Vec<(usize, &String)> = Vec::new();
    let mut slower_suspects: Vec<(usize, &String)> = Vec::new();
    let complete_instruction_ratios: std::collections::BTreeMap<String, Vec<u64>> =
        instruction_ratios
            .iter()
            .filter(|(k, r)| expected_pairs.get(*k).is_some_and(|&exp| r.len() == exp))
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect();
    let moved: Vec<(String, u64)> = instructions_moved(&complete_instruction_ratios, pairs)
        .into_iter()
        .filter(|(k, _)| only.as_ref().is_none_or(|only| only.contains(k)))
        .collect();
    for (i, (key, judgment)) in judged.into_iter().zip(judgments).enumerate() {
        // A row whose measurement an earlier row holds (an owned cell
        // measured as its lent twin): its verdict printed, not counted again.
        let first = measurement[i] == i;
        if judgment.verdict == clocks::summary::Verdict::Level {
            if first && moved.iter().any(|(k, _)| k == key) {
                // Its place among the moved, the largest move first.
                let place = moved.iter().position(|(k, _)| k == key).unwrap();
                moved_suspects.push((place, key));
            } else if first && judgment.ratio_permille > 1000 + REGRESS_MARGIN_PERMILLE {
                slower_suspects.push((judgment.rank, key));
            }
            continue;
        }
        let word = if judgment.verdict == clocks::summary::Verdict::Slower {
            slower += usize::from(first);
            "SLOWER"
        } else {
            "faster"
        };
        let note = counter_note(
            cycle_pairs.get(key).map(Vec::as_slice).unwrap_or(&[]),
            instruction_pairs.get(key).map(Vec::as_slice).unwrap_or(&[]),
            miss_pairs.get(key).map(Vec::as_slice).unwrap_or(&[]),
            pairs_means[key].len(),
        );
        println!(
            "{}{note}",
            judged_line(word, key, judgment.ratio_permille, &ratios[key])
        );
    }
    if slower > 0 {
        println!("regress: REGRESSION: {slower} cells slower");
    } else {
        println!("regress: no cell slower");
    }
    // The remaining level cells slower beyond the margin, the strongest
    // evidence first: what a second stage confirms on fresh pairs (check).
    // Emitted even when Stage 1 already confirmed other regressions so one
    // slower cell never locks out Stage-2 confirmation of the remaining
    // suspects.
    if only.is_none() || slower == 0 {
        moved_suspects.sort();
        slower_suspects.sort();
        let moved_in_order: Vec<&str> = moved_suspects.iter().map(|(_, k)| k.as_str()).collect();
        let slower_in_order: Vec<&str> = slower_suspects.iter().map(|(_, k)| k.as_str()).collect();
        let suspects = suspects_in_turn(&moved_in_order, &slower_in_order);
        if instruction_ratios.is_empty() {
            println!("regress: this machine counts no instructions; the suspects are wall's alone");
        } else if moved.is_empty() {
            println!(
                "regress: no level cell's instructions moved beyond {}",
                percent(1000 + INSTRUCTIONS_MARGIN_PERMILLE)
            );
        } else {
            let listed: Vec<String> = moved
                .iter()
                .map(|(k, r)| format!("{k} {}", percent(*r)))
                .collect();
            println!(
                "regress: instructions moved beyond {} in {} level cells, suspects first: {}",
                percent(1000 + INSTRUCTIONS_MARGIN_PERMILLE),
                moved.len(),
                listed.join("; ")
            );
        }
        if !suspects.is_empty() {
            println!("regress: suspects: {}", suspects.join(";"));
        }
    }
    let measures_servil_mt = pairs_means
        .keys()
        .any(|k| k.starts_with("blake3-servil-mt|"));
    if only.is_none()
        && measures_servil_mt
        && supports_pipeline_lifecycle(&old_exes[0])
        && supports_pipeline_lifecycle(&new_exes[0])
    {
        if !run_pipeline_lifecycle_check(old_exes, new_exes) {
            slower += 1;
            println!("regress: REGRESSION: Pipeline cold create/drop lifecycle regressed");
        }
    }
    let measures_servil_st = pairs_means
        .keys()
        .any(|k| k.starts_with("blake3-servil-st|"));
    if only.is_none() && measures_servil_st {
        if let (Some(old_probe), Some(new_probe)) = (
            find_default_profile_probe(&old_exes[0]),
            find_default_profile_probe(&new_exes[0]),
        ) {
            if !run_default_profile_check(&old_probe, &new_probe) {
                slower += 1;
                println!(
                    "regress: REGRESSION: default-profile (lto=false) cross-crate call regressed"
                );
            }
        }
    }
    println!("{power}");
    i32::from(slower > 0)
}

/// Minimum RSS delta (bytes) and relative growth (permille) required in every
/// pair to flag an eager-faulting / memory-lifecycle regression.
const LIFECYCLE_RSS_MIN_DELTA_BYTES: u64 = 32 * 1024 * 1024;
const LIFECYCLE_RSS_MARGIN_PERMILLE: u64 = 250;
/// Minimum wall-time delta (ns) and relative growth (permille) required in
/// every pair to flag a cold Pipeline create/drop latency regression without
/// false alarms from 1-2 ms child-process startup jitter.
const LIFECYCLE_WALL_MIN_DELTA_NS: u64 = 10_000_000;
const LIFECYCLE_WALL_MARGIN_PERMILLE: u64 = 500;
const LIFECYCLE_PAIRS: usize = 4;

fn supports_pipeline_lifecycle(exe: &str) -> bool {
    std::process::Command::new(exe)
        .args(["pipeline-lifecycle", "--check"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[derive(Debug, PartialEq, Eq)]
struct LifecycleVerdict {
    wall_slower: bool,
    rss_higher: bool,
}

fn judge_lifecycle_pairs(wall: &[(u64, u64)], rss: &[(u64, u64)]) -> LifecycleVerdict {
    let wall_slower = !wall.is_empty()
        && wall.iter().all(|&(o, n)| {
            n.saturating_sub(o) >= LIFECYCLE_WALL_MIN_DELTA_NS
                && u128::from(n) * 1000
                    >= u128::from(o) * u128::from(1000 + LIFECYCLE_WALL_MARGIN_PERMILLE)
        });
    let rss_higher = !rss.is_empty()
        && rss.iter().all(|&(o, n)| {
            n.saturating_sub(o) >= LIFECYCLE_RSS_MIN_DELTA_BYTES
                && u128::from(n) * 1000
                    >= u128::from(o) * u128::from(1000 + LIFECYCLE_RSS_MARGIN_PERMILLE)
        });
    LifecycleVerdict {
        wall_slower,
        rss_higher,
    }
}

fn median_u64(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

fn run_pipeline_lifecycle_once(exe: &str, side: &str) -> (u64, Option<u64>) {
    let mut command = std::process::Command::new(exe);
    let run = clocks::child::run(
        command
            .arg("pipeline-lifecycle")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped()),
    );
    assert!(
        run.success(),
        "regress: {side} {exe} pipeline-lifecycle failed ({})",
        run.ended
    );
    (run.wall_ns, run.max_rss_bytes)
}

/// Compare cold `Pipeline::new(rooms=4096)` + 1 message + `Drop` across
/// alternating fresh child processes, returning `true` when both cold wall time
/// and peak RSS stay within bounds (bench-hashes #303).
fn run_pipeline_lifecycle_check(old_exes: &[String], new_exes: &[String]) -> bool {
    let mut wall_pairs = Vec::with_capacity(LIFECYCLE_PAIRS);
    let mut rss_pairs = Vec::with_capacity(LIFECYCLE_PAIRS);
    for pair in 0..LIFECYCLE_PAIRS {
        let old_exe = &old_exes[pair % old_exes.len()];
        let new_exe = &new_exes[pair % new_exes.len()];
        let ((ow, or), (nw, nr)) = if pair % 2 == 0 {
            let o = run_pipeline_lifecycle_once(old_exe, "old");
            (o, run_pipeline_lifecycle_once(new_exe, "new"))
        } else {
            let n = run_pipeline_lifecycle_once(new_exe, "new");
            (run_pipeline_lifecycle_once(old_exe, "old"), n)
        };
        wall_pairs.push((ow, nw));
        if let (Some(o), Some(n)) = (or, nr) {
            rss_pairs.push((o, n));
        }
    }
    let verdict = judge_lifecycle_pairs(&wall_pairs, &rss_pairs);
    let old_w = median_u64(&wall_pairs.iter().map(|&(o, _)| o).collect::<Vec<_>>()) as f64 / 1e6;
    let new_w = median_u64(&wall_pairs.iter().map(|&(_, n)| n).collect::<Vec<_>>()) as f64 / 1e6;
    let rss_text = if rss_pairs.is_empty() {
        "peak RSS unavailable".to_owned()
    } else {
        let old_r = median_u64(&rss_pairs.iter().map(|&(o, _)| o).collect::<Vec<_>>()) as f64
            / (1024.0 * 1024.0);
        let new_r = median_u64(&rss_pairs.iter().map(|&(_, n)| n).collect::<Vec<_>>()) as f64
            / (1024.0 * 1024.0);
        format!("peak RSS {old_r:.1} -> {new_r:.1} MiB")
    };
    if verdict.wall_slower || verdict.rss_higher {
        let mut reasons = Vec::new();
        if verdict.wall_slower {
            reasons.push("wall time");
        }
        if verdict.rss_higher {
            reasons.push("peak RSS");
        }
        println!(
            "  SLOWER blake3-servil-mt|lifecycle|PipelineCreateDrop|4096 rooms: wall {old_w:.2} -> {new_w:.2} ms; {rss_text} (regressed: {})",
            reasons.join(", ")
        );
        false
    } else {
        println!(
            "regress: pipeline lifecycle (4096 rooms, {LIFECYCLE_PAIRS} pairs): wall {old_w:.2} -> {new_w:.2} ms; {rss_text} (level)"
        );
        true
    }
}

const DEFAULT_PROFILE_PAIRS: usize = 4;
const DEFAULT_PROFILE_MARGIN_PERMILLE: u64 = 50;

fn find_default_profile_probe(exe: &str) -> Option<String> {
    let p = std::path::Path::new(exe);
    let sibling = p.with_file_name("default-profile-probe");
    let target_probe = p
        .parent()
        .and_then(|d| d.parent())
        .map(|d| d.join("release-nolto").join("default-profile-probe"));
    // `check` relinks layouts into `<side>/layouts/<side>-N` beside `<side>/target/`.
    let layout_probe = p.parent().and_then(|d| d.parent()).map(|d| {
        d.join("target")
            .join("release-nolto")
            .join("default-profile-probe")
    });
    for cand in [Some(sibling), target_probe, layout_probe]
        .into_iter()
        .flatten()
    {
        if cand.is_file()
            && std::process::Command::new(&cand)
                .arg("--check")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        {
            return Some(cand.to_string_lossy().into_owned());
        }
    }
    None
}

fn run_default_profile_once(
    probe: &str,
    side: &str,
) -> std::collections::BTreeMap<String, (u64, u64)> {
    let out = std::process::Command::new(probe)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap_or_else(|e| panic!("regress: {side} {probe}: {e}"));
    assert!(
        out.status.success(),
        "regress: {side} {probe} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("UTF-8");
    let mut map = std::collections::BTreeMap::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() == 4 {
            let key = format!("{}|{}", cols[0], cols[1]);
            let ns: u64 = cols[2].parse().expect("ns_per_1000");
            let cyc: u64 = cols[3].parse().expect("cyc_per_1000");
            map.insert(key, (ns, cyc));
        }
    }
    assert!(
        !map.is_empty(),
        "regress: {side} {probe} emitted no measurements"
    );
    map
}

fn judge_default_profile_pairs(pairs: &[(u64, u64)]) -> bool {
    !pairs.is_empty()
        && pairs.iter().all(|&(o, n)| {
            o > 0
                && u128::from(n) * 1000
                    >= u128::from(o) * u128::from(1000 + DEFAULT_PROFILE_MARGIN_PERMILLE)
        })
}

/// Compare cross-crate `convenience::hash`, `throughput::hash_blocks`, and
/// `TreeHasher::new(Mode::Plain).hash` under Cargo's default `lto = false`
/// profile across alternating runs, flagging any cell `>= +5%` slower in
/// every pair.
fn run_default_profile_check(old_probe: &str, new_probe: &str) -> bool {
    let mut cell_ns: std::collections::BTreeMap<String, Vec<(u64, u64)>> =
        std::collections::BTreeMap::new();
    let mut cell_cyc: std::collections::BTreeMap<String, Vec<(u64, u64)>> =
        std::collections::BTreeMap::new();
    for pair in 0..DEFAULT_PROFILE_PAIRS {
        let (o_map, n_map) = if pair % 2 == 0 {
            let o = run_default_profile_once(old_probe, "old");
            (o, run_default_profile_once(new_probe, "new"))
        } else {
            let n = run_default_profile_once(new_probe, "new");
            (run_default_profile_once(old_probe, "old"), n)
        };
        for (k, &(o_ns, o_cyc)) in &o_map {
            if let Some(&(n_ns, n_cyc)) = n_map.get(k) {
                cell_ns.entry(k.clone()).or_default().push((o_ns, n_ns));
                if o_cyc > 0 && n_cyc > 0 {
                    cell_cyc.entry(k.clone()).or_default().push((o_cyc, n_cyc));
                }
            }
        }
    }
    let mut ok = true;
    let mut parts = Vec::new();
    for (k, ns_pairs) in &cell_ns {
        let cyc_pairs = cell_cyc.get(k).filter(|v| v.len() == ns_pairs.len());
        let regressed = match cyc_pairs {
            Some(cp) => judge_default_profile_pairs(cp),
            None => judge_default_profile_pairs(ns_pairs),
        };
        let o_ns =
            median_u64(&ns_pairs.iter().map(|&(o, _)| o).collect::<Vec<_>>()) as f64 / 1000.0;
        let n_ns =
            median_u64(&ns_pairs.iter().map(|&(_, n)| n).collect::<Vec<_>>()) as f64 / 1000.0;
        let metric = if let Some(cp) = cyc_pairs {
            let o_c = median_u64(&cp.iter().map(|&(o, _)| o).collect::<Vec<_>>()) as f64 / 1000.0;
            let n_c = median_u64(&cp.iter().map(|&(_, n)| n).collect::<Vec<_>>()) as f64 / 1000.0;
            let pct = (n_c / o_c - 1.0) * 100.0;
            format!("{o_c:.0}->{n_c:.0} cyc ({pct:+.1}%)")
        } else {
            let pct = (n_ns / o_ns - 1.0) * 100.0;
            format!("{o_ns:.1}->{n_ns:.1} ns ({pct:+.1}%)")
        };
        if regressed {
            ok = false;
            println!("  SLOWER blake3-servil-st|default-profile|{k}: {metric}");
        }
        parts.push(format!("{k}={metric}"));
    }
    println!(
        "regress: default-profile (lto=false, {DEFAULT_PROFILE_PAIRS} pairs): {}",
        parts.join(", ")
    );
    ok
}

/// The cells whose instructions a unit moved beyond INSTRUCTIONS_MARGIN_
/// PERMILLE the same way in every pair, the largest median move first:
/// the solo cells of single-threaded contenders (whose calling thread
/// does the whole work), each counted in every pair (a cell a side lacks
/// counts for says nothing). Every pair, since a change in the code moves
/// the count the same way whatever the layout (#119's cells: x1.0119 in
/// five pairs to four places), where a count that moves with the link
/// layout or the run (the interleaved turns, 0.95-1.02 between pairs of
/// one build) moves both ways (data branch, 2026-11-04/judge3-i7 and
/// judge-i7, aa_instructions.py).
pub(crate) fn instructions_moved(
    ratios: &std::collections::BTreeMap<String, Vec<u64>>,
    min_pairs: usize,
) -> Vec<(String, u64)> {
    let mut moved: Vec<(String, u64)> = ratios
        .iter()
        .filter(|(key, r)| r.len() >= min_pairs && instructions_tell(key))
        .filter_map(|(key, r)| {
            let mut sorted = r.clone();
            sorted.sort_unstable();
            let median = sorted[sorted.len() / 2];
            let (least, most) = (sorted[0], sorted[sorted.len() - 1]);
            let all_more = least > 1000 + INSTRUCTIONS_MARGIN_PERMILLE;
            let all_fewer = most < 1000 - INSTRUCTIONS_MARGIN_PERMILLE;
            (all_more || all_fewer).then(|| (key.clone(), median))
        })
        .collect();
    moved.sort_by_key(|(key, median)| (std::cmp::Reverse(median.abs_diff(1000)), key.clone()));
    moved
}

/// Whether a cell's calling-thread instructions are the code's alone: a
/// solo cell of a contender without a pool.
pub(crate) fn instructions_tell(key: &str) -> bool {
    let mut fields = key.split('|');
    let (Some(contender), Some(scenario)) = (fields.next(), fields.next()) else {
        return false;
    };
    scenario == "solo"
        && Algorithm::ALL
            .into_iter()
            .find(|a| a.key() == contender)
            .is_some_and(|a| !a.multithreaded())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regress_load_stops_on_lost_coverage_and_unavailable_instrument() {
        let w = |start_ns, end_ns, other_milli_cpus| clocks::load::Window {
            start_ns,
            end_ns,
            other_milli_cpus,
            steal_milli_cpus: 0,
        };

        // 1. Instrument becomes unavailable after an earlier window ending before end_ns:
        // must stop immediately with a non-quiet unavailable result instead of spinning.
        let mut sleeps = 0usize;
        let out = regress_load_with(
            1_000,
            5_000,
            true,
            REGRESS_LOAD_DEADLINE_NS,
            || (vec![w(0, 2_000, 100)], false, 0),
            || sleeps += 1,
        );
        assert_eq!(sleeps, 0);
        assert!(!out.starts_with("quiet"), "must not read as quiet: {out}");
        assert!(out.starts_with("unavailable:"), "{out}");

        // 2. Coverage stalls even while available=true: must stop at deadline.
        let elapsed = std::cell::Cell::new(0u64);
        let out = regress_load_with(
            1_000,
            5_000,
            true,
            100,
            || (vec![w(0, 2_000, 100)], true, elapsed.get()),
            || elapsed.set(elapsed.get() + 50),
        );
        assert_eq!(elapsed.get(), 100);
        assert!(out.starts_with("unavailable:"), "{out}");

        // 3. Window covers end_ns on the second poll: returns normal quiet line.
        let mut poll_n = 0usize;
        let out = regress_load_with(
            1_000,
            5_000,
            true,
            1_000,
            || {
                poll_n += 1;
                if poll_n == 1 {
                    (vec![w(0, 2_000, 100)], true, 50)
                } else {
                    (vec![w(0, 2_000, 100), w(2_000, 6_000, 50)], true, 100)
                }
            },
            || {},
        );
        assert!(out.starts_with("quiet:"), "{out}");
    }

    #[test]
    fn lifecycle_judge_catches_eager_faulting_without_startup_jitter_false_alarms() {
        const MIB: u64 = 1024 * 1024;
        const MS: u64 = 1_000_000;
        // 1. Level lazy create/drop passes.
        assert_eq!(
            judge_lifecycle_pairs(&[(2 * MS, 2 * MS); 4], &[(8 * MIB, 8 * MIB); 4],),
            LifecycleVerdict {
                wall_slower: false,
                rss_higher: false,
            }
        );
        // 2. Small child-process startup jitter (+50% relative, < +10 ms absolute) passes.
        assert_eq!(
            judge_lifecycle_pairs(&[(2 * MS, 3 * MS); 4], &[(8 * MIB, 12 * MIB); 4],),
            LifecycleVerdict {
                wall_slower: false,
                rss_higher: false,
            }
        );
        // 3. Eager page faulting (+94 ms wall, +256 MiB RSS) fails on both.
        assert_eq!(
            judge_lifecycle_pairs(&[(2 * MS, 96 * MS); 4], &[(8 * MIB, 264 * MIB); 4],),
            LifecycleVerdict {
                wall_slower: true,
                rss_higher: true,
            }
        );
        // 4. RSS-only regression (+256 MiB, wall unchanged) fails on RSS.
        assert_eq!(
            judge_lifecycle_pairs(&[(2 * MS, 2 * MS); 4], &[(8 * MIB, 264 * MIB); 4],),
            LifecycleVerdict {
                wall_slower: false,
                rss_higher: true,
            }
        );
    }

    #[test]
    fn default_profile_judge_catches_consistent_regressions() {
        // 1. Level or < +5% passes.
        assert!(!judge_default_profile_pairs(&[(250_000, 260_000); 4]));
        // 2. Single noisy pair does not fail when other pairs are level.
        assert!(!judge_default_profile_pairs(&[
            (250_000, 410_000),
            (250_000, 252_000),
            (250_000, 251_000),
            (250_000, 250_000),
        ]));
        // 3. Consistent missing-#[inline] regression (+64% in every pair) fails.
        assert!(judge_default_profile_pairs(&[(250_000, 410_000); 4]));
        // 4. Empty pairs never fail.
        assert!(!judge_default_profile_pairs(&[]));
    }

    #[test]
    fn adaptive_target_pairs_and_plan_group_by_selector() {
        use clocks::summary::VariancePrior;
        let vp = |sd: f64, df: usize| VariancePrior {
            log_var: sd * sd,
            df,
        };
        assert_eq!(adaptive_target_pairs(None, 4), 4);
        assert_eq!(adaptive_target_pairs(Some(vp(0.20, 4)), 4), 4);
        assert_eq!(adaptive_target_pairs(Some(vp(0.049, 20)), 4), 4);
        assert_eq!(adaptive_target_pairs(Some(vp(0.051, 20)), 4), 16);
        assert_eq!(adaptive_target_pairs(Some(vp(0.101, 20)), 4), 32);
        assert_eq!(adaptive_target_pairs(Some(vp(0.08, 20)), 24), 24);

        let mut entries = std::collections::BTreeMap::new();
        entries.insert("blake3-servil-mt|solo|OneMessage|64 B".into(), vp(0.01, 20));
        entries.insert(
            "blake3-servil-mt|solo|ContinuousMessages|64 B".into(),
            vp(0.02, 20),
        );
        entries.insert(
            "blake3-servil-mt|shared-os|ContinuousMessages|64 B".into(),
            vp(0.07, 20),
        );
        entries.insert(
            "blake3-servil-mt|solo|ContinuousBatches|1024".into(),
            vp(0.14, 20),
        );
        let prior = crate::prior::VariancePriorFile {
            cpu_type: "TestCPU".into(),
            pooled_pairs: 20,
            pooled_runs: 5,
            entries,
        };
        let base_keys = vec![
            "blake3-servil-mt|solo|OneMessage|64 B".into(),
            "blake3-servil-mt|solo|ContinuousMessages|64 B".into(),
            "blake3-servil-mt|shared-os|ContinuousMessages|64 B".into(),
            "blake3-servil-mt|solo|ContinuousBatches|1024".into(),
        ];
        let (expected, tiers) = plan_adaptive_tiers(&base_keys, &prior, 4);
        assert_eq!(expected["blake3-servil-mt|solo|OneMessage|64 B"], 4);
        // Both solo and shared-os share `--cells blake3-servil-mt|continuous 64 B`, so both get 16.
        assert_eq!(
            expected["blake3-servil-mt|solo|ContinuousMessages|64 B"],
            16
        );
        assert_eq!(
            expected["blake3-servil-mt|shared-os|ContinuousMessages|64 B"],
            16
        );
        assert_eq!(expected["blake3-servil-mt|solo|ContinuousBatches|1024"], 32);
        assert_eq!(
            tiers,
            vec![
                AdaptiveTier {
                    target_pairs: 16,
                    extra_pairs: 12,
                    cells_spec:
                        "blake3-servil-mt|continuous 64 B;blake3-servil-mt|continuous batch 1024"
                            .into(),
                },
                AdaptiveTier {
                    target_pairs: 32,
                    extra_pairs: 16,
                    cells_spec: "blake3-servil-mt|continuous batch 1024".into(),
                },
            ]
        );
    }

    #[test]
    fn judge_once_with_priors_distinguishes_equal_pairs_with_different_priors() {
        use clocks::summary::{VariancePrior, Verdict};
        let pairs = |ratios: &[u128]| {
            ratios
                .iter()
                .map(|&r| (1000u128 << 63, r << 63))
                .collect::<Vec<_>>()
        };
        // Two identical observed series (+20% mean, ~5.5% SD at n=4) plus 500 distinct level cells:
        // cell 0 has no prior (df=3 -> Level), cell 1 has a matching prior (df=23 -> Slower).
        let target = pairs(&[1130, 1180, 1220, 1275]);
        let mut tested = vec![target.clone(), target];
        for i in 0..500u128 {
            let base = (1000 + i) << 63;
            tested.push(vec![
                (base, ((1010 + i) << 63)),
                (base, ((990 + i) << 63)),
                (base, ((1005 + i) << 63)),
                (base, ((995 + i) << 63)),
            ]);
        }
        let mut priors = vec![None; 502];
        priors[1] = Some(VariancePrior {
            log_var: 0.055 * 0.055,
            df: 20,
        });
        let (judgments, measurement) = judge_once_with_priors(&tested, &priors);
        assert_ne!(measurement[0], measurement[1]);
        assert_eq!(judgments[0].verdict, Verdict::Level);
        assert_eq!(judgments[1].verdict, Verdict::Slower);
    }

    #[test]
    fn compare_matching_retains_uniform_and_adaptive_cells_and_drops_asymmetric() {
        let cell = |key: &str, wall: u128| CellSummary {
            key: key.to_owned(),
            wall,
            cpu: None,
            energy: None,
            counters: CellCounters::default(),
        };
        // 4 base pairs with 3 cells (`quiet`, `noisy`, `asym`) + 12 adaptive pairs on `noisy`.
        // `asym` is missing from `new` on pair 3 so it must be dropped; `quiet` keeps 4 pairs
        // and `noisy` keeps 16 pairs in `old`'s first-seen order.
        let mut old_runs = Vec::new();
        let mut new_runs = Vec::new();
        for p in 0..4usize {
            old_runs.push(vec![
                cell("quiet", 100),
                cell("noisy", 200),
                cell("asym", 300),
            ]);
            let mut n = vec![cell("quiet", 101), cell("noisy", 240)];
            if p < 3 {
                n.push(cell("asym", 300));
            }
            new_runs.push(n);
        }
        for _ in 4..16 {
            old_runs.push(vec![cell("noisy", 200)]);
            new_runs.push(vec![cell("noisy", 240)]);
        }
        let (order, cells) = collect_compare_cells(&old_runs, &new_runs);
        assert_eq!(order, vec!["quiet".to_owned(), "noisy".to_owned()]);
        assert_eq!(cells["quiet"].wall.len(), 4);
        assert_eq!(cells["noisy"].wall.len(), 16);
    }

    #[test]
    fn pair_retries_skip_second_side_when_first_side_is_busy() {
        let mut trace = Vec::new();
        let mut retried = Vec::new();
        let mut old_n = 0usize;
        let mut new_n = 0usize;
        // Even pair (old first): attempt 0 has old busy -> skip new; attempt 1 is quiet.
        let (old, new, unrel) = run_pair_with_retries(
            true,
            REGRESS_REPEATS,
            |is_old| {
                if is_old {
                    old_n += 1;
                    trace.push(format!("old#{old_n}"));
                    let busy = (old_n == 1).then(|| "busy old".to_owned());
                    (old_n, busy, Some(format!("o{old_n}")))
                } else {
                    new_n += 1;
                    trace.push(format!("new#{new_n}"));
                    (new_n, None, Some(format!("n{new_n}")))
                }
            },
            |o, n, reasons| retried.push((o.cloned(), n.cloned(), reasons.to_vec())),
        );
        assert_eq!(trace, vec!["old#1", "old#2", "new#1"]);
        assert_eq!((old, new), (2, 1));
        assert!(unrel.is_empty());
        assert_eq!(
            retried,
            vec![(Some("o1".to_owned()), None, vec!["busy old".to_owned()])]
        );

        // Odd pair (new first): exhaust all REGRESS_REPEATS retries; final attempt runs both sides.
        let mut trace2 = Vec::new();
        let mut retried2 = Vec::new();
        let (old2, new2, unrel2) = run_pair_with_retries(
            false,
            2,
            |is_old| {
                if is_old {
                    trace2.push("old");
                    (10usize, None, Some("o"))
                } else {
                    trace2.push("new");
                    (20usize, Some("busy new".to_owned()), Some("n"))
                }
            },
            |o, n, reasons| retried2.push((o.copied(), n.copied(), reasons.len())),
        );
        assert_eq!(trace2, vec!["new", "new", "new", "old"]);
        assert_eq!((old2, new2), (10, 20));
        assert_eq!(unrel2, vec!["busy new".to_owned()]);
        assert_eq!(retried2, vec![(None, Some("n"), 1), (None, Some("n"), 1)]);
    }
}
