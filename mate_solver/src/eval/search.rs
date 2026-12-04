use crate::{
    features::FeatureRole,
    move_ordering::{order_eval_moves_with_role, MoveOrderingOptions},
    position_wrapper::{Key, PositionWrapper},
    tt::{DfPnTable, EvalTable, NnueTable},
    SearchConfig,
};
use shogi_core::{Hand, Move, PartialPosition, Piece, ToUsi};
use std::collections::BTreeSet;

use super::Value;

const LOG_THRESHOLD: usize = 3;

#[derive(Clone, Default)]
pub struct SearchCtx {
    seq: Vec<Move>,
    config: SearchConfig,
}

impl SearchCtx {
    pub fn with_config(config: SearchConfig) -> Self {
        Self {
            seq: vec![],
            config,
        }
    }

    pub fn config(&self) -> SearchConfig {
        self.config
    }

    fn check_limits(&self, positions_inspected: u64) -> bool {
        self.config.limit_reached(positions_inspected)
    }
}

#[derive(Clone, Copy, Debug, Default)]
/// Search counters and terminal status. Search limits belong to `SearchConfig`.
pub struct SearchStats {
    pub positions_inspected: u64,
    pub limit_reached: bool,
}

impl SearchCtx {
    pub fn push(&mut self, mv: Move) {
        self.seq.push(mv);
    }
    pub fn pop(&mut self) {
        self.seq.pop();
    }
}

impl core::fmt::Debug for SearchCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[")?;
        for &mv in &self.seq {
            write!(f, " {}", mv.to_usi_owned())?;
        }
        write!(f, "]")
    }
}

fn one_less(x: Value) -> Value {
    if x.plies() >= 1 {
        x.plies_added_unchecked(-1)
    } else {
        Value::ZERO
    }
}

