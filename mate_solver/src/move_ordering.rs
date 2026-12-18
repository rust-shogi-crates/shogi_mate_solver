use std::cell::OnceCell;

use shogi_core::Move;

use crate::{
    features::{
        feature_delta_for_child, position_features, unsorted_position_features, FeatureId,
        FeatureRole,
    },
    nnue::{NnueAccumulator, NnueScorer},
    position_wrapper::PositionWrapper,
    tt::{DfPnTable, NnueTable},
};

pub trait FeatureScorer {
    fn score(&self, features: &[FeatureId]) -> i32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixtureScorer {
    entries: &'static [(FeatureId, i32)],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MoveOrderingScorer {
    Fixture(FixtureScorer),
    Nnue(NnueScorer),
}

impl Default for MoveOrderingScorer {
    fn default() -> Self {
        Self::Fixture(FixtureScorer::default())
    }
}

impl FeatureScorer for MoveOrderingScorer {
    fn score(&self, features: &[FeatureId]) -> i32 {
        match self {
            Self::Fixture(scorer) => scorer.score(features),
            Self::Nnue(scorer) => scorer.score(features),
        }
    }
}

impl FeatureScorer for NnueScorer {
    fn score(&self, features: &[FeatureId]) -> i32 {
        NnueScorer::score(self, features)
    }
}

impl FixtureScorer {
    pub const fn new(entries: &'static [(FeatureId, i32)]) -> Self {
        Self { entries }
    }
}

impl Default for FixtureScorer {
    fn default() -> Self {
        // FeatureId(10_691) is the preferred child-position feature in the fixture test.
        Self::new(&[(FeatureId(10_691), 100)])
    }
}

impl FeatureScorer for FixtureScorer {
    fn score(&self, features: &[FeatureId]) -> i32 {
        self.entries
            .iter()
            .map(|&(feature, value)| {
                value * features.iter().filter(|&&id| id == feature).count() as i32
            })
            .sum()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MoveOrderingOptions {
    pub mode: MoveOrderingMode,
    pub scorer: MoveOrderingScorer,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum MoveOrderingMode {
    #[default]
    Current,
    FixtureScore,
    NnueFixture,
    /// Order DF-PN candidates solely by NNUE score, across move categories.
    NnueModel,
    /// Mix candidate-generation rank with global NNUE rank (0..=100 percent NNUE).
    NnueModelBlend(u8),
    /// Prefer fewer legal replies, then interpolate NNUE and generation ranks.
    NnueModelReplyCount(u8),
}

impl MoveOrderingMode {
    pub fn nnue_model_with_strength(strength: u8) -> Result<Self, &'static str> {
        match strength {
            100 => Ok(Self::NnueModel),
            0..=99 => Ok(Self::NnueModelBlend(strength)),
            _ => Err("--nnue-ordering-strength must be in 0..=100"),
        }
    }
    pub fn with_reply_count(self) -> Self {
        Self::NnueModelReplyCount(self.nnue_strength())
    }
    fn reply_count_prior(self) -> bool {
        matches!(self, Self::NnueModelReplyCount(_))
    }
    fn nnue_strength(self) -> u8 {
        match self {
            Self::NnueModelBlend(strength) | Self::NnueModelReplyCount(strength) => {
                strength.min(100)
            }
            _ => 100,
        }
    }
}

// Rank interpolation is independent of the model's arbitrary score scale.
// Keep eval's TT primary key ahead of both ranks. Re-rank within each primary group.
fn sort_with_rank_prior<P: Ord + Copy>(ordered: &mut [(P, i64, usize, Move)], strength: u8) {
    ordered.sort_unstable_by_key(|&(primary, score, index, _)| (primary, score, index));
    if strength == 100 {
        return;
    }
    let mut baseline_ranks = vec![0; ordered.len()];
    let mut start = 0;
    while start < ordered.len() {
        let mut end = start + 1;
        while end < ordered.len() && ordered[end].0 == ordered[start].0 {
            end += 1;
        }
        let mut indices: Vec<_> = ordered[start..end].iter().map(|row| row.2).collect();
        indices.sort_unstable();
        for (rank, index) in indices.into_iter().enumerate() {
            baseline_ranks[index] = rank;
        }
        for (nnue_rank, row) in ordered[start..end].iter_mut().enumerate() {
            row.1 = (100 - i64::from(strength)) * baseline_ranks[row.2] as i64
                + i64::from(strength) * nnue_rank as i64;
        }
        start = end;
    }
    ordered.sort_unstable_by_key(|&(primary, rank, index, _)| (primary, rank, index));
}

pub fn order_df_pn_moves(
    moves: &mut [Move],
    position: &PositionWrapper,
    role: FeatureRole,
    options: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) {
    if moves.len() < 2 {
        return;
    }
    if options.mode == MoveOrderingMode::Current {
        moves.sort_unstable_by_key(|&mv| df_pn_primary_key(mv));
        return;
    }

    let strength = options.mode.nnue_strength();
    if strength == 0 && !options.mode.reply_count_prior() {
        return;
    }
    let base_accumulator = OnceCell::new();
    let mut ordered: Vec<_> = moves
        .iter()
        .copied()
        .enumerate()
        .map(|(index, mv)| {
            let primary = if options.mode.reply_count_prior() {
                let mut child = position.clone();
                child.make_move(mv);
                legal_reply_count(&child, role)
            } else if matches!(
                options.mode,
                MoveOrderingMode::NnueModel | MoveOrderingMode::NnueModelBlend(_)
            ) {
                0
            } else {
                usize::from(df_pn_primary_key(mv))
            };
            let score = if strength == 0 {
                0
            } else {
                score_child_position(&options.scorer, &base_accumulator, position, mv, role, nnue)
            };
            (primary, score_order_key(score, role), index, mv)
        })
        .collect();
    sort_with_rank_prior(&mut ordered, strength);
    for (destination, (_, _, _, mv)) in moves.iter_mut().zip(ordered) {
        *destination = mv;
    }
}

pub fn order_eval_moves_with_role(
    moves: &mut [Move],
    position: &PositionWrapper,
    df_pn: &DfPnTable,
    role: FeatureRole,
    options: &MoveOrderingOptions,
    nnue: &mut NnueTable,
) {
    if moves.len() < 2 {
        return;
    }
    match options.mode {
        MoveOrderingMode::Current => moves.sort_unstable_by_key(|&mv| {
            let mut cp = position.clone();
            cp.make_move(mv);
            if let Some((_, delta)) = df_pn.fetch(cp.zobrist_hash()) {
                delta
            } else {
                1
            }
        }),
        MoveOrderingMode::FixtureScore
        | MoveOrderingMode::NnueFixture
        | MoveOrderingMode::NnueModel
        | MoveOrderingMode::NnueModelBlend(_)
        | MoveOrderingMode::NnueModelReplyCount(_) => {
            let strength = options.mode.nnue_strength();
            let base_accumulator = OnceCell::new();
            let mut ordered: Vec<_> = moves
                .iter()
                .copied()
                .enumerate()
                .map(|(index, mv)| {
                    let mut cp = position.clone();
                    cp.make_move(mv);
                    let primary = df_pn
                        .fetch(cp.zobrist_hash())
                        .map(|(_, delta)| delta)
                        .unwrap_or(1);
                    let primary = (
                        primary,
                        if options.mode.reply_count_prior() {
                            legal_reply_count(&cp, role)
                        } else {
                            0
                        },
                    );
                    let score = if strength == 0 {
                        0
                    } else {
                        score_child_position(
                            &options.scorer,
                            &base_accumulator,
                            position,
                            mv,
                            role,
                            nnue,
                        )
                    };
                    (primary, score_order_key(score, role), index, mv)
                })
                .collect();
            sort_with_rank_prior(&mut ordered, strength);
            for (destination, (_, _, _, mv)) in moves.iter_mut().zip(ordered) {
                *destination = mv;
            }
        }
    }
}

// Count legal replies without searching or consulting teacher labels.
fn legal_reply_count(child: &PositionWrapper, parent_role: FeatureRole) -> usize {
    match parent_role {
        FeatureRole::Attacker => child.all_evasions().len(),
        FeatureRole::Defender => child.all_checks().len(),
    }
}

fn score_child_position(
    scorer: &MoveOrderingScorer,
    base_accumulator: &OnceCell<NnueAccumulator>,
    position: &PositionWrapper,
    mv: Move,
    role: FeatureRole,
    nnue: &mut NnueTable,
) -> i32 {
    match scorer {
        MoveOrderingScorer::Fixture(scorer) => {
            let mut child = position.clone();
            child.make_move(mv);
            scorer.score(&position_features(&child, role.flip()))
        }
        MoveOrderingScorer::Nnue(scorer) => {
            let mut child = position.clone();
            child.make_move(mv);
            nnue.score(child.zobrist_hash(), role.flip(), || {
                // Moving the defending king changes the reference square of every board feature.
                let side = position.inner().side_to_move();
                if role == FeatureRole::Defender
                    && child.inner().king_position(side) == Some(mv.to())
                {
                    return scorer.score(&unsorted_position_features(&child, role.flip()));
                }
                let accumulator = base_accumulator
                    .get_or_init(|| scorer.accumulator(&position_features(position, role)));
                let (removed, added) = feature_delta_for_child(position, &child, mv, role);
                scorer.score_accumulator_delta(accumulator, &removed, &added)
            })
        }
    }
}

// Scores estimate attacker success, regardless of whose turn it is.
fn score_order_key(score: i32, role: FeatureRole) -> i64 {
    match role {
        FeatureRole::Attacker => -i64::from(score),
        FeatureRole::Defender => i64::from(score),
    }
}

fn df_pn_primary_key(mv: Move) -> u8 {
    match mv {
        Move::Normal { .. } => 0,
        Move::Drop { piece, .. } => 60 - piece.piece_kind() as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shogi_core::{Color, PartialPosition, Piece, PieceKind, Square};
    use shogi_usi_parser::FromUsi;

    #[test]
    fn reply_prior_prefers_terminal_children_and_preserves_eval_tt_priority() {
        let cases = [
            (
                "1n1lB4/9/lp1s+R2p1/2Ppp1Gn1/p1pP1p2p/3GP1PPn/L1sS2GSg/2+R6/4k1bK1 b NL2P3p 251",
                FeatureRole::Attacker,
                Move::Normal {
                    from: Square::SQ_7H,
                    to: Square::SQ_4H,
                    promote: false,
                },
                Move::Normal {
                    from: Square::SQ_7H,
                    to: Square::SQ_5H,
                    promote: false,
                },
            ),
            (
                "l+N3k2l/3sg1gP1/5s+R2/3Bpp2p/2P6/1PSPP1n1P/1+pG2P3/p+p1BG4/L2K3NL b RSN2P3p 91",
                FeatureRole::Defender,
                Move::Normal {
                    from: Square::SQ_1F,
                    to: Square::SQ_1E,
                    promote: false,
                },
                Move::Normal {
                    from: Square::SQ_3C,
                    to: Square::SQ_4B,
                    promote: false,
                },
            ),
        ];
        for (sfen, role, other, terminal) in cases {
            let position =
                PositionWrapper::new(PartialPosition::from_usi(&format!("sfen {sfen}")).unwrap());
            let mut terminal_child = position.clone();
            terminal_child.make_move(terminal);
            let mut other_child = position.clone();
            other_child.make_move(other);
            assert_eq!(legal_reply_count(&terminal_child, role), 0);
            assert!(legal_reply_count(&other_child, role) > 0);
            let options = MoveOrderingOptions {
                mode: MoveOrderingMode::nnue_model_with_strength(0)
                    .unwrap()
                    .with_reply_count(),
                ..MoveOrderingOptions::default()
            };
            let mut moves = [other, terminal];
            order_df_pn_moves(
                &mut moves,
                &position,
                role,
                &options,
                &mut NnueTable::default(),
            );
            assert_eq!(moves, [terminal, other]);
            let mut table = DfPnTable::new(16);
            moves = [other, terminal];
            order_eval_moves_with_role(
                &mut moves,
                &position,
                &table,
                role,
                &options,
                &mut NnueTable::default(),
            );
            assert_eq!(moves, [terminal, other]);
            table.insert(other_child.zobrist_hash(), (1, 2));
            table.insert(terminal_child.zobrist_hash(), (1, 8));
            order_eval_moves_with_role(
                &mut moves,
                &position,
                &table,
                role,
                &options,
                &mut NnueTable::default(),
            );
            assert_eq!(moves, [other, terminal]);
        }
    }

    #[test]
    fn rank_blend_endpoints_ties_and_tt_priority() {
        let mv = Move::Normal {
            from: Square::SQ_5E,
            to: Square::SQ_5D,
            promote: false,
        };
        let input = vec![
            (1u32, 30, 0, mv),
            (0, 30, 1, mv),
            (1, 10, 2, mv),
            (0, 10, 3, mv),
            (1, 20, 4, mv),
        ];
        for (strength, expected) in [
            (0, vec![1, 3, 0, 2, 4]),
            (25, vec![1, 3, 0, 2, 4]),
            (50, vec![1, 3, 2, 0, 4]),
            (100, vec![3, 1, 2, 4, 0]),
        ] {
            let mut rows = input.clone();
            sort_with_rank_prior(&mut rows, strength);
            assert_eq!(rows.iter().map(|r| r.2).collect::<Vec<_>>(), expected);
        }
        assert!(MoveOrderingMode::nnue_model_with_strength(101).is_err());
        assert_eq!(
            MoveOrderingMode::nnue_model_with_strength(100),
            Ok(MoveOrderingMode::NnueModel)
        );
    }

    #[test]
    fn defending_king_move_skips_parent_accumulator() {
        let position = PositionWrapper::new(PartialPosition::startpos());
        let mv = Move::Normal {
            from: Square::SQ_5I,
            to: Square::SQ_5H,
            promote: false,
        };
        let mut child = position.clone();
        child.make_move(mv);
        // The black king on 5h is normalized to a white king on 5b.
        let mut model = crate::nnue::parse::DeepModel::empty();
        model.input_weights.insert(
            100 + Square::SQ_5B.array_index() as u32,
            vec![1; crate::nnue::parse::DEEP_INPUTS],
        );
        let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
        let expected = scorer.score(&position_features(&child, FeatureRole::Attacker));
        assert!(expected > scorer.score(&[]));
        let parent = OnceCell::new();
        let score = score_child_position(
            &MoveOrderingScorer::Nnue(scorer),
            &parent,
            &position,
            mv,
            FeatureRole::Defender,
            &mut NnueTable::new(16),
        );
        assert_eq!(score, expected);
        assert!(parent.get().is_none());
    }

    #[test]
    fn trained_ordering_uses_child_role_and_parent_objective_for_both_colors() {
        let mut nnue = NnueTable::default();
        for (side, piece) in [("b", "R"), ("w", "r")] {
            let position = PositionWrapper::new(
                PartialPosition::from_usi(&format!(
                    "sfen 4k4/9/9/9/4{piece}4/9/9/9/4K4 {side} - 1"
                ))
                .unwrap(),
            );
            let moves = [
                Move::Normal {
                    from: Square::SQ_5E,
                    to: Square::SQ_5D,
                    promote: false,
                },
                Move::Normal {
                    from: Square::SQ_5E,
                    to: Square::SQ_4E,
                    promote: false,
                },
            ];
            for role in [FeatureRole::Attacker, FeatureRole::Defender] {
                let mut first_child = position.clone();
                first_child.make_move(moves[0]);
                let mut second_child = position.clone();
                second_child.make_move(moves[1]);
                let first_features = position_features(&first_child, role.flip());
                let second_features = position_features(&second_child, role.flip());
                let signal = first_features
                    .iter()
                    .find(|feature| !second_features.contains(feature))
                    .unwrap();
                let mut model = crate::nnue::parse::DeepModel::empty();
                model
                    .input_weights
                    .insert(signal.0, vec![1; crate::nnue::parse::DEEP_INPUTS]);
                model.input_weights.insert(
                    match role.flip() {
                        FeatureRole::Attacker => 0,
                        FeatureRole::Defender => 1,
                    },
                    vec![2; crate::nnue::parse::DEEP_INPUTS],
                );
                nnue.clear();
                let scorer = NnueScorer::from_model(&model.to_text()).unwrap();
                let expected_score = scorer.score(&first_features);
                assert!(expected_score > scorer.score(&second_features));
                let accumulator = OnceCell::new();
                let options = MoveOrderingOptions {
                    mode: MoveOrderingMode::NnueModel,
                    scorer: MoveOrderingScorer::Nnue(scorer),
                };
                assert_eq!(
                    score_child_position(
                        &options.scorer,
                        &accumulator,
                        &position,
                        moves[0],
                        role,
                        &mut nnue,
                    ),
                    expected_score
                );
                // A cache hit must return the same score without building the parent accumulator.
                let hit_accumulator = OnceCell::new();
                assert_eq!(
                    score_child_position(
                        &options.scorer,
                        &hit_accumulator,
                        &position,
                        moves[0],
                        role,
                        &mut nnue,
                    ),
                    expected_score
                );
                assert!(hit_accumulator.get().is_none());
                if let MoveOrderingScorer::Nnue(scorer) = &options.scorer {
                    assert_eq!(
                        score_child_position(
                            &options.scorer,
                            &OnceCell::new(),
                            &position,
                            moves[0],
                            role.flip(),
                            &mut nnue,
                        ),
                        scorer.score(&position_features(&first_child, role))
                    );
                }
                let expected = match role {
                    FeatureRole::Attacker => moves,
                    FeatureRole::Defender => [moves[1], moves[0]],
                };
                let mut ordered = moves;
                order_df_pn_moves(&mut ordered, &position, role, &options, &mut nnue);
                assert_eq!(ordered, expected);
                ordered = moves;
                order_eval_moves_with_role(
                    &mut ordered,
                    &position,
                    &DfPnTable::new(16),
                    role,
                    &options,
                    &mut nnue,
                );
                assert_eq!(ordered, expected);
            }
        }
        assert!(
            score_order_key(i32::MIN, FeatureRole::Attacker)
                > score_order_key(i32::MAX, FeatureRole::Attacker)
        );
    }

    #[test]
    fn nnue_orders_across_categories_for_both_colors_and_roles() {
        for (side, rook, hand, color) in [
            ("b", "R", "GS", Color::Black),
            ("w", "r", "gs", Color::White),
        ] {
            let position = PositionWrapper::new(
                PartialPosition::from_usi(&format!(
                    "sfen 4k4/9/9/9/4{rook}4/9/9/9/4K4 {side} {hand} 1"
                ))
                .unwrap(),
            );
            let moves = [
                Move::Normal {
                    from: Square::SQ_5E,
                    to: Square::SQ_5D,
                    promote: false,
                },
                Move::Drop {
                    piece: Piece::new(PieceKind::Gold, color),
                    to: Square::SQ_4D,
                },
                Move::Drop {
                    piece: Piece::new(PieceKind::Silver, color),
                    to: Square::SQ_6D,
                },
            ];
            for role in [FeatureRole::Attacker, FeatureRole::Defender] {
                let features: Vec<_> = moves
                    .iter()
                    .map(|&mv| {
                        let mut child = position.clone();
                        child.make_move(mv);
                        position_features(&child, role.flip())
                    })
                    .collect();
                let signal = features[1]
                    .iter()
                    .find(|f| !features[0].contains(f) && !features[2].contains(f))
                    .unwrap();
                let mut model = crate::nnue::parse::DeepModel::empty();
                let sign = if role == FeatureRole::Attacker { 1 } else { -1 };
                model
                    .input_weights
                    .insert(signal.0, vec![sign; crate::nnue::parse::DEEP_INPUTS]);
                let mut options = MoveOrderingOptions {
                    mode: MoveOrderingMode::NnueModel,
                    scorer: MoveOrderingScorer::Nnue(
                        NnueScorer::from_model(&model.to_text()).unwrap(),
                    ),
                };
                let mut ordered = moves;
                order_df_pn_moves(
                    &mut ordered,
                    &position,
                    role,
                    &options,
                    &mut NnueTable::default(),
                );
                assert_eq!(ordered, [moves[1], moves[0], moves[2]]);
                options.scorer = MoveOrderingScorer::Nnue(
                    NnueScorer::from_model(&crate::nnue::parse::DeepModel::empty().to_text())
                        .unwrap(),
                );
                let mut tied = [moves[2], moves[1], moves[0]];
                order_df_pn_moves(
                    &mut tied,
                    &position,
                    role,
                    &options,
                    &mut NnueTable::default(),
                );
                assert_eq!(
                    tied,
                    [moves[2], moves[1], moves[0]],
                    "equal scores preserve input order across categories"
                );
            }
        }
    }

    #[test]
    fn current_df_pn_order_keeps_normal_moves_before_drops() {
        let normal = Move::Normal {
            from: Square::SQ_2B,
            to: Square::SQ_2A,
            promote: false,
        };
        let drop = Move::Drop {
            piece: Piece::new(PieceKind::Pawn, Color::Black),
            to: Square::SQ_5E,
        };
        let mut moves = [drop, normal];
        let position = PositionWrapper::new(
            PartialPosition::from_usi("sfen 9/9/9/9/9/9/9/9/9 b P 1").unwrap(),
        );

        order_df_pn_moves(
            &mut moves,
            &position,
            FeatureRole::Attacker,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert_eq!(moves, [normal, drop]);
    }

    #[test]
    fn current_eval_order_uses_child_delta() {
        let position = PositionWrapper::new(
            PartialPosition::from_usi("sfen 9/9/9/9/9/9/9/9/9 b GS 1").unwrap(),
        );
        let first = Move::Drop {
            piece: Piece::new(PieceKind::Gold, Color::Black),
            to: Square::SQ_5E,
        };
        let second = Move::Drop {
            piece: Piece::new(PieceKind::Silver, Color::Black),
            to: Square::SQ_4E,
        };
        let mut first_position = position.clone();
        first_position.make_move(first);
        let mut second_position = position.clone();
        second_position.make_move(second);

        let mut df_pn = DfPnTable::new(16);
        df_pn.insert(first_position.zobrist_hash(), (1, 8));
        df_pn.insert(second_position.zobrist_hash(), (1, 2));
        let mut moves = [first, second];

        order_eval_moves_with_role(
            &mut moves,
            &position,
            &df_pn,
            FeatureRole::Attacker,
            &MoveOrderingOptions::default(),
            &mut NnueTable::default(),
        );

        assert_eq!(moves, [second, first]);
    }

    #[test]
    fn fixture_score_breaks_ties_without_changing_primary_order() {
        let position = PositionWrapper::new(
            PartialPosition::from_usi("sfen 9/9/9/9/9/9/9/9/4P4 b GS 1").unwrap(),
        );
        let preferred = Move::Normal {
            from: Square::SQ_5I,
            to: Square::SQ_5H,
            promote: true,
        };
        let other = Move::Normal {
            from: Square::SQ_5I,
            to: Square::SQ_4H,
            promote: false,
        };
        let mut moves = [other, preferred];
        let options = MoveOrderingOptions {
            mode: MoveOrderingMode::FixtureScore,
            scorer: MoveOrderingScorer::Fixture(FixtureScorer::default()),
        };

        order_df_pn_moves(
            &mut moves,
            &position,
            FeatureRole::Attacker,
            &options,
            &mut NnueTable::default(),
        );

        assert_eq!(moves, [preferred, other]);
    }

    #[test]
    fn nnue_fixture_preserves_input_order_for_equal_child_scores() {
        let position = PositionWrapper::new(
            PartialPosition::from_usi("sfen 9/9/9/9/9/9/9/9/4P4 b GS 1").unwrap(),
        );
        let preferred = Move::Normal {
            from: Square::SQ_5I,
            to: Square::SQ_5H,
            promote: true,
        };
        let other = Move::Normal {
            from: Square::SQ_5I,
            to: Square::SQ_4H,
            promote: false,
        };
        let mut moves = [other, preferred];
        let options = MoveOrderingOptions {
            mode: MoveOrderingMode::NnueFixture,
            scorer: MoveOrderingScorer::Nnue(NnueScorer::default()),
        };

        order_df_pn_moves(
            &mut moves,
            &position,
            FeatureRole::Attacker,
            &options,
            &mut NnueTable::default(),
        );

        let scorer = match &options.scorer {
            MoveOrderingScorer::Nnue(scorer) => scorer,
            _ => unreachable!(),
        };
        let mut first = position.clone();
        first.make_move(preferred);
        let mut second = position.clone();
        second.make_move(other);
        assert_eq!(
            scorer.score(&position_features(&first, FeatureRole::Defender)),
            scorer.score(&position_features(&second, FeatureRole::Defender))
        );
        assert_eq!(moves, [other, preferred]);
    }

    #[test]
    fn fixture_scorer_can_distinguish_roles() {
        let scorer = FixtureScorer::new(&[(FeatureId(0), 7), (FeatureId(1), -3)]);

        assert_eq!(scorer.score(&[FeatureId(0)]), 7);
        assert_eq!(scorer.score(&[FeatureId(1)]), -3);
    }
}
