use super::{median, parse_position_record, parse_result_record};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, hash_map::RandomState},
    env, fs,
    hash::BuildHasher,
    path::Path,
    process::Command,
};

const MODEL: &str = "nnue_training/models/nnue-trained.nnue";
const HEADER: &str = "| Ordering | Search | Base ms | Current ms | Median saved | SD (pp) | 95% CI | Faster |\n|---|---|---:|---:|---:|---:|---:|---:|";
type Times = BTreeMap<String, [f64; 2]>;

pub(super) fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [base, output, rest @ ..] = args else {
        return Err("expected base executable, output directory and input files".into());
    };
    let mut pairs = 30;
    let mut base_model = MODEL;
    let mut inputs = Vec::new();
    let mut ids = BTreeSet::new();
    for arg in rest {
        if let Some(n) = arg.strip_prefix("--pairs=") {
            pairs = n.parse::<usize>()?;
        } else if let Some(path) = arg.strip_prefix("--base-model=") {
            base_model = path;
        } else {
            inputs.push(arg);
            for (i, line) in fs::read_to_string(arg)?.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let record = parse_position_record(arg, i as u64 + 1, line, true)?;
                if !ids.insert(record.id.clone()) {
                    return Err(format!("duplicate input ID {}", record.id).into());
                }
            }
        }
    }
    if pairs == 0 || ids.is_empty() {
        return Err("at least one pair and one position are required".into());
    }

    let output = Path::new(output);
    fs::create_dir_all(output)?;
    let executables = [Path::new(base).canonicalize()?, env::current_exe()?];
    let mut details = String::new();
    println!(
        "Each ordering uses {pairs} paired runs over {} records. Times are medians. Positive savings favor Current.\n",
        ids.len()
    );
    println!("{HEADER}");
    for (mode, label) in [("current", "Default"), ("nnue-model", "NNUE")] {
        let mut totals = [vec![], vec![], vec![]];
        let mut positions = BTreeMap::<String, Vec<[f64; 2]>>::new();
        let order = first_runners(pairs);
        fs::write(
            output.join(format!("{mode}-first.json")),
            serde_json::to_vec(&order)?,
        )?;
        for (round, first) in order.into_iter().enumerate() {
            let mut runs = [Times::new(), Times::new()];
            for side in [first, 1 - first] {
                let revision = ["base", "current"][side];
                let mut cmd = Command::new(&executables[side]);
                cmd.args(["run", "--strict", "--max-positions=20000"])
                    .arg(format!("--revision={revision}"))
                    .arg(format!("--move-ordering={mode}"));
                if mode == "nnue-model" {
                    cmd.arg(format!("--nnue-model={}", [base_model, MODEL][side]));
                }
                let sample = cmd.args(&inputs).output()?;
                let path = output.join(format!("{mode}-{round}-{revision}.jsonl"));
                fs::write(&path, &sample.stdout)?;
                if !sample.status.success() {
                    return Err(format!(
                        "{} failed: {}",
                        path.display(),
                        String::from_utf8_lossy(&sample.stderr)
                    )
                    .into());
                }
                runs[side] = parse_times(std::str::from_utf8(&sample.stdout)?, &ids)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            }
            let mut sum = [[0.0; 2]; 2];
            for id in &ids {
                let times = runs.each_ref().map(|run| run[id]);
                for (total, pair) in sum.iter_mut().zip(times) {
                    total[0] += pair[0];
                    total[1] += pair[1];
                }
                positions
                    .entry(id.clone())
                    .or_default()
                    .push(times.map(|[a, b]| a + b));
            }
            totals[0].push(sum.map(|x| x[0]));
            totals[1].push(sum.map(|x| x[1]));
            totals[2].push(sum.map(|[a, b]| a + b));
        }
        for (phase, samples) in ["DF-PN", "Eval", "Total"].into_iter().zip(totals) {
            println!("{}", row(label, phase, &samples));
        }
        for (id, samples) in positions {
            let id = id.replace(['|', '\n', '\r', '`', '<', '>', '@'], "_");
            details.push_str(&row(label, &format!("`{id}`"), &samples));
            details.push('\n');
        }
    }
    let detail_header = HEADER.replace("Search", "Position ID");
    println!(
        "\n<details><summary>DF-PN + Eval by position</summary>\n\n{detail_header}\n{details}\n</details>"
    );
    println!(
        "\nSD is the sample standard deviation of paired savings in percentage points. A median interval containing zero leaves the direction unclear. Intervals are per row, without adjustment for multiple comparisons."
    );
    Ok(())
}

