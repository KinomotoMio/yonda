//! Spare pieces: sent beside the pieces of a frame, any of them stands in for any piece that
//! is lost, so that a frame arrives whole without anything being asked for again.
//!
//! The pieces are taken as columns of numbers in the field of 256, and each spare is a sum of
//! them with factors of its own (a Cauchy matrix, which has the property that whichever rows
//! are left can be solved for as many unknowns). This is Reed and Solomon's code in the form
//! of Blömer and others, "An XOR-Based Erasure-Resilient Coding Scheme" (1995).
//!
//! A frame of more than [`GROUP`] pieces is dealt out over several groups, each with spares
//! of its own: the pieces of a group are far apart, so datagrams lost in a row are few in
//! each.

/// The most pieces, and the most spares, in one group.
const GROUP: usize = 128;
/// How long the last piece is, which is shorter than the others, goes before each spare.
pub const LENGTH: usize = 2;

const fn tables() -> ([u8; 512], [u8; 256]) {
    let (mut power, mut logarithm) = ([0u8; 512], [0u8; 256]);
    let (mut value, mut exponent) = (1u16, 0usize);
    while exponent < 255 {
        power[exponent] = value as u8;
        power[exponent + 255] = value as u8;
        logarithm[value as usize] = exponent as u8;
        value <<= 1;
        if value & 0x100 != 0 {
            value ^= 0x11D;
        }
        exponent += 1;
    }
    (power, logarithm)
}

static TABLES: ([u8; 512], [u8; 256]) = tables();

fn times(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let (power, logarithm) = &TABLES;
    power[usize::from(logarithm[usize::from(a)]) + usize::from(logarithm[usize::from(b)])]
}

/// Of anything but 0.
fn inverse(a: u8) -> u8 {
    let (power, logarithm) = &TABLES;
    power[255 - usize::from(logarithm[usize::from(a)])]
}

fn factor(spare: usize, piece: usize) -> u8 {
    // The two are never equal, as one is below GROUP and the other is not.
    inverse((GROUP + spare) as u8 ^ piece as u8)
}

/// Adds `factor` times `piece` to `sum`. A piece shorter than the sum counts as if zeros
/// followed it.
fn add(sum: &mut [u8], piece: &[u8], factor: u8) {
    let mut product = [0u8; 256];
    for (value, product) in product.iter_mut().enumerate() {
        *product = times(value as u8, factor);
    }
    for (sum, byte) in sum.iter_mut().zip(piece) {
        *sum ^= product[usize::from(*byte)];
    }
}

fn groups(pieces: usize) -> usize {
    pieces.div_ceil(GROUP).max(1)
}

/// `count` spares for `pieces`, which are all of one length but the last, which may be
/// shorter. No more than there are factors for.
pub fn make(pieces: &[&[u8]], count: usize) -> Vec<Vec<u8>> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Vec::new();
    };
    let groups = groups(pieces.len());
    (0..count.min(groups * GROUP))
        .map(|spare| {
            let mut sum = vec![0; LENGTH + first.len()];
            sum[..LENGTH].copy_from_slice(&(last.len() as u16).to_be_bytes());
            for (place, piece) in pieces.iter().skip(spare % groups).step_by(groups).enumerate() {
                add(&mut sum[LENGTH..], piece, factor(spare / groups, place));
            }
            sum
        })
        .collect()
}