// alpha-beta 法で探索する。
pub fn search(
    position: &PartialPosition,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    verbose: bool,
) -> Value {
    search_with_options(
        position,
        df_pn,
        evals,
        verbose,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

pub fn search_with_options(
    position: &PartialPosition,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    verbose: bool,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> Value {
    search_with_options_and_stats(
        position,
        df_pn,
        evals,
        verbose,
        &mut SearchStats::default(),
        &mut crate::df_pn::search::SearchStats::default(),
        move_ordering,
        nnue,
    )
}

pub fn search_with_stats(
    position: &PartialPosition,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
) -> Value {
    search_with_options_and_stats(
        position,
        df_pn,
        evals,
        verbose,
        stats,
        df_pn_stats,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn search_with_options_and_stats(
    position: &PartialPosition,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> Value {
    alpha_beta_me_with_options_and_stats(
        &PositionWrapper::new(position.clone()),
        df_pn,
        evals,
        Value::ZERO,
        Value::new(40, 0, 0),
        &mut BTreeSet::new(),
        &mut Default::default(),
        verbose,
        stats,
        df_pn_stats,
        move_ordering,
        nnue,
    )
    .0
}

// alpha-beta 法で攻め方の手を探索する。
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_me(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
) -> (Value, Option<Move>) {
    alpha_beta_me_with_options(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_me_with_options(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (Value, Option<Move>) {
    alpha_beta_me_with_options_and_stats(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        &mut SearchStats::default(),
        &mut crate::df_pn::search::SearchStats::default(),
        move_ordering,
        nnue,
    )
}

// Searches attacker moves with stats collection.
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_me_with_stats(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
) -> (Value, Option<Move>) {
    alpha_beta_me_with_options_and_stats(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        stats,
        df_pn_stats,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

// Searches attacker moves with stats collection.
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_me_with_options_and_stats(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    mut beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (Value, Option<Move>) {
    if ctx.check_limits(
        stats
            .positions_inspected
            .saturating_add(df_pn_stats.positions_inspected),
    ) {
        stats.limit_reached = true;
        return (Value::INF, None);
    }
    stats.positions_inspected += 1;
    if beta.plies() == 0 {
        // 0 手で詰ますことはできない。攻め方にとって最悪の評価値を返す。
        return (Value::INF, None);
    }
    if let Some((pn, dn)) = df_pn.fetch(position.zobrist_hash()) {
        if (pn, dn) == (u32::MAX, 0) {
            // もう詰まないことが分かっている。攻め方にとって最悪の評価値を返す。
            return (Value::INF, None);
        }
    }
    // df_pn で簡単に不詰が読み切れるのであればそうする
    if beta.plies() >= 3 {
        let mate_result = crate::df_pn::search::mid_with_options_and_stats(
            df_pn,
            position,
            (10, 10),
            crate::df_pn::search::NodeKind::Or,
            false,
            &mut crate::df_pn::search::SearchCtx::with_config(
                ctx.config().remaining_positions(stats.positions_inspected),
            ),
            verbose,
            df_pn_stats,
            move_ordering,
            nnue,
        );
        if df_pn_stats.limit_reached {
            return (Value::INF, None);
        }
        if mate_result == (u32::MAX, 0) {
            // 不詰を読み切れたので攻め方にとって最悪の評価値を返す。
            return (Value::INF, None);
        }
    }
    if verbose && ctx.seq.len() <= LOG_THRESHOLD {
        eprintln!(
            "start: {:?} {:016x} {:?} {:?}",
            ctx,
            position.zobrist_hash(),
            alpha,
            beta,
        );
    }
    if let Some((memo_value, memo_move)) = evals.fetch(position.zobrist_hash()) {
        return (core::cmp::min(memo_value, beta), memo_move);
    }

    let mut all = position.all_checks();
    if all.is_empty() {
        evals.insert(position.zobrist_hash(), (Value::INF, None));
        return (Value::INF, None);
    }

    if seen.contains(&position.zobrist_hash()) {
        return (Value::INF, None);
    }
    seen.insert(position.zobrist_hash());

    order_eval_moves_with_role(
        &mut all,
        position,
        df_pn,
        FeatureRole::Attacker,
        move_ordering,
        nnue,
    );

    let mut best = None;
    for mv in all {
        if ctx.check_limits(
            stats
                .positions_inspected
                .saturating_add(df_pn_stats.positions_inspected),
        ) {
            stats.limit_reached = true;
            return (Value::INF, None);
        }
        let new_alpha = one_less(alpha);
        let new_beta = one_less(beta);
        let mut next = position.clone();
        next.make_move(mv);
        ctx.push(mv);
        let eval = alpha_beta_you_with_options_and_stats(
            &next,
            df_pn,
            evals,
            new_alpha,
            new_beta,
            seen,
            ctx,
            verbose,
            stats,
            df_pn_stats,
            move_ordering,
            nnue,
        )
        .0;
        ctx.pop();
        if stats.limit_reached || df_pn_stats.limit_reached {
            return (Value::INF, None);
        }
        let eval = eval.plies_added_unchecked(1);
        if eval < beta {
            best = Some(mv);
            beta = eval
        }
        if alpha >= beta {
            seen.remove(&position.zobrist_hash());
            return (beta, best);
        }
    }
    if best.is_none() {
        evals.insert(position.zobrist_hash(), (Value::INF, best));
        seen.remove(&position.zobrist_hash());
        return (Value::INF, None);
    }
    evals.insert(position.zobrist_hash(), (beta, best));
    seen.remove(&position.zobrist_hash());
    if verbose && ctx.seq.len() <= LOG_THRESHOLD {
        eprintln!(
            "end  : {:?} {:016x} {:?} {}",
            ctx,
            position.zobrist_hash(),
            beta,
            best.map(|mv| mv.to_usi_owned())
                .unwrap_or_else(|| "none".to_owned()),
        );
    }
    (beta, best)
}

// alpha-beta 法で玉方の手を探索する。
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_you(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
) -> (Value, Option<Move>) {
    alpha_beta_you_with_options(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_you_with_options(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (Value, Option<Move>) {
    alpha_beta_you_with_options_and_stats(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        &mut SearchStats::default(),
        &mut crate::df_pn::search::SearchStats::default(),
        move_ordering,
        nnue,
    )
}

// Searches defender moves with stats collection.
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_you_with_stats(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
) -> (Value, Option<Move>) {
    alpha_beta_you_with_options_and_stats(
        position,
        df_pn,
        evals,
        alpha,
        beta,
        seen,
        ctx,
        verbose,
        stats,
        df_pn_stats,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

// Searches defender moves with stats collection.
#[allow(clippy::too_many_arguments)]
pub fn alpha_beta_you_with_options_and_stats(
    position: &PositionWrapper,
    df_pn: &mut DfPnTable,
    evals: &mut EvalTable,
    mut alpha: Value,
    beta: Value,
    seen: &mut BTreeSet<Key>,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
    df_pn_stats: &mut crate::df_pn::search::SearchStats,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (Value, Option<Move>) {
    if ctx.check_limits(
        stats
            .positions_inspected
            .saturating_add(df_pn_stats.positions_inspected),
    ) {
        stats.limit_reached = true;
        return (Value::INF, None);
    }
    stats.positions_inspected += 1;
    if let Some((dn, pn)) = df_pn.fetch(position.zobrist_hash()) {
        if (pn, dn) == (u32::MAX, 0) {
            // もう詰まないことが分かっている。攻め方にとって最悪の評価値を返す。
            return (Value::INF, None);
        }
    }
    if verbose && ctx.seq.len() <= LOG_THRESHOLD {
        eprintln!(
            "start: {:?} {:016x} {:?} {:?}",
            ctx,
            position.zobrist_hash(),
            alpha,
            beta,
        );
    }
    if alpha >= beta {
        return (alpha, None);
    }
    if let Some((memo_value, memo_move)) = evals.fetch(position.zobrist_hash()) {
        return (core::cmp::max(memo_value, alpha), memo_move);
    }
    let mut all = position.all_evasions();
    if all.is_empty() {
        let mut pieces = 0;
        for piece_kind in Hand::all_hand_pieces() {
            let inner = position.inner();
            pieces += inner
                .hand(Piece::new(piece_kind, inner.side_to_move().flip()))
                .unwrap();
        }
        let value = Value::new(0, pieces as u32, 0);
        evals.insert(position.zobrist_hash(), (value, None));
        if ctx.seq.len() <= LOG_THRESHOLD {
            eprintln!(
                "mate : {:?} {:016x} {:?}",
                ctx,
                position.zobrist_hash(),
                value,
            );
        }
        return (value, None);
    }

    if seen.contains(&position.zobrist_hash()) {
        return (Value::INF, None);
    }
    seen.insert(position.zobrist_hash());

    order_eval_moves_with_role(
        &mut all,
        position,
        df_pn,
        FeatureRole::Defender,
        move_ordering,
        nnue,
    );

    let mut best = None;
    for &mv in &all {
        if ctx.check_limits(
            stats
                .positions_inspected
                .saturating_add(df_pn_stats.positions_inspected),
        ) {
            stats.limit_reached = true;
            return (Value::INF, None);
        }
        let new_alpha = one_less(alpha);
        let new_beta = one_less(beta);

        let mut next = position.clone();
        next.make_move(mv);
        ctx.push(mv);
        let eval = alpha_beta_me_with_options_and_stats(
            &next,
            df_pn,
            evals,
            new_alpha,
            new_beta,
            seen,
            ctx,
            verbose,
            stats,
            df_pn_stats,
            move_ordering,
            nnue,
        )
        .0;
        ctx.pop();
        if stats.limit_reached || df_pn_stats.limit_reached {
            return (Value::INF, None);
        }
        let eval = eval.plies_added_unchecked(1);
        if eval > alpha {
            best = Some(mv);
            alpha = eval;
        }
        if alpha >= beta {
            seen.remove(&position.zobrist_hash());
            return (alpha, best);
        }
    }
    evals.insert(position.zobrist_hash(), (alpha, best));
    seen.remove(&position.zobrist_hash());
    if verbose && ctx.seq.len() <= LOG_THRESHOLD {
        eprintln!(
            "end  : {:?} {:016x} {:?} {}",
            ctx,
            position.zobrist_hash(),
            alpha,
            best.map(|mv| mv.to_usi_owned())
                .unwrap_or_else(|| "none".to_owned()),
        );
    }
    (alpha, best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shogi_core::{Square, ToUsi};

    #[test]
    fn position_limit_covers_eval_and_nested_df_pn_positions() {
        use shogi_usi_parser::FromUsi;

        let position = PositionWrapper::new(
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap(),
        );
        let mut df_pn = DfPnTable::new(1 << 12);
        let mut evals = EvalTable::new(1 << 12);
        let mut eval_stats = SearchStats::default();
        let mut df_pn_stats = crate::df_pn::search::SearchStats::default();

        alpha_beta_me_with_options_and_stats(
            &position,
            &mut df_pn,
            &mut evals,
            Value::ZERO,
            Value::new(6, 0, 0),
            &mut BTreeSet::new(),
            &mut SearchCtx::with_config(crate::SearchConfig::with_max_positions(1)),
            false,
            &mut eval_stats,
            &mut df_pn_stats,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert!(eval_stats.limit_reached || df_pn_stats.limit_reached);
        assert!(eval_stats.positions_inspected + df_pn_stats.positions_inspected <= 1);
    }

    fn find_mate_sequence(
        df_pn: &mut DfPnTable,
        evals: &mut EvalTable,
        position: &PartialPosition,
        opt: Value,
    ) -> Vec<Move> {
        let mut turn = 0;
        let mut beta = opt.plies_added_unchecked(1);
        let mut position = PositionWrapper::new(position.clone());
        let mut result = Vec::new();
        let mut ctx = SearchCtx::default();
        loop {
            let (_value, mv) = if turn % 2 == 0 {
                alpha_beta_me(
                    &position,
                    df_pn,
                    evals,
                    Value::ZERO,
                    beta,
                    &mut BTreeSet::new(),
                    &mut ctx,
                    false,
                )
            } else {
                alpha_beta_you(
                    &position,
                    df_pn,
                    evals,
                    Value::ZERO,
                    beta,
                    &mut BTreeSet::new(),
                    &mut ctx,
                    false,
                )
            };
            if let Some(mv) = mv {
                result.push(mv);
                position.make_move(mv);
            } else {
                return result;
            }
            turn += 1;
            beta = beta.plies_added_unchecked(-1);
        }
    }

    #[test]
    fn solve_mate_problem_works_0() {
        use shogi_usi_parser::FromUsi;

        // From https://github.com/koba-e964/shogi-mate-problems/blob/d58d61336dd82096856bc3ac0ba372e5cd722bc8/2022-05-18/mate5.psn#L3
        let mut position =
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap();

        let mut df_pn = DfPnTable::new(1 << 15);
        let mut eval = EvalTable::new(1 << 20);

        let _mate_result =
            crate::df_pn::search::df_pn(&mut df_pn, &PositionWrapper::new(position.clone()), false);

        let result = search(&position, &mut df_pn, &mut eval, false);
        eprintln!("result = {:?}", result);
        let sequence = find_mate_sequence(&mut df_pn, &mut eval, &position, result);
        for &mv in &sequence {
            eprintln!("{}", mv.to_usi_owned());
            position.make_move(mv).unwrap();
        }
        assert_eq!(sequence.len(), 5);
    }

    #[test]
    fn solve_mate_problem_works_1() {
        use shogi_usi_parser::FromUsi;

        // From https://github.com/koba-e964/shogi-mate-problems/blob/d58d61336dd82096856bc3ac0ba372e5cd722bc8/2022-05-18/mate9.psn#L3
        let mut position =
            PartialPosition::from_usi("sfen 5kgnl/9/4+B1pp1/8p/9/9/9/9/9 b 2S2rb3g2s3n3l15p 1")
                .unwrap();

        let moves = [
            Move::Drop {
                piece: Piece::B_S,
                to: Square::SQ_5B,
            }, // 52銀
            Move::Normal {
                from: Square::SQ_4A,
                to: Square::SQ_3B,
                promote: false,
            }, // 32玉
        ];

        let mut df_pn = DfPnTable::new(1 << 15);
        let mut evals = EvalTable::new(1 << 15);

        let _mate_result =
            crate::df_pn::search::df_pn(&mut df_pn, &PositionWrapper::new(position.clone()), false);

        let result = search(&position, &mut df_pn, &mut evals, false);
        eprintln!("result = {:?}", result);
        let sequence = find_mate_sequence(&mut df_pn, &mut evals, &position, result);
        {
            let mut tmp = position.clone();
            for &mv in &sequence {
                eprintln!("{}", mv.to_usi_owned());
                tmp.make_move(mv).unwrap();
            }
        }
        assert_eq!(sequence.len(), 9);

        for &mv in &moves {
            position.make_move(mv).unwrap();
        }
        let result = search(&position, &mut df_pn, &mut evals, false);
        assert_eq!(result.plies(), 7);
    }

    #[test]
    fn solve_mate_problem_works_3() {
        use shogi_usi_parser::FromUsi;

        let mut position = PartialPosition::from_usi("sfen 7kl/9/6G1p/9/9/9/9/9/9 b S 1").unwrap();

        let mut df_pn = DfPnTable::new(1 << 15);
        let mut eval = EvalTable::new(1 << 15);

        let _mate_result =
            crate::df_pn::search::df_pn(&mut df_pn, &PositionWrapper::new(position.clone()), false);

        let result = search(&position, &mut df_pn, &mut eval, false);
        eprintln!("result = {:?}", result);
        let sequence = find_mate_sequence(&mut df_pn, &mut eval, &position, result);
        let expected = [
            "S*3b", // 32銀
            "2a1b", // 12玉
            "3c2c", // 23金
        ];
        for (index, &mv) in sequence.iter().enumerate() {
            assert_eq!(mv.to_usi_owned(), expected[index]);
            position.make_move(mv).unwrap();
        }
        assert_eq!(sequence.len(), 3);
    }
}