fn parse_times(text: &str, ids: &BTreeSet<String>) -> Result<Times, String> {
    let mut times = Times::new();
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        if v["type"] == "metadata" {
            continue;
        }
        if v["type"] != "result" {
            return Err(format!("unexpected output: {line}"));
        }
        let r = parse_result_record(&v)?;
        let index = match r.evaluator.as_str() {
            "df_pn" => 0,
            "eval" => 1,
            _ => return Err(format!("unknown evaluator {}", r.evaluator)),
        };
        if !ids.contains(&r.id)
            || r.correct != Some(true)
            || r.elapsed_ms < 0.0
            || v["limit_reached"] == true
        {
            return Err(format!(
                "unexpected or incorrect result for {} {}",
                r.id, r.evaluator
            ));
        }
        let entry = times.entry(r.id.clone()).or_insert([f64::NAN; 2]);
        if entry[index].is_finite() {
            return Err(format!("duplicate {} {}", r.id, r.evaluator));
        }
        entry[index] = r.elapsed_ms;
    }
    for id in ids {
        if !times
            .get(id)
            .is_some_and(|t| t.iter().all(|x| x.is_finite()))
        {
            return Err(format!("incomplete result for {id}"));
        }
    }
    Ok(times)
}

fn first_runners(pairs: usize) -> Vec<usize> {
    let key = RandomState::new();
    let mut ids: Vec<_> = (0..pairs).collect();
    ids.sort_unstable_by_key(|&id| key.hash_one(id));
    let offset = key.hash_one(pairs) as usize % 2;
    ids.into_iter().map(|i| (i + offset) % 2).collect()
}

// Invert the two-sided sign test for a median. Each excluded binomial tail
// has probability at most 0.025. Logs avoid underflow for large samples.
fn interval(sorted: &[f64]) -> Option<(f64, f64)> {
    let n = sorted.len();
    let mut log_mass = -(n as f64) * std::f64::consts::LN_2;
    let mut tail = 0.0;
    let mut bounds = None;
    for k in 0..n / 2 {
        tail += log_mass.exp();
        if tail > 0.025 {
            break;
        }
        bounds = Some((sorted[k], sorted[n - 1 - k]));
        log_mass += ((n - k) as f64 / (k + 1) as f64).ln();
    }
    bounds
}

fn row(mode: &str, phase: &str, samples: &[[f64; 2]]) -> String {
    let [base, current] = [0, 1].map(|i| {
        let mut ms: Vec<_> = samples.iter().map(|s| s[i]).collect();
        ms.sort_by(f64::total_cmp);
        median(&ms)
    });
    let n = samples.len();
    let wins = samples.iter().filter(|[a, b]| b < a).count();
    let mut savings: Vec<_> = samples.iter().map(|[a, b]| 100.0 * (1.0 - b / a)).collect();
    let stats = if savings.iter().all(|x| x.is_finite()) {
        savings.sort_by(f64::total_cmp);
        let mean = savings.iter().sum::<f64>() / n as f64;
        let sd = if n > 1 {
            let variance = savings.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
            format!("{:.2}", variance.sqrt())
        } else {
            "—".into()
        };
        let ci = interval(&savings)
            .map_or_else(|| "—".into(), |(lo, hi)| format!("[{lo:+.2}%, {hi:+.2}%]"));
        format!("{:+.2}% | {sd} | {ci}", median(&savings))
    } else {
        "— | — | —".into()
    };
    format!("| {mode} | {phase} | {base:.4} | {current:.4} | {stats} | {wins}/{n} |")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_order() {
        for n in [1, 2, 7, 30] {
            let order = first_runners(n);
            let starts = [0, 1].map(|s| order.iter().filter(|&&i| i == s).count());
            assert_eq!(starts.iter().sum::<usize>(), n);
            assert!(starts[0].abs_diff(starts[1]) <= 1);
        }
    }

    #[test]
    fn paired_savings_and_sample_sd() {
        let line = row("NNUE", "Eval", &[[1.0, 0.5], [10.0, 10.0]]);
        assert!(line.contains("+25.00% | 35.36 | — | 1/2"));
        assert!(row("Default", "Eval", &[[0.0, 1.0]]).contains("— | — | —"));
        let ranks: Vec<_> = (1..=30).map(f64::from).collect();
        assert_eq!(interval(&ranks), Some((10.0, 21.0)));
        assert_eq!(interval(&ranks[..5]), None);
    }

    #[test]
    fn require_one_correct_result_per_id_and_phase() {
        let ids = BTreeSet::from(["x".to_string()]);
        let df = r#"{"type":"result","id":"x","evaluator":"df_pn","correct":true,"elapsed_ms":1,"positions_inspected":1}"#;
        let eval = df.replace("df_pn", "eval");
        let valid = format!("{df}\n{eval}");
        assert_eq!(parse_times(&valid, &ids).unwrap()["x"], [1.0, 1.0]);
        for bad in [
            df.to_string(),
            format!("{valid}\n{df}"),
            valid.replace("true", "false"),
            valid.replace("true", "null"),
            valid.replace("\"x\"", "\"y\""),
        ] {
            assert!(parse_times(&bad, &ids).is_err());
        }
    }
}