/// Fills in the pieces that are missing, if `spares` (which of them each is, and what it
/// holds) are enough for all. Otherwise nothing is changed, and it returns false.
pub fn restore(pieces: &mut [Option<Vec<u8>>], spares: &[(usize, Vec<u8>)]) -> bool {
    let groups = groups(pieces.len());
    let wanting = |group: usize| -> Vec<usize> {
        let of_group = (group..pieces.len()).step_by(groups);
        of_group.filter(|&index| pieces[index].is_none()).collect()
    };
    let missing: Vec<Vec<usize>> = (0..groups).map(wanting).collect();
    let held = |group: usize| spares.iter().filter(move |(spare, _)| spare % groups == group);
    if (0..groups).any(|group| held(group).count() < missing[group].len()) {
        return false;
    }
    let Some(length) = spares.first().map(|(_, held)| held.len()) else {
        return missing.iter().all(Vec::is_empty);
    };
    let sound = |(spare, held): &(usize, Vec<u8>)| held.len() == length && spare / groups < GROUP;
    let last = pieces.len() - 1;
    let fits = |(index, piece): (usize, &Option<Vec<u8>>)| {
        let piece = piece.as_ref().map(Vec::len);
        piece.is_none_or(|piece| piece + LENGTH == length || (index == last && piece + LENGTH <= length))
    };
    if length < LENGTH || !spares.iter().all(sound) || !pieces.iter().enumerate().all(fits) {
        return false;
    }
    let last_length = usize::from(u16::from_be_bytes([spares[0].1[0], spares[0].1[1]]));
    for (group, missing) in missing.iter().enumerate() {
        // One equation for each piece to find: what a spare holds, less what is known of it.
        let mut equations: Vec<(Vec<u8>, Vec<u8>)> = held(group)
            .take(missing.len())
            .map(|(spare, held)| {
                let row = spare / groups;
                let mut rest = held[LENGTH..].to_vec();
                for (place, index) in (group..pieces.len()).step_by(groups).enumerate() {
                    if let Some(piece) = &pieces[index] {
                        add(&mut rest, piece, factor(row, place));
                    }
                }
                (missing.iter().map(|index| factor(row, index / groups)).collect(), rest)
            })
            .collect();
        for column in 0..missing.len() {
            let Some(row) = (column..equations.len()).find(|&row| equations[row].0[column] != 0) else {
                // Not with factors of this kind, unless one spare is held twice.
                return false;
            };
            equations.swap(column, row);
            let scale = inverse(equations[column].0[column]);
            let (factors, rest) = &mut equations[column];
            factors
                .iter_mut()
                .chain(rest.iter_mut())
                .for_each(|value| *value = times(*value, scale));
            let (factors, rest) = equations[column].clone();
            for (row, equation) in equations.iter_mut().enumerate() {
                let scale = equation.0[column];
                if row != column && scale != 0 {
                    add(&mut equation.0, &factors, scale);
                    add(&mut equation.1, &rest, scale);
                }
            }
        }
        for (index, (_, mut piece)) in missing.iter().zip(equations) {
            if *index == last {
                piece.truncate(last_length);
            }
            pieces[*index] = Some(piece);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(length: usize) -> Vec<u8> {
        (0..length).map(|byte| (byte * 151 + byte / 251) as u8).collect()
    }

    fn after_losing(lost: &[usize], data: &[u8], spares: &[usize], made: usize) -> Option<Vec<u8>> {
        let pieces: Vec<&[u8]> = data.chunks(100).collect();
        let made = make(&pieces, made);
        let mut left: Vec<Option<Vec<u8>>> = pieces.iter().map(|piece| Some(piece.to_vec())).collect();
        lost.iter().for_each(|&index| left[index] = None);
        let before = left.clone();
        let held: Vec<(usize, Vec<u8>)> = spares.iter().map(|&spare| (spare, made[spare].clone())).collect();
        if restore(&mut left, &held) {
            return Some(left.into_iter().flatten().flatten().collect());
        }
        assert_eq!(left, before, "nothing is changed where not all can be found");
        None
    }

    #[test]
    fn any_spares_stand_in_for_any_pieces() {
        let data = data(1950);
        for lost in [&[0][..], &[19], &[3, 19], &[0, 1, 2, 3], &[5, 11, 18, 19]] {
            for spares in [&[0, 1, 2, 3][..], &[5, 2, 4, 1]] {
                let spares = &spares[..lost.len()];
                assert_eq!(
                    after_losing(lost, &data, spares, 6).as_ref(),
                    Some(&data),
                    "{lost:?} from {spares:?}"
                );
            }
        }
        assert_eq!(after_losing(&[1, 2, 3], &data, &[0, 4], 6), None);
        assert_eq!(after_losing(&[], &data, &[], 0).as_ref(), Some(&data));
    }

    #[test]
    fn a_frame_of_one_piece_and_one_of_very_many_can_be_restored_too() {
        let one = data(40);
        assert_eq!(after_losing(&[0], &one, &[1], 2).as_ref(), Some(&one));
        // 300 pieces are three groups. Nine lost in a row are three in each.
        let many = data(29_950);
        let run: Vec<usize> = (120..129).collect();
        let spares: Vec<usize> = (0..9).collect();
        assert_eq!(after_losing(&run, &many, &spares, 9).as_ref(), Some(&many));
        // As many, but all of one group, are more than its three spares can stand in for.
        let unlucky: Vec<usize> = (0..9).map(|piece| piece * 3).collect();
        assert_eq!(after_losing(&unlucky, &many, &spares, 9), None);
    }

    #[test]
    fn what_does_not_fit_together_restores_nothing() {
        let mut pieces = vec![Some(vec![1; 10]), None];
        assert!(!restore(&mut pieces, &[(0, vec![0; 11])]), "of another length");
        assert!(!restore(&mut pieces, &[(0, vec![0])]), "too short to say anything");
        assert!(
            !restore(&mut pieces, &[(500, vec![0; 12])]),
            "more than there are factors for"
        );
        let mut pieces = vec![None, None];
        assert!(
            !restore(&mut pieces, &[(0, vec![0; 12]), (0, vec![0; 12])]),
            "one twice"
        );
    }
}
