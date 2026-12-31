//! Verbatim MIT Brett move encoding excerpt.
use crate::chess::{Move, Role, Square, File as ChessFile};
const NO_PROMOTION: u32 = 7;
/// Encode a legal chess move as 16 bits of squares plus a promotion code.
pub fn encode_move(mv: Move) -> Option<u32> {
    let (from, to, promotion) = match mv {
        Move::Normal {
            from,
            to,
            promotion,
            ..
        } => (from, to, promotion),
        Move::EnPassant { from, to } => (from, to, None),
        Move::Castle { king, rook } => (king, castle_destination(king, rook), None),
        Move::Put { .. } => return None,
    };
    let promotion = match promotion {
        None => NO_PROMOTION,
        Some(Role::Queen) => 0,
        Some(Role::Rook) => 1,
        Some(Role::Bishop) => 2,
        Some(Role::Knight) => 3,
        Some(_) => return None,
    };
    Some(from.to_u32() | (to.to_u32() << 6) | (promotion << 12))
}

fn castle_destination(king: Square, rook: Square) -> Square {
    let file = if rook.file() > king.file() {
        ChessFile::G
    } else {
        ChessFile::C
    };
    Square::from_coords(file, king.rank())
}

