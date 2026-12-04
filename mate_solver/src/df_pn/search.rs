// 長井, 今井: df-pnアルゴリズムの詰将棋を解くプログラムへの応用.

use crate::{
    features::FeatureRole,
    move_ordering::{order_df_pn_moves, MoveOrderingOptions},
    position_wrapper::{Key, PositionWrapper},
    tt::{DfPnTable, NnueTable},
    SearchConfig,
};
use shogi_core::{Move, Square};

#[derive(Clone, Copy)]
pub enum NodeKind {
    /// 攻め方
    Or,
    /// 玉方
    And,
}

impl NodeKind {
    pub fn flip(self) -> Self {
        match self {
            NodeKind::Or => NodeKind::And,
            NodeKind::And => NodeKind::Or,
        }
    }
}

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
        use shogi_core::ToUsi;

        write!(f, "[")?;
        for &mv in &self.seq {
            write!(f, " {}", mv.to_usi_owned())?;
        }
        write!(f, "]")
    }
}

// ルートでの反復深化
pub fn df_pn(dfpn_tbl: &mut DfPnTable, position: &PositionWrapper, verbose: bool) -> (u32, u32) {
    df_pn_with_options(
        dfpn_tbl,
        position,
        verbose,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

pub fn df_pn_with_options(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    verbose: bool,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (u32, u32) {
    df_pn_with_options_and_stats(
        dfpn_tbl,
        position,
        verbose,
        &mut SearchStats::default(),
        move_ordering,
        nnue,
    )
}

// Root iterative deepening with stats collection.
pub fn df_pn_with_stats(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    verbose: bool,
    stats: &mut SearchStats,
) -> (u32, u32) {
    df_pn_with_options_and_stats(
        dfpn_tbl,
        position,
        verbose,
        stats,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

pub fn df_pn_with_options_and_stats(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    verbose: bool,
    stats: &mut SearchStats,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (u32, u32) {
    df_pn_with_config_and_options_and_stats(
        dfpn_tbl,
        position,
        verbose,
        stats,
        move_ordering,
        SearchConfig::default(),
        nnue,
    )
}

pub fn df_pn_with_config_and_options_and_stats(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    verbose: bool,
    stats: &mut SearchStats,
    move_ordering: &MoveOrderingOptions,
    config: SearchConfig,
    nnue: &mut NnueTable,
) -> (u32, u32) {
    let (phi_now, delta_now) = mid_with_options_and_stats(
        dfpn_tbl,
        position,
        (u32::MAX - 1, u32::MAX - 1),
        NodeKind::Or,
        true,
        &mut SearchCtx::with_config(config),
        verbose,
        stats,
        move_ordering,
        nnue,
    );
    if stats.limit_reached {
        return (phi_now, delta_now);
    }
    // ループを見つけてしまった
    if phi_now != u32::MAX && delta_now != u32::MAX {
        eprintln!("! loop found: {} {}", phi_now, delta_now);
        dfpn_tbl.clear();
        return mid_with_options_and_stats(
            dfpn_tbl,
            position,
            (u32::MAX, u32::MAX),
            NodeKind::Or,
            false,
            &mut SearchCtx::with_config(config),
            verbose,
            stats,
            move_ordering,
            nnue,
        );
    }
    (phi_now, delta_now)
}

// ノードの展開
// (新しい phi(現在の局面), 新しい delta(現在の局面)) を返す。
pub fn mid(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    (phi_now, delta_now): (u32, u32),
    node_kind: NodeKind,
    allow_loop: bool,
    ctx: &mut SearchCtx,
    verbose: bool,
) -> (u32, u32) {
    mid_with_options_and_stats(
        dfpn_tbl,
        position,
        (phi_now, delta_now),
        node_kind,
        allow_loop,
        ctx,
        verbose,
        &mut SearchStats::default(),
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

// Expands a node and returns updated proof/disproof numbers.
#[allow(clippy::too_many_arguments)]
pub fn mid_with_stats(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    (phi_now, delta_now): (u32, u32),
    node_kind: NodeKind,
    allow_loop: bool,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
) -> (u32, u32) {
    mid_with_options_and_stats(
        dfpn_tbl,
        position,
        (phi_now, delta_now),
        node_kind,
        allow_loop,
        ctx,
        verbose,
        stats,
        &MoveOrderingOptions::default(),
        &mut NnueTable::default(),
    )
}

// Expands a node and returns updated proof/disproof numbers.
#[allow(clippy::too_many_arguments)]
pub fn mid_with_options_and_stats(
    dfpn_tbl: &mut DfPnTable,
    position: &PositionWrapper,
    (mut phi_now, mut delta_now): (u32, u32),
    node_kind: NodeKind,
    allow_loop: bool,
    ctx: &mut SearchCtx,
    verbose: bool,
    stats: &mut SearchStats,
    move_ordering: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) -> (u32, u32) {
    if ctx.check_limits(stats.positions_inspected) {
        stats.limit_reached = true;
        return (u32::MAX - 1, u32::MAX - 1);
    }
    stats.positions_inspected += 1;
    if ctx.check_limits(stats.positions_inspected) {
        stats.limit_reached = true;
        return (u32::MAX - 1, u32::MAX - 1);
    }
    if ctx.seq.len() >= 50 {
        panic!();
    }
    let (phi, delta) = look_up_hash(dfpn_tbl, position.zobrist_hash());
    if phi_now <= phi || delta_now <= delta {
        if verbose {
            eprintln!(
                "cut  : {:?} {} {} (hash = {} {})",
                ctx, phi_now, delta_now, phi, delta
            );
        }
        return (phi, delta);
    }
    if verbose && ctx.seq.len() <= 3 {
        eprintln!(
            "start: {:?} {:016x} {} {} (hash = {} {})",
            ctx,
            position.zobrist_hash(),
            phi_now,
            delta_now,
            phi,
            delta
        );
    }
    let mut moves = match node_kind {
        NodeKind::Or => position.all_checks(),
        NodeKind::And => position.all_evasions(),
    };
    if moves.is_empty() {
        put_in_hash(dfpn_tbl, position.zobrist_hash(), (u32::MAX, 0));
        return (u32::MAX, 0);
    }
    // Probe attacker entries with initial proof numbers before expanding children.
    if matches!(node_kind, NodeKind::Or) && (phi, delta) == (1, 1) {
        if let Some(mv) = crate::one_move_mate::one_move_mate_routine(position, &moves) {
            let mut child = position.clone();
            child.make_move(mv);
            put_in_hash(dfpn_tbl, child.zobrist_hash(), (u32::MAX, 0));
            put_in_hash(dfpn_tbl, position.zobrist_hash(), (0, u32::MAX));
            return (0, u32::MAX);
        }
    }
    let role = match node_kind {
        NodeKind::Or => FeatureRole::Attacker,
        NodeKind::And => FeatureRole::Defender,
    };
    order_df_pn_moves(&mut moves, position, role, move_ordering, nnue);
    let mut children = vec![];
    for mv in moves {
        let mut cp = position.clone();
        cp.make_move(mv);
        children.push((mv, cp.zobrist_hash()));
    }
    // 3. ハッシュによるサイクル回避
    if allow_loop {
        put_in_hash(dfpn_tbl, position.zobrist_hash(), (phi_now, delta_now));
    } else {
        // どちらの手番でも不詰とする。
        let value = match node_kind {
            NodeKind::Or => (u32::MAX, 0),
            NodeKind::And => (0, u32::MAX),
        };
        put_in_hash(dfpn_tbl, position.zobrist_hash(), value);
    }

    // 4. 多重反復深化
    loop {
        if ctx.check_limits(stats.positions_inspected) {
            stats.limit_reached = true;
            return (u32::MAX - 1, u32::MAX - 1);
        }
        let phi_sum = phi_sum(dfpn_tbl, &children);
        let delta_min = delta_min(dfpn_tbl, &children);

        // φ か δ がそのしきい値以上なら探索終了
        if phi_now <= delta_min || delta_now <= phi_sum {
            phi_now = delta_min;
            delta_now = phi_sum;
            put_in_hash(dfpn_tbl, position.zobrist_hash(), (phi_now, delta_now));
            if verbose && ctx.seq.len() <= 3 {
                eprintln!(
                    "end  : {:?} {:016x} hash = {} {}",
                    ctx,
                    position.zobrist_hash(),
                    phi_now,
                    delta_now
                );
            }
            return (phi_now, delta_now);
        }
        let ((mv, _n_c, phi_c, delta_c), delta_2) = select_child(dfpn_tbl, &children);

        let phi_n_c = if phi_c == u32::MAX - 1 {
            u32::MAX
        } else if delta_now >= u32::MAX - 1 {
            u32::MAX - 1
        } else {
            delta_now + phi_c - phi_sum
        };
        let delta_n_c = if delta_c == u32::MAX - 1 {
            u32::MAX
        } else {
            core::cmp::min(phi_now, delta_2.saturating_add(1))
        };
        let mut next = position.clone();
        next.make_move(mv);
        ctx.push(mv);
        mid_with_options_and_stats(
            dfpn_tbl,
            &next,
            (phi_n_c, delta_n_c),
            node_kind.flip(),
            allow_loop,
            ctx,
            verbose,
            stats,
            move_ordering,
            nnue,
        );
        ctx.pop();
        if stats.limit_reached {
            return (u32::MAX - 1, u32::MAX - 1);
        }
    }
}

// 子ノードの選択
// ((子ノードへ向かうための手, 子ノードのハッシュ, phi_c, delta_c), delta_2) を返す。
fn select_child(dfpn_tbl: &DfPnTable, children: &[(Move, Key)]) -> ((Move, Key, u32, u32), u32) {
    debug_assert!(!children.is_empty());
    let mut n_best = (
        Move::Normal {
            from: Square::SQ_1A,
            to: Square::SQ_1A,
            promote: false,
        },
        0,
    );
    let mut phi_c = u32::MAX;
    let mut delta_c = u32::MAX;
    let mut delta_2 = u32::MAX;
    for &(mv, hash) in children {
        let (phi, delta) = look_up_hash(dfpn_tbl, hash);
        if delta < delta_c {
            n_best = (mv, hash);
            delta_2 = delta_c;
            phi_c = phi;
            delta_c = delta;
        } else if delta < delta_2 {
            delta_2 = delta;
        }
        if phi == u32::MAX {
            return ((n_best.0, n_best.1, phi_c, delta_c), delta_2);
        }
    }
    ((n_best.0, n_best.1, phi_c, delta_c), delta_2)
}

// ハッシュを引く (本当は優越関係が使える)
fn look_up_hash(dfpn_tbl: &DfPnTable, position: Key) -> (u32, u32) {
    if let Some(x) = dfpn_tbl.fetch(position) {
        return x;
    }
    (1, 1)
}

// ハッシュに記録
fn put_in_hash(dfpn_tbl: &mut DfPnTable, position: Key, (phi, delta): (u32, u32)) {
    dfpn_tbl.insert(position, (phi, delta));
}

// n の子ノード の δ の最小を計算
fn delta_min(dfpn_tbl: &DfPnTable, children: &[(Move, Key)]) -> u32 {
    let mut mi = u32::MAX;
    for &child in children {
        let (_, delta) = look_up_hash(dfpn_tbl, child.1);
        mi = core::cmp::min(mi, delta);
    }
    mi
}

// nの子ノードのφの和を計算
fn phi_sum(dfpn_tbl: &DfPnTable, children: &[(Move, Key)]) -> u32 {
    let mut sum: u32 = 0;
    let mut infm1 = false;
    for &child in children {
        let (phi, _) = look_up_hash(dfpn_tbl, child.1);
        if phi == u32::MAX {
            return u32::MAX;
        }
        if phi == u32::MAX - 1 {
            infm1 = true;
        } else {
            sum = sum.saturating_add(phi);
        }
    }
    if infm1 {
        u32::MAX - 1
    } else {
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shogi_core::PartialPosition;
    use shogi_usi_parser::FromUsi;
    use std::time::{Duration, Instant};

    #[test]
    fn one_move_mate_is_proven_without_expanding_a_child() {
        let position = PartialPosition::from_usi("sfen 7lk/7p1/7G1/9/9/9/9/9/9 b G 1").unwrap();
        let wrapped = PositionWrapper::new(position);
        let mut table = DfPnTable::new(1 << 12);
        let mut stats = SearchStats::default();
        assert_eq!(
            df_pn_with_stats(&mut table, &wrapped, false, &mut stats),
            (0, u32::MAX)
        );
        assert_eq!(stats.positions_inspected, 1);
        assert_eq!(table.fetch(wrapped.zobrist_hash()), Some((0, u32::MAX)));
        let mv =
            crate::one_move_mate::one_move_mate_routine(&wrapped, &wrapped.all_checks()).unwrap();
        let mut child = wrapped.clone();
        child.make_move(mv);
        assert_eq!(table.fetch(child.zobrist_hash()), Some((u32::MAX, 0)));
        assert!(child.all_evasions().is_empty());
    }

    #[test]
    fn one_move_mate_respects_limits_and_preserves_solution_reconstruction() {
        let position = PartialPosition::from_usi("sfen 7lk/7p1/7G1/9/9/9/9/9/9 b G 1").unwrap();
        let wrapped = PositionWrapper::new(position.clone());
        let mut table = DfPnTable::new(1 << 12);
        let mut stats = SearchStats::default();
        let result = df_pn_with_config_and_options_and_stats(
            &mut table,
            &wrapped,
            false,
            &mut stats,
            &MoveOrderingOptions::default(),
            SearchConfig::with_max_positions(1),
            &mut NnueTable::default(),
        );
        assert_ne!(result, (0, u32::MAX));
        assert!(stats.limit_reached);
        assert_eq!(table.fetch(wrapped.zobrist_hash()), None);
        let answer = crate::search(&position, 0).inner.unwrap();
        assert!(matches!(answer.resolution, crate::Resolution::Mate));
        assert!(answer.branches.iter().any(|branch| branch.moves.len() == 1));
        for branch in answer
            .branches
            .iter()
            .filter(|branch| branch.moves.len() == 1)
        {
            let mut child = wrapped.clone();
            child.make_move(branch.moves[0]);
            assert!(child.is_in_check() && child.all_evasions().is_empty());
        }
    }

    #[test]
    fn solve_mate_problem_works_0() {
        use shogi_usi_parser::FromUsi;

        // From https://github.com/koba-e964/shogi-mate-problems/blob/d58d61336dd82096856bc3ac0ba372e5cd722bc8/2022-05-18/mate5.psn#L3
        let position =
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);

        let mut dfpn_tbl = DfPnTable::new(1 << 15);
        let result = df_pn(&mut dfpn_tbl, &wrapped, false);
        // 詰み
        assert_eq!(result, (0, u32::MAX));

        // 初手 ▲51角成 だと △同玉 で詰まない。
        let moves = [
            Move::Normal {
                from: Square::SQ_2D,
                to: Square::SQ_5A,
                promote: true,
            },
            Move::Normal {
                from: Square::SQ_4A,
                to: Square::SQ_5A,
                promote: false,
            },
        ];
        let mut tmp = wrapped.clone();
        for mv in moves {
            tmp.make_move(mv);
        }
        let result = df_pn(&mut dfpn_tbl, &tmp, false);
        // 不詰
        assert_eq!(result, (u32::MAX, 0));

        // 初手 ▲52銀成 だと △同玉 で詰まない。
        let moves = [
            Move::Normal {
                from: Square::SQ_5C,
                to: Square::SQ_5B,
                promote: true,
            },
            Move::Normal {
                from: Square::SQ_4A,
                to: Square::SQ_5B,
                promote: false,
            },
        ];
        let mut tmp = wrapped.clone();
        for mv in moves {
            tmp.make_move(mv);
        }
        let result = df_pn(&mut dfpn_tbl, &tmp, false);
        // 不詰
        assert_eq!(result, (u32::MAX, 0));
    }

    #[test]
    fn transposition_cutoff_does_not_depend_on_verbose() {
        let position = PartialPosition::from_usi("sfen 7kl/9/6G1p/9/9/9/9/9/9 b S 1").unwrap();
        let wrapped = PositionWrapper::new(position);
        for verbose in [false, true] {
            for thresholds in [(7, 20), (20, 9)] {
                for node_kind in [NodeKind::Or, NodeKind::And] {
                    let mut table = DfPnTable::new(1 << 12);
                    table.insert(wrapped.zobrist_hash(), (7, 9));
                    let mut stats = SearchStats::default();
                    let result = mid_with_options_and_stats(
                        &mut table,
                        &wrapped,
                        thresholds,
                        node_kind,
                        true,
                        &mut SearchCtx::default(),
                        verbose,
                        &mut stats,
                        &MoveOrderingOptions::default(),
                        &mut NnueTable::default(),
                    );
                    assert_eq!(result, (7, 9));
                    assert_eq!(stats.positions_inspected, 1);
                    assert!(!stats.limit_reached);
                }
            }
        }
    }

    #[test]
    fn verbose_does_not_change_search_result_or_node_count() {
        let position =
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);
        let runs = [false, true].map(|verbose| {
            let mut table = DfPnTable::new(1 << 15);
            let mut stats = SearchStats::default();
            let result = df_pn_with_stats(&mut table, &wrapped, verbose, &mut stats);
            assert_eq!(result, (0, u32::MAX));
            (result, stats.positions_inspected, stats.limit_reached)
        });
        assert_eq!(runs[0], runs[1]);
    }

    #[test]
    fn expired_deadline_stops_search() {
        let position =
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);
        let mut table = DfPnTable::new(1 << 12);
        let config = crate::SearchConfig::with_deadline(Instant::now() - Duration::from_secs(1));
        let mut stats = SearchStats::default();

        let result = mid_with_options_and_stats(
            &mut table,
            &wrapped,
            (10, 10),
            NodeKind::Or,
            true,
            &mut SearchCtx::with_config(config),
            false,
            &mut stats,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert_eq!(result, (u32::MAX - 1, u32::MAX - 1));
        assert!(stats.limit_reached);
    }

    #[test]
    fn position_limit_stops_search() {
        let position =
            PartialPosition::from_usi("sfen 3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);
        let mut table = DfPnTable::new(1 << 12);
        let mut stats = SearchStats::default();

        let result = mid_with_options_and_stats(
            &mut table,
            &wrapped,
            (10, 10),
            NodeKind::Or,
            true,
            &mut SearchCtx::with_config(crate::SearchConfig::with_max_positions(0)),
            false,
            &mut stats,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert_eq!(result, (u32::MAX - 1, u32::MAX - 1));
        assert!(stats.limit_reached);
        assert_eq!(stats.positions_inspected, 0);
    }

    #[test]
    fn position_limit_stops_before_expanding_a_slow_position() {
        let position = PartialPosition::from_usi(
            "sfen G1S3+R1l/3k1+N3/1+B1sp2p1/2lp2P2/p4S1Pp/1PPb5/PKN3N1P/1gg6/L1+s5L b R4Pgn3p 121",
        )
        .unwrap();
        let wrapped = PositionWrapper::new(position);
        let mut table = DfPnTable::new(1 << 12);
        let mut stats = SearchStats::default();

        let result = mid_with_options_and_stats(
            &mut table,
            &wrapped,
            (10, 10),
            NodeKind::And,
            true,
            &mut SearchCtx::with_config(crate::SearchConfig::with_max_positions(1)),
            false,
            &mut stats,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert_eq!(result, (u32::MAX - 1, u32::MAX - 1));
        assert!(stats.limit_reached);
        assert_eq!(stats.positions_inspected, 1);
    }

    #[test]
    fn solve_mate_problem_works_1() {
        use shogi_usi_parser::FromUsi;

        // From https://github.com/koba-e964/shogi-mate-problems/blob/d58d61336dd82096856bc3ac0ba372e5cd722bc8/2022-05-18/mate9.psn#L3
        let position =
            PartialPosition::from_usi("sfen 5kgnl/9/4+B1pp1/8p/9/9/9/9/9 b 2S2rb3g2s3n3l15p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);

        let mut dfpn_tbl = DfPnTable::new(1 << 20);
        let result = df_pn(&mut dfpn_tbl, &wrapped, false);
        // 詰み
        assert_eq!(result, (0, u32::MAX));
    }

    #[test]
    fn solve_mate_problem_works_2() {
        use shogi_usi_parser::FromUsi;

        // From https://github.com/koba-e964/shogi-mate-problems/blob/d58d61336dd82096856bc3ac0ba372e5cd722bc8/2022-05-19/dpm.psn#L3
        let position =
            PartialPosition::from_usi("sfen 7nk/9/6PB1/6NP1/9/9/9/9/9 b P2rb4g4s2n4l15p 1")
                .unwrap();
        let wrapped = PositionWrapper::new(position);

        let mut dfpn_tbl = DfPnTable::new(1 << 20);
        let result = df_pn(&mut dfpn_tbl, &wrapped, false);
        // 詰み
        assert_eq!(result, (0, u32::MAX));
    }

    #[test]
    fn solve_mate_problem_works_3() {
        use shogi_usi_parser::FromUsi;

        let position = PartialPosition::from_usi("sfen 7kl/9/6G1p/9/9/9/9/9/9 b S 1").unwrap();
        let wrapped = PositionWrapper::new(position);

        let mut dfpn_tbl = DfPnTable::new(1 << 20);
        let result = df_pn(&mut dfpn_tbl, &wrapped, false);
        // 詰み
        assert_eq!(result, (0, u32::MAX));
    }

    #[test]
    fn solve_mate_problem_works_4() {
        use shogi_usi_parser::FromUsi;

        let position =
            PartialPosition::from_usi("sfen 8k/9/9/9/9/9/9/9/9 b Rr2b4g4s4n4l18p 1").unwrap();
        let wrapped = PositionWrapper::new(position);

        let mut dfpn_tbl = DfPnTable::new(1 << 20);
        let result = df_pn(&mut dfpn_tbl, &wrapped, false);
        // 不詰
        assert_eq!(result, (u32::MAX, 0));
    }
}
