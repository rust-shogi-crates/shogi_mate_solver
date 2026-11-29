//! Exact mate-in-one detection using an already generated legal check list.

use crate::position_wrapper::PositionWrapper;
use shogi_core::{Bitboard, Color, Hand, Move, PartialPosition, Piece, PieceKind};

/// Returns a mating move, or `None` if none of `checks` mates immediately.
///
/// `checks` should contain checking-move candidates. Every returned move is legal.
/// Pass the result of `PositionWrapper::all_checks()` to test every legal check.
/// Reusing that list avoids generating the same moves twice on a search miss.
/// The input position is never modified. Pawn drops cannot legally mate.
/// Unlike a contact-check-only detector, this also handles distant checks,
/// interpositions, discovered checks, and positions where the attacker is checked.
pub fn one_move_mate_routine(position: &PositionWrapper, checks: &[Move]) -> Option<Move> {
    let position = position.inner();
    position.king_position(position.side_to_move().flip())?;
    checks.iter().copied().find(|&mv| {
        if matches!(mv, Move::Drop { piece, .. } if piece.piece_kind() == PieceKind::Pawn) {
            return false;
        }
        let mut next = position.clone();
        next.make_move(mv).is_some()
            && shogi_legality_lite::is_in_check_partial_lite(&next)
            && !has_evasion(&next)
            && shogi_legality_lite::is_legal_partial_lite(position, mv)
    })
}

fn has_evasion(position: &PartialPosition) -> bool {
    let side = position.side_to_move();
    // King escapes usually refute a candidate cheaply. The candidate bitboard
    // includes both promotion variants and already checks the mover's safety.
    let king = position.king_position(side).expect("defending king exists");
    if !shogi_legality_lite::normal_from_candidates(position, king).is_empty() {
        return true;
    }
    for from in position.player_bitboard(side) {
        if from != king && !shogi_legality_lite::normal_from_candidates(position, from).is_empty() {
            return true;
        }
    }
    let hand = position.hand_of_a_player(side);
    if hand == Hand::new() {
        return false;
    }
    let blocks = interposition_squares(position, king);
    for kind in Hand::all_hand_pieces() {
        if hand.count(kind).unwrap() == 0 {
            continue;
        }
        for to in blocks {
            if shogi_legality_lite::is_legal_partial_lite(
                position,
                Move::Drop {
                    piece: Piece::new(kind, side),
                    to,
                },
            ) {
                return true;
            }
        }
    }
    false
}

