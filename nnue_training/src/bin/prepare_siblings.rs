//! Produce explicitly grouped siblings; unresolved children never become negatives.
use mate_solver::{
    SearchConfig,
    df_pn::search,
    features::{FeatureRole, position_features},
    move_ordering::MoveOrderingOptions,
    position_wrapper::PositionWrapper,
    tt::{DfPnTable, NnueTable},
};
use serde_json::json;
use shogi_core::{PartialPosition, ToUsi};
use shogi_usi_parser::FromUsi;
use std::{
    env, fs,
    io::{BufRead, BufReader, BufWriter, Write},
    process,
};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        process::exit(1);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(3..=4).contains(&args.len()) || args.get(3).is_some_and(|s| s != "--expand-one-ply") {
        return Err("usage: prepare_siblings INPUT.jsonl OUTPUT.jsonl MAX_PARENTS [--expand-one-ply] (new output; at most 16 children/parent, 2000 search positions/child)".into());
    }
    let limit: usize = args[2].parse()?;
    if limit == 0 {
        return Err("MAX_PARENTS must be positive".into());
    }
    let input = BufReader::new(fs::File::open(&args[0])?);
    let mut output = BufWriter::new(
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&args[1])?,
    );
    let mut table = DfPnTable::new(1 << 16);
    let mut seen = std::collections::BTreeSet::new();
    let mut count = 0;
    let mut mixed = 0;
    let start = std::time::Instant::now();
    let mut pending = std::collections::VecDeque::new();
    for (index, line) in input.lines().enumerate() {
        let row: serde_json::Value = serde_json::from_str(&line?)?;
        pending.push_back((index, row, args.len() == 4));
    }
    let mut next_index = pending.len();
    while let Some((line_number, row, expand)) = pending.pop_front() {
        let sfen = row["sfen"].as_str().ok_or("missing sfen")?;
        let role = match row["role"].as_str() {
            Some("attacker") => FeatureRole::Attacker,
            Some("defender") => FeatureRole::Defender,
            _ => return Err("invalid role".into()),
        };
        let position = PositionWrapper::new(
            PartialPosition::from_usi(&format!("sfen {sfen}"))
                .map_err(|e| format!("SFEN line {}: {e:?}", line_number + 1))?,
        );
        if role == FeatureRole::Defender && !position.is_in_check() {
            return Err(format!(
                "defender parent is not in check at line {}; regenerate with the correct root role",
                line_number + 1
            )
            .into());
        }
        let parent_features: Vec<_> = position_features(&position, role)
            .iter()
            .map(|f| f.0)
            .collect();
        if !seen.insert(parent_features.clone()) {
            continue;
        }
        let mut moves = if role == FeatureRole::Attacker {
            position.all_checks()
        } else {
            position.all_evasions()
        };
        if moves.len() < 2 {
            continue;
        }
        moves.sort_by_key(|m| m.to_usi_owned());
        // Deterministic sampling across the move list, not a prefix of USI order.
        let total_moves = moves.len();
        let selected: Vec<_> = (0..total_moves.min(16))
            .map(|i| moves[i * total_moves / total_moves.min(16)])
            .collect();
        let child_role = if role == FeatureRole::Attacker {
            FeatureRole::Defender
        } else {
            FeatureRole::Attacker
        };
        let mut children = Vec::new();
        for mv in selected {
            let mut child = position.clone();
            child.make_move(mv);
            table.clear();
            let mut stats = search::SearchStats::default();
            let kind = if child_role == FeatureRole::Attacker {
                search::NodeKind::Or
            } else {
                search::NodeKind::And
            };
            let result = search::mid_with_options_and_stats(
                &mut table,
                &child,
                (10, 10),
                kind,
                true,
                &mut search::SearchCtx::with_config(SearchConfig::with_max_positions(2000)),
                false,
                &mut stats,
                &MoveOrderingOptions::default(),
                &mut NnueTable::default(),
            );
            let label = resolved_label(child_role, result, stats.limit_reached);
            let features: Vec<_> = position_features(&child, child_role)
                .iter()
                .map(|f| f.0)
                .collect();
            children.push(json!({"id":format!("siblings-{line_number}-{}",mv.to_usi_owned()),"source_id":row["source_id"],"parent_id":format!("parent-{line_number}"),"sfen":child.inner().to_sfen_owned(),"role":if child_role == FeatureRole::Attacker {"attacker"} else {"defender"},"label":label,"search_positions":stats.positions_inspected,"features":features,"move":mv.to_usi_owned(),"transform":"siblings","ply_offset":row["ply_offset"].as_u64().unwrap_or(0)+1}));
        }
        // Include one level of child parents, including unresolved children.
        // This provides both roles without requiring a child to be easy to solve.
        if expand {
            for child in children.iter().rev() {
                pending.push_front((next_index, child.clone(), false));
                next_index += 1;
            }
        }
        if children.iter().any(|c| c["label"] == 0) && children.iter().any(|c| c["label"] == 1) {
            mixed += 1;
        }
        writeln!(
            output,
            "{}",
            json!({"id":format!("parent-{line_number}"),"source_id":row["source_id"],"sfen":sfen,"role":row["role"],"features":parent_features,"total_moves":total_moves,"children":children})
        )?;
        count += 1;
        if count % 100 == 0 {
            eprintln!(
                "parents={count} mixed={mixed} elapsed_s={:.1}",
                start.elapsed().as_secs_f64()
            );
            output.flush()?;
        }
        if count >= limit {
            break;
        }
    }
    output.flush()?;
    eprintln!(
        "parents={count} mixed={mixed} elapsed_s={:.1}",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
fn resolved_label(role: FeatureRole, result: (u32, u32), limit: bool) -> Option<u8> {
    if limit || (result.0 != 0 && result.1 != 0) {
        None
    } else {
        Some(u8::from(if role == FeatureRole::Attacker {
            result.0 == 0
        } else {
            result.1 == 0
        }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_is_not_negative_and_roles_invert_proof_numbers() {
        for role in [FeatureRole::Attacker, FeatureRole::Defender] {
            assert_eq!(resolved_label(role, (10, 20), false), None);
            assert_eq!(resolved_label(role, (0, 20), true), None);
        }
        assert_eq!(
            resolved_label(FeatureRole::Attacker, (0, 20), false),
            Some(1)
        );
        assert_eq!(
            resolved_label(FeatureRole::Defender, (0, 20), false),
            Some(0)
        );
        assert_eq!(
            resolved_label(FeatureRole::Defender, (20, 0), false),
            Some(1)
        );
    }
}