// Only a square between the king and a checking slider can block a check.
// Full legality below also rejects drops that leave a second check unresolved.
fn interposition_squares(position: &PartialPosition, king: shogi_core::Square) -> Bitboard {
    let attacker = position.side_to_move().flip();
    let mut result = Bitboard::empty();
    for df in -1i8..=1 {
        for dr in -1i8..=1 {
            if df == 0 && dr == 0 {
                continue;
            }
            let mut between = Bitboard::empty();
            let mut square = king;
            while let Some(next) = square.shift(df, dr) {
                square = next;
                if let Some(piece) = position.piece_at(square) {
                    if piece.color() == attacker {
                        let diagonal = df != 0 && dr != 0;
                        let checks = match piece.piece_kind() {
                            PieceKind::Rook | PieceKind::ProRook => !diagonal,
                            PieceKind::Bishop | PieceKind::ProBishop => diagonal,
                            PieceKind::Lance => {
                                df == 0 && dr == if attacker == Color::Black { 1 } else { -1 }
                            }
                            _ => false,
                        };
                        if checks {
                            result |= between;
                        }
                    }
                    break;
                }
                between |= square;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    // `benchmark/one-move-mate.jsonl` shares synthetic positions with these tests:
    // gold and knight drops, distant rook checks, promoting captures, and discovered checks.
    // Tests also cover both colors, interpositions, pins, pawn-drop mate, double pawns,
    // the attacker's king safety, and preservation of the input position.

    use super::*;
    use rand::{Rng, SeedableRng};
    use shogi_core::{Square, ToUsi};
    use shogi_usi_parser::FromUsi;

    fn position(sfen: &str) -> PositionWrapper {
        PositionWrapper::new(PartialPosition::from_usi(&format!("sfen {sfen}")).unwrap())
    }

    fn rotate(position: &PositionWrapper) -> PositionWrapper {
        let source = position.inner();
        let mut target = PartialPosition::empty();
        target.side_to_move_set(source.side_to_move().flip());
        for square in Square::all() {
            if let Some(piece) = source.piece_at(square) {
                target.piece_set(
                    square.flip(),
                    Some(Piece::new(piece.piece_kind(), piece.color().flip())),
                );
            }
        }
        for color in Color::all() {
            *target.hand_of_a_player_mut(color.flip()) = source.hand_of_a_player(color);
        }
        PositionWrapper::new(target)
    }

    fn rotate_move(mv: Move) -> Move {
        match mv {
            Move::Normal { from, to, promote } => Move::Normal {
                from: from.flip(),
                to: to.flip(),
                promote,
            },
            Move::Drop { piece, to } => Move::Drop {
                piece: Piece::new(piece.piece_kind(), piece.color().flip()),
                to: to.flip(),
            },
        }
    }

    fn check_candidate(sfen: &str, usi: &str, mates: bool) {
        let original = position(sfen);
        let mv = Move::from_usi(usi).unwrap();
        for (position, mv) in [(original.clone(), mv), (rotate(&original), rotate_move(mv))] {
            let before = position.inner().to_sfen_owned();
            let hash = position.zobrist_hash();
            let checks = position.all_checks();
            assert!(checks.contains(&mv), "{sfen}: {usi} must be a legal check");
            let mut child = position.clone();
            child.make_move(mv);
            assert_eq!(
                child.all_evasions().is_empty(),
                mates,
                "oracle: {sfen}: {usi}"
            );
            assert_eq!(
                one_move_mate_routine(&position, &[mv]),
                mates.then_some(mv),
                "{sfen}: {usi}"
            );
            assert_eq!(position.inner().to_sfen_owned(), before);
            assert_eq!(position.zobrist_hash(), hash);
            let found = one_move_mate_routine(&position, &checks);
            if mates {
                assert!(found.is_some());
            }
            if let Some(found) = found {
                let mut child = position.clone();
                child.make_move(found);
                assert!(child.is_in_check() && child.all_evasions().is_empty());
            }
        }
    }

    #[test]
    fn mating_drops_for_every_non_pawn_hand_piece_and_both_colors() {
        for piece in ["G", "S", "R", "L"] {
            check_candidate(
                &format!("7lk/7p1/7G1/9/9/9/9/9/9 b {piece} 1"),
                &format!("{piece}*1b"),
                true,
            );
        }
        check_candidate("7bk/8p/6G2/9/9/9/9/9/9 b B 1", "B*2b", true);
        check_candidate("7bk/8p/6G2/9/9/9/9/9/9 b N 1", "N*2c", true);
    }

    #[test]
    fn board_moves_captures_and_promotions() {
        check_candidate("7lk/7p1/7G1/7R1/9/9/9/9/9 b - 1", "2d1d", true);
        check_candidate("7lk/7pp/7GR/9/9/9/9/9/9 b - 1", "1c1b+", true);
        check_candidate("7lk/7p1/7GS/9/9/9/9/9/9 b - 1", "1c1b+", true);
        check_candidate("7lk/7p1/7GP/9/9/9/9/9/9 b - 1", "1c1b", true);
    }

    #[test]
    fn king_escape_and_king_capture_refute_mate() {
        check_candidate("8k/9/9/9/9/9/9/9/9 b G 1", "G*1b", false);
        check_candidate("8k/9/7G1/9/9/9/9/9/9 b R 1", "R*1b", false);
    }

    #[test]
    fn non_king_capture_refutes_mate() {
        check_candidate("7lk/9/6G2/9/9/9/9/9/9 b B 1", "B*2b", false);
    }

    #[test]
    fn distant_rook_check_and_drop_interposition() {
        check_candidate("7lk/7p1/7G1/9/9/9/9/9/9 b R 1", "R*1d", true);
        check_candidate("7lk/7p1/7G1/9/9/9/9/9/9 b Rg 1", "R*1d", false);
        check_candidate("7lk/7p1/7G1/9/9/9/9/9/9 b Rp 1", "R*1d", false);
    }

    #[test]
    fn distant_lance_and_bishop_checks() {
        check_candidate("7lk/7p1/7G1/9/9/9/9/9/9 b L 1", "L*1d", true);
        check_candidate("7lk/7p1/7G1/9/9/9/9/9/9 b Lg 1", "L*1d", false);
        check_candidate("7bk/8p/9/9/9/9/9/9/9 b B 1", "B*3c", true);
        check_candidate("7bk/8p/9/9/9/9/9/9/9 b Bg 1", "B*3c", false);
    }

    #[test]
    fn knight_nonpromotion_is_required_for_mate() {
        check_candidate("7bk/8p/6G2/9/6N2/9/9/9/9 b - 1", "3e2c", true);
    }

    #[test]
    fn board_interposition_refutes_mate() {
        check_candidate("7lk/7p1/7G1/7s1/9/9/9/9/9 b R 1", "R*1e", false);
    }

    #[test]
    fn illegal_double_pawn_interposition_does_not_refute_mate() {
        check_candidate("7lk/7p1/7G1/9/8p/9/9/9/9 b Rp 1", "R*1d", true);
    }

    #[test]
    fn pawn_drop_mate_is_never_returned() {
        let position = position("7lk/7p1/7G1/9/9/9/9/9/9 b P 1");
        let illegal = Move::from_usi("P*1b").unwrap();
        assert!(!shogi_legality_lite::is_legal_partial_lite(
            position.inner(),
            illegal
        ));
        assert!(!position.all_checks().contains(&illegal));
        assert_eq!(one_move_mate_routine(&position, &[illegal]), None);
    }

    #[test]
    fn drops_must_resolve_check_on_the_attacking_king() {
        let position = position("k4P3/9/P8/7S1/9/4r1N2/8+l/9/4K4 b BGSLPg 1");
        assert!(position.is_in_check());
        for mv in position.all_checks() {
            assert!(shogi_legality_lite::is_legal_partial_lite(
                position.inner(),
                mv
            ));
        }
        assert_eq!(
            one_move_mate_routine(&position, &position.all_checks()),
            None
        );
    }

    #[test]
    fn pinned_defender_cannot_capture_the_checker() {
        check_candidate("8k/6Gg1/6B1G/9/9/9/9/9/9 b G 1", "G*1b", true);
    }

    #[test]
    fn discovered_check_is_detected() {
        check_candidate("7lk/7p1/7GS/8R/9/9/9/9/9 b - 1", "1c2d", true);
    }

    #[test]
    fn countercheck_can_mate() {
        check_candidate("7lk/6K1r/7GS/9/9/9/9/9/9 b - 1", "1c1b+", true);
    }

    #[test]
    fn empty_checks_startpos_and_missing_defender_king() {
        let start = PositionWrapper::new(PartialPosition::startpos());
        assert_eq!(one_move_mate_routine(&start, &start.all_checks()), None);
        assert_eq!(one_move_mate_routine(&start, &[]), None);
        let empty = PositionWrapper::new(PartialPosition::empty());
        assert_eq!(one_move_mate_routine(&empty, &[]), None);
    }

    #[test]
    fn double_check_cannot_be_blocked_by_a_drop() {
        check_candidate("7lk/7p1/7GS/8R/9/9/9/9/9 b g 1", "1c2b+", true);
    }

    #[test]
    #[ignore = "release-mode microbenchmark; run explicitly with --ignored --nocapture"]
    fn benchmark_one_move_mate_routine() {
        use std::{hint::black_box, time::Instant};
        for (name, sfen) in [
            ("contact", "7lk/7p1/7G1/9/9/9/9/9/9 b G 1"),
            ("distant", "7lk/7p1/7G1/9/9/9/9/9/9 b R 1"),
            ("blocked", "7lk/7p1/7G1/9/9/9/9/9/9 b Rg 1"),
            ("nomate", "8k/9/9/9/9/9/9/9/9 b Rr2b4g4s4n4l18p 1"),
            (
                "mate5_root",
                "3g1ks2/6g2/4S4/7B1/9/9/9/9/9 b G2rbg2s4n4l18p 1",
            ),
        ] {
            let position = position(sfen);
            let checks = position.all_checks();
            let start = Instant::now();
            for _ in 0..2000 {
                black_box(one_move_mate_routine(
                    black_box(&position),
                    black_box(&checks),
                ));
            }
            let routine = start.elapsed();
            let start = Instant::now();
            for _ in 0..2000 {
                black_box(black_box(&checks).iter().copied().find(|&mv| {
                    let mut child = black_box(&position).clone();
                    child.make_move(mv);
                    child.all_evasions().is_empty()
                }));
            }
            eprintln!("{name}: routine={routine:?}, full_evasions={:?} (2000 iterations, checks precomputed)", start.elapsed());
        }
    }

    // Generate 1000 positions with few pieces on the board, using a fixed random seed
    // so every run generates the same positions. Exclude positions where the opponent's
    // king is already in check before the move. For each remaining position, also test
    // a version rotated 180 degrees with the colors and side to move swapped.
    // Compare the routine's result with all legal moves and all legal replies.
    #[test]
    fn agrees_with_exhaustive_oracle_on_seeded_sparse_positions() {
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(0x1a7e);
        let mut compared = 0;
        let mut mates = 0;
        for _ in 0..1000 {
            let mut inner = PartialPosition::empty();
            inner.piece_set(
                Square::new(rng.random_range(1..=9), rng.random_range(1..=3)).unwrap(),
                Some(Piece::W_K),
            );
            inner.piece_set(Square::SQ_5I, Some(Piece::B_K));
            for _ in 0..rng.random_range(3..=12) {
                let square = Square::new(rng.random_range(1..=9), rng.random_range(1..=8)).unwrap();
                if inner.piece_at(square).is_none() {
                    let kind = PieceKind::all()[rng.random_range(0..PieceKind::NUM)];
                    if kind != PieceKind::King {
                        let color = if rng.random_bool(0.7) {
                            Color::Black
                        } else {
                            Color::White
                        };
                        inner.piece_set(square, Some(Piece::new(kind, color)));
                    }
                }
            }
            for color in Color::all() {
                for kind in Hand::all_hand_pieces() {
                    if rng.random_bool(0.25) {
                        let hand = inner.hand_of_a_player_mut(color);
                        *hand = hand.added(kind).unwrap();
                    }
                }
            }
            if shogi_legality_lite::prelegality::will_king_be_captured(&inner) == Some(true) {
                continue;
            }
            let original = PositionWrapper::new(inner);
            for position in [original.clone(), rotate(&original)] {
                // Generate the oracle independently, including non-checking moves.
                let oracle: Vec<_> = shogi_legality_lite::all_legal_moves_partial(position.inner())
                    .into_iter()
                    .filter(|&mv| {
                        let mut next = position.clone();
                        next.make_move(mv);
                        next.is_in_check() && next.all_evasions().is_empty()
                    })
                    .collect();
                let actual = one_move_mate_routine(&position, &position.all_checks());
                assert_eq!(
                    actual.is_some(),
                    !oracle.is_empty(),
                    "{}",
                    position.inner().to_sfen_owned()
                );
                if let Some(mv) = actual {
                    assert!(oracle.contains(&mv), "{}", mv.to_usi_owned());
                    mates += 1;
                }
                compared += 1;
            }
        }
        assert!(compared > 500);
        assert!(mates > 10);
    }
}
