//! Video and sound carried in datagrams, for a path that delivers them without holding one up for
//! another: a frame is cut into pieces that each fit one datagram, and put together again
//! from whichever pieces arrive.
//!
//! A piece that is lost is not sent again. A frame can be sent with spare pieces (see
//! [`spare`](crate::spare)), and is whole as soon as as many datagrams of it arrived as it
//! has pieces. With more lost than that, the frame is gone, and so are the
//! frames after it that build on it, until the next keyframe or the next frame that mends
//! (one built only on frames the receiver said it decoded): the receiver says so, and the
//! sender is asked for one. The receiver also says how much of such a frame did arrive,
//! which is what tells a path that drops a packet here and there from one that drops them
//! in runs, and so what would mend it.
//!
//! A packet of sound fits one datagram, which can carry the packets before it again
//! ([`split_sound`]). It takes no place among the frames, or they would look lost.

use std::collections::BTreeMap;

use crate::attach::VideoFrame;
use crate::sound::{PACKET_US, SoundPacket};
use crate::spare;

/// Sequence number (4), timestamp (8), flags (1), stream (1), index of this piece (2), pieces
/// in all (2).
pub const HEADER: usize = 18;
const KEYFRAME: u8 = 1;
/// The datagram carries nothing: it is one of a probe (see [`padding`]).
const PROBE: u8 = 2;
/// The frame mends (see [`VideoFrame::mends`]).
const MENDS: u8 = 4;
/// The datagram is a spare: its index counts on from the pieces, which a receiver that does
/// not know of spares takes for one to pass over.
const SPARE: u8 = 8;
/// The datagram carries sound (see [`split_sound`]).
const SOUND: u8 = 16;
/// Frames still being put together. Pieces of more than this many at once means the oldest
/// will never be whole.
const MOST_PARTIAL: usize = 8;
/// Frames of which nothing arrived are said to be missing one by one up to this many in a
/// row. More than that is a hold-up, not a loss.
const MOST_GONE: usize = 64;
/// Runs of missing pieces said of one frame. A frame with more is in shreds, and how many
/// of its pieces arrived says as much.
pub const MOST_GAPS: usize = 16;

/// Cuts `frame` into datagrams of at most `most` bytes. `sequence` counts frames, one up
/// from the frame sent before. `stream` says which opened window the frame belongs to (see
/// `ServerMessage::Opened`): datagrams and the message announcing a window travel apart, and
/// either may get there first. Empty when `most` leaves no room, or the frame would take
/// more pieces than can be counted.
pub fn split(sequence: u32, stream: u8, frame: &VideoFrame, most: usize) -> Vec<Vec<u8>> {
    split_with_spares(sequence, stream, frame, most, |_| 0).0
}

/// The same, followed by as many spares as `spares` says for a frame of so many pieces. Also
/// returns how many of the datagrams are spares.
pub fn split_with_spares(
    sequence: u32,
    stream: u8,
    frame: &VideoFrame,
    most: usize,
    spares: impl Fn(usize) -> usize,
) -> (Vec<Vec<u8>>, usize) {
    // A spare says how long the last piece is as well, so the pieces leave room for that.
    let shorter = most.saturating_sub(HEADER + spare::LENGTH);
    let spares = match frame.data.len().div_ceil(shorter.max(1)) {
        0 => 0,
        pieces => spares(pieces),
    };
    let most = if spares > 0 { most - spare::LENGTH } else { most };
    let Some(room) = most.checked_sub(HEADER).filter(|&room| room > 0) else {
        return (Vec::new(), 0);
    };
    let pieces: Vec<&[u8]> = if frame.data.is_empty() {
        vec![&[]]
    } else {
        frame.data.chunks(room).collect()
    };
    let (Ok(count), Ok(_)) = (u16::try_from(pieces.len()), u16::try_from(pieces.len() + spares)) else {
        return (Vec::new(), 0);
    };
    let spares = spare::make(&pieces, spares);
    let flags = if frame.keyframe { KEYFRAME } else { 0 } | if frame.mends { MENDS } else { 0 };
    let datagram = |index: usize, flags: u8, body: &[u8]| {
        let mut datagram = Vec::with_capacity(HEADER + body.len());
        datagram.extend_from_slice(&sequence.to_be_bytes());
        datagram.extend_from_slice(&frame.timestamp_us.to_be_bytes());
        datagram.push(flags);
        datagram.push(stream);
        datagram.extend_from_slice(&(index as u16).to_be_bytes());
        datagram.extend_from_slice(&count.to_be_bytes());
        datagram.extend_from_slice(body);
        datagram
    };
    let first = pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| datagram(index, flags, piece));
    let after = spares.iter().enumerate();
    let after = after.map(|(spare, body)| datagram(pieces.len() + spare, flags | SPARE, body));
    (first.chain(after).collect(), spares.len())
}

/// A datagram that carries nothing, `bytes` long with its header: the `index`th of probe
/// `cluster`, sent to find out how fast the path delivers what is sent faster than the
/// video is. It says it has no pieces, which a receiver that does not know of probes
/// takes for a datagram to pass over.
pub fn padding(cluster: u32, stream: u8, index: u16, bytes: usize) -> Vec<u8> {
    let mut datagram = Vec::with_capacity(bytes.max(HEADER));
    datagram.extend_from_slice(&cluster.to_be_bytes());
    datagram.extend_from_slice(&0u64.to_be_bytes());
    datagram.push(PROBE);
    datagram.push(stream);
    datagram.extend_from_slice(&index.to_be_bytes());
    datagram.extend_from_slice(&0u16.to_be_bytes());
    datagram.resize(bytes.max(HEADER), 0);
    datagram
}

/// A datagram of sound: the last of `packets`, and before it as many of those just before it
/// in time as fit in `most` bytes. Their numbers have to follow each other; those before a
/// gap are left out. `None` if not even the last one fits.
///
/// The header is a frame's: the sequence number and timestamp are the last packet's, the
/// index says how many there are, and there are no pieces, which a receiver that does not
/// know of sound takes for a datagram to pass over. Each packet follows with its length (2),
/// the last one first.
pub fn split_sound(stream: u8, packets: &[SoundPacket], most: usize) -> Option<Vec<u8>> {
    let last = packets.last()?;
    let mut datagram = Vec::with_capacity(most);
    datagram.extend_from_slice(&last.number.to_be_bytes());
    datagram.extend_from_slice(&last.timestamp_us.to_be_bytes());
    datagram.extend_from_slice(&[SOUND, stream]);
    datagram.extend_from_slice(&[0; 4]);
    let mut count = 0u16;
    for packet in packets.iter().rev() {
        let length = u16::try_from(packet.data.len()).ok();
        let Some(length) = length.filter(|_| datagram.len() + 2 + packet.data.len() <= most) else {
            break;
        };
        if packet.number.checked_add(u32::from(count)) != Some(last.number) {
            break;
        }
        datagram.extend_from_slice(&length.to_be_bytes());
        datagram.extend_from_slice(&packet.data);
        count += 1;
    }
    datagram[14..16].copy_from_slice(&count.to_be_bytes());
    (count > 0).then_some(datagram)
}

/// The packets in the body of such a datagram, in the order they were captured. None if it
/// ends too early.
fn sound(number: u32, timestamp_us: u64, count: usize, mut body: &[u8]) -> Option<Vec<SoundPacket>> {
    let mut packets = Vec::new();
    for back in 0..count as u32 {
        let (length, rest) = body.split_first_chunk::<2>()?;
        let (data, rest) = rest.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
        body = rest;
        packets.push(SoundPacket {
            number: number.checked_sub(back)?,
            timestamp_us: timestamp_us.saturating_sub(u64::from(back) * PACKET_US),
            data: data.to_vec(),
        });
    }
    packets.reverse();
    Some(packets)
}

/// What putting a datagram in place led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival {
    /// A whole frame that can be decoded: a keyframe, or one that follows what was passed on.
    Frame { stream: u8, frame: VideoFrame },
    /// A whole frame that builds on one that never arrived. It got here, which the sender
    /// wants to know, but there is nothing to show.
    Unusable { stream: u8, timestamp_us: u64 },
    /// Frames are missing, and nothing can be shown until a keyframe comes.
    Missing,
    /// A frame that will not be whole any more: `received` of its `pieces` arrived. Both
    /// are 0, and nothing is known of it, when none of it did. `gaps` is which pieces did
    /// not: each run of them as the first and how many, the first [`MOST_GAPS`] runs. A
    /// frame's pieces are sent one after the other, so a run is datagrams lost in a row.
    Incomplete {
        timestamp_us: Option<u64>,
        received: u16,
        pieces: u16,
        gaps: Vec<(u16, u16)>,
    },
    /// A datagram of a probe arrived: the `index`th of `cluster`. When, is for whoever
    /// took it off the connection to say.
    Probe { stream: u8, cluster: u32, index: u16 },
    /// Sound arrived, in the order it was captured. Some of it may have come before.
    Sound { stream: u8, packets: Vec<SoundPacket> },
}

struct Partial {
    stream: u8,
    timestamp_us: u64,
    keyframe: bool,
    mends: bool,
    pieces: Vec<Option<Vec<u8>>>,
    missing: usize,
    /// Which spare each is, and what it holds.
    spares: Vec<(usize, Vec<u8>)>,
}

impl Partial {
    /// What is said of it when it is given up on.
    fn incomplete(&self) -> Arrival {
        let mut gaps: Vec<(u16, u16)> = Vec::new();
        for (index, piece) in self.pieces.iter().enumerate() {
            if piece.is_some() {
                continue;
            }
            let full = gaps.len() == MOST_GAPS;
            match gaps.last_mut() {
                Some((first, count)) if usize::from(*first) + usize::from(*count) == index => *count += 1,
                _ if full => break,
                _ => gaps.push((index as u16, 1)),
            }
        }
        Arrival::Incomplete {
            timestamp_us: Some(self.timestamp_us),
            received: (self.pieces.len() - self.missing) as u16,
            pieces: self.pieces.len() as u16,
            gaps,
        }
    }
}

/// Puts frames together from datagrams, in whatever order they come.
#[derive(Default)]
pub struct Assembler {
    partial: BTreeMap<u32, Partial>,
    /// The sequence number of the last frame that arrived whole.
    last: Option<u32>,
    /// Whether what arrived last could be shown: if not, only a keyframe can be.
    broken: bool,
    /// Frames given up on, and said to be, before a later one arrived whole.
    let_go: Vec<u32>,
}

impl Assembler {
    pub fn new() -> Self {
        Assembler {
            broken: true,
            ..Default::default()
        }
    }

    pub fn push(&mut self, datagram: &[u8]) -> Vec<Arrival> {
        if datagram.len() < HEADER {
            return Vec::new();
        }
        let sequence = u32::from_be_bytes(datagram[0..4].try_into().unwrap());
        let timestamp_us = u64::from_be_bytes(datagram[4..12].try_into().unwrap());
        let keyframe = datagram[12] & KEYFRAME != 0;
        let mends = datagram[12] & MENDS != 0;
        let stream = datagram[13];
        let index = usize::from(u16::from_be_bytes(datagram[14..16].try_into().unwrap()));
        let count = usize::from(u16::from_be_bytes(datagram[16..18].try_into().unwrap()));
        if count == 0 && datagram[12] & PROBE != 0 {
            return vec![Arrival::Probe {
                stream,
                cluster: sequence,
                index: index as u16,
            }];
        }
        if count == 0 && datagram[12] & SOUND != 0 {
            let packets = sound(sequence, timestamp_us, index, &datagram[HEADER..]).unwrap_or_default();
            if packets.is_empty() {
                return Vec::new();
            }
            return vec![Arrival::Sound { stream, packets }];
        }
        let spare = datagram[12] & SPARE != 0;
        if count == 0 || spare != (index >= count) || self.last.is_some_and(|last| sequence <= last) {
            return Vec::new();
        }
        let partial = self.partial.entry(sequence).or_insert_with(|| Partial {
            stream,
            timestamp_us,
            keyframe,
            mends,
            pieces: vec![None; count],
            missing: count,
            spares: Vec::new(),
        });
        if partial.pieces.len() != count {
            return Vec::new();
        }
        let body = datagram[HEADER..].to_vec();
        if let Some(spare) = index.checked_sub(count) {
            if partial.spares.iter().any(|(held, _)| *held == spare) {
                return Vec::new();
            }
            partial.spares.push((spare, body));
        } else if partial.pieces[index].is_none() {
            partial.pieces[index] = Some(body);
            partial.missing -= 1;
        } else {
            return Vec::new();
        }
        let whole = partial.missing == 0
            || partial.missing <= partial.spares.len() && spare::restore(&mut partial.pieces, &partial.spares);
        if !whole {
            let mut arrivals = Vec::new();
            while self.partial.len() > MOST_PARTIAL {
                if let Some((sequence, partial)) = self.partial.pop_first() {
                    arrivals.push(partial.incomplete());
                    self.let_go.push(sequence);
                }
            }
            return arrivals;
        }

        // Whole. Anything older that is not will not be shown after this one, so it is let
        // go, and said to be: what there was of it, or that there was nothing.
        let partial = self.partial.remove(&sequence).unwrap();
        let newer = self.partial.split_off(&sequence);
        let older = std::mem::replace(&mut self.partial, newer);
        let mut arrivals: Vec<Arrival> = match self.last {
            Some(last) => (last + 1..sequence)
                .filter(|between| !self.let_go.contains(between))
                .take(MOST_GONE)
                .map(|between| {
                    older.get(&between).map_or(
                        Arrival::Incomplete {
                            timestamp_us: None,
                            received: 0,
                            pieces: 0,
                            gaps: Vec::new(),
                        },
                        Partial::incomplete,
                    )
                })
                .collect(),
            // Nothing has arrived whole yet, so how many came before is not known.
            None => older.values().map(Partial::incomplete).collect(),
        };
        self.let_go.clear();
        let follows = self.last.is_some_and(|last| sequence == last + 1);
        self.last = Some(sequence);
        // A frame that mends builds on frames this side said it decoded, whatever was lost
        // since: it can be gone on from as a keyframe can.
        if partial.keyframe || partial.mends || (follows && !self.broken) {
            self.broken = false;
            let data = partial.pieces.into_iter().flatten().flatten().collect();
            let frame = VideoFrame {
                keyframe: partial.keyframe,
                mends: partial.mends,
                timestamp_us: partial.timestamp_us,
                data,
            };
            arrivals.push(Arrival::Frame {
                stream: partial.stream,
                frame,
            });
            return arrivals;
        }
        self.broken = true;
        arrivals.extend([
            Arrival::Missing,
            Arrival::Unusable {
                stream: partial.stream,
                timestamp_us: partial.timestamp_us,
            },
        ]);
        arrivals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_datagram_that_carries_nothing_says_which_of_a_probe_it_is() {
        let datagram = padding(7, 9, 3, 500);
        assert_eq!(datagram.len(), 500);
        assert_eq!(padding(7, 9, 3, 1).len(), HEADER);
        let mut assembler = Assembler::new();
        assert_eq!(
            assembler.push(&datagram),
            [Arrival::Probe {
                stream: 9,
                cluster: 7,
                index: 3
            }]
        );
        // It disturbs nothing: a frame is put together around it as before.
        let pieces = split(1, 9, &frame(true, 1, 3000), 1200);
        assert_eq!(assembler.push(&pieces[0]), []);
        assert_eq!(
            assembler.push(&datagram),
            [Arrival::Probe {
                stream: 9,
                cluster: 7,
                index: 3
            }]
        );
        assert_eq!(assembler.push(&pieces[1]), []);
        assert!(matches!(assembler.push(&pieces[2])[..], [Arrival::Frame { .. }]));
        // What a receiver from before probes goes by: no pieces, so nothing to do.
        assert_eq!(u16::from_be_bytes([datagram[16], datagram[17]]), 0);
    }

    fn packet(number: u32, size: usize) -> SoundPacket {
        SoundPacket {
            number,
            timestamp_us: 1_000_000 + u64::from(number) * PACKET_US,
            data: vec![number as u8; size],
        }
    }

    #[test]
    fn sound_comes_with_the_packet_before_it_and_disturbs_no_frame() {
        let mut assembler = Assembler::new();
        let (before, last) = (packet(41, 200), packet(42, 240));
        let datagram = split_sound(9, &[before.clone(), last.clone()], 1200).unwrap();
        assert_eq!(datagram.len(), HEADER + 2 + 200 + 2 + 240);
        // What version 0.2.0 goes by: no pieces, and not a probe.
        assert_eq!((datagram[12] & PROBE, &datagram[16..18]), (0, &[0, 0][..]));
        let both = [Arrival::Sound {
            stream: 9,
            packets: vec![before.clone(), last.clone()],
        }];
        let key = frame(true, 1, 3000);
        let pieces = split(50, 9, &key, 1200);
        assert_eq!(assembler.push(&pieces[0]), []);
        assert_eq!(assembler.push(&datagram), both);
        assert_eq!(assembler.push(&pieces[1]), []);
        assert_eq!(assembler.push(&pieces[2]), [Arrival::Frame { stream: 9, frame: key }]);
        // Its number is lower than the frame's by now, and higher the next time.
        assert_eq!(assembler.push(&datagram), both);
        let later = split_sound(9, &[packet(90, 1)], 1200).unwrap();
        assert!(matches!(assembler.push(&later)[..], [Arrival::Sound { .. }]));
        let next = frame(false, 2, 10);
        assert_eq!(
            all(&mut assembler, &split(51, 9, &next, 1200)),
            [Arrival::Frame { stream: 9, frame: next }]
        );

        // The earlier one is left out where both do not fit, or it is not the one before.
        let alone = split_sound(9, std::slice::from_ref(&last), 1200);
        assert_eq!(split_sound(9, &[before, last.clone()], 400), alone);
        assert_eq!(split_sound(9, &[packet(40, 200), last.clone()], 1200), alone);
        assert_eq!(split_sound(9, &[last], 100), None);
        assert_eq!(split_sound(9, &[], 1200), None);
    }

    #[test]
    fn sound_that_is_cut_off_or_counts_wrong_is_ignored() {
        let mut assembler = Assembler::new();
        let datagram = split_sound(9, &[packet(0, 30), packet(1, 30)], 1200).unwrap();
        for length in 0..datagram.len() {
            assert_eq!(assembler.push(&datagram[..length]), [], "{length}");
        }
        for count in [0u16, 3, u16::MAX] {
            let mut wrong = datagram.clone();
            wrong[14..16].copy_from_slice(&count.to_be_bytes());
            assert_eq!(assembler.push(&wrong), [], "{count}");
        }
        // More of them than there are numbers.
        let mut wrong = datagram;
        wrong[..4].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(assembler.push(&wrong), []);
    }

    fn frame(keyframe: bool, number: u64, size: usize) -> VideoFrame {
        VideoFrame {
            keyframe,
            mends: false,
            timestamp_us: number,
            data: (0..size).map(|byte| (byte as u64 * 31 + number) as u8).collect(),
        }
    }

    fn all(assembler: &mut Assembler, datagrams: &[Vec<u8>]) -> Vec<Arrival> {
        datagrams.iter().flat_map(|datagram| assembler.push(datagram)).collect()
    }

    #[test]
    fn a_frame_cut_up_comes_back_together_in_any_order() {
        let sent = frame(true, 7, 5000);
        let mut datagrams = split(1, 3, &sent, 1200);
        assert_eq!(datagrams.len(), 5);
        assert!(datagrams.iter().all(|datagram| datagram.len() <= 1200));
        datagrams.reverse();
        datagrams.push(datagrams[0].clone()); // one comes twice
        assert_eq!(
            all(&mut Assembler::new(), &datagrams),
            [Arrival::Frame { stream: 3, frame: sent }]
        );

        let empty = frame(true, 8, 0);
        assert_eq!(
            all(&mut Assembler::new(), &split(1, 3, &empty, 1200)),
            [Arrival::Frame {
                stream: 3,
                frame: empty
            }]
        );
        assert!(
            split(1, 3, &frame(true, 9, 10), HEADER).is_empty(),
            "no room for anything"
        );
    }

    #[test]
    fn nothing_is_shown_before_a_keyframe() {
        let mut assembler = Assembler::new();
        assert_eq!(
            all(&mut assembler, &split(4, 3, &frame(false, 40, 100), 1200)),
            [
                Arrival::Missing,
                Arrival::Unusable {
                    stream: 3,
                    timestamp_us: 40
                }
            ]
        );
        let key = frame(true, 50, 3000);
        assert_eq!(
            all(&mut assembler, &split(5, 3, &key, 1200)),
            [Arrival::Frame { stream: 3, frame: key }]
        );
        let next = frame(false, 60, 100);
        assert_eq!(
            all(&mut assembler, &split(6, 3, &next, 1200)),
            [Arrival::Frame { stream: 3, frame: next }]
        );
    }

    #[test]
    fn a_lost_piece_costs_the_frames_that_build_on_it_until_a_keyframe() {
        let mut assembler = Assembler::new();
        let key = frame(true, 1, 3000);
        assert_eq!(
            all(&mut assembler, &split(1, 3, &key, 1200)),
            [Arrival::Frame { stream: 3, frame: key }]
        );

        // One piece of frame 2 never arrives.
        let lost = split(2, 3, &frame(false, 2, 3000), 1200);
        assert_eq!(all(&mut assembler, &lost[1..]), []);
        assert_eq!(
            all(&mut assembler, &split(3, 3, &frame(false, 3, 500), 1200)),
            [
                // How much of it did arrive is said, once it is given up on.
                Arrival::Incomplete {
                    timestamp_us: Some(2),
                    received: 2,
                    pieces: 3,
                    gaps: vec![(0, 1)],
                },
                Arrival::Missing,
                Arrival::Unusable {
                    stream: 3,
                    timestamp_us: 3
                }
            ]
        );
        // The piece turning up now is of no use to anyone.
        assert_eq!(all(&mut assembler, &lost[..1]), []);
        assert_eq!(
            all(&mut assembler, &split(4, 3, &frame(false, 4, 500), 1200)),
            [
                Arrival::Missing,
                Arrival::Unusable {
                    stream: 3,
                    timestamp_us: 4
                }
            ],
            "it follows frame 3, but frame 3 could not be shown"
        );
        let key = frame(true, 5, 3000);
        assert_eq!(
            all(&mut assembler, &split(5, 3, &key, 1200)),
            [Arrival::Frame { stream: 3, frame: key }]
        );
        let next = frame(false, 6, 500);
        assert_eq!(
            all(&mut assembler, &split(6, 3, &next, 1200)),
            [Arrival::Frame { stream: 3, frame: next }]
        );
    }

    #[test]
    fn what_did_not_arrive_whole_is_said_once_with_how_much_of_it_came() {
        let incomplete = |timestamp_us, received, pieces, gaps: &[(u16, u16)]| Arrival::Incomplete {
            timestamp_us,
            received,
            pieces,
            gaps: gaps.to_vec(),
        };
        let mut assembler = Assembler::new();
        let key = frame(true, 1, 3000);
        all(&mut assembler, &split(1, 3, &key, 1200));

        // Frame 2 loses two pieces of four, nothing of frame 3 arrives, frame 4 loses one of
        // two; frame 5, a keyframe, arrives whole.
        assert_eq!(all(&mut assembler, &split(2, 3, &frame(false, 2, 4000), 1200)[..2]), []);
        assert_eq!(all(&mut assembler, &split(4, 3, &frame(false, 4, 2000), 1200)[1..]), []);
        let key = frame(true, 5, 3000);
        assert_eq!(
            all(&mut assembler, &split(5, 3, &key, 1200)),
            [
                incomplete(Some(2), 2, 4, &[(2, 2)]),
                incomplete(None, 0, 0, &[]),
                incomplete(Some(4), 1, 2, &[(0, 1)]),
                Arrival::Frame { stream: 3, frame: key }
            ]
        );

        // More frames at once than are kept waiting for their pieces: the oldest is given
        // up on then, and not said to be missing again when one arrives whole.
        let mut said = Vec::new();
        for sequence in 6..6 + MOST_PARTIAL as u32 + 1 {
            let pieces = split(sequence, 3, &frame(false, u64::from(sequence), 2000), 1200);
            said.extend(all(&mut assembler, &pieces[..1]));
        }
        assert_eq!(said, [incomplete(Some(6), 1, 2, &[(1, 1)])]);
        let last = 6 + MOST_PARTIAL as u32 + 1;
        let said = all(&mut assembler, &split(last, 3, &frame(true, 99, 100), 1200));
        assert_eq!(said.len(), MOST_PARTIAL + 1);
        assert_eq!(said[0], incomplete(Some(7), 1, 2, &[(1, 1)]));
        assert!(matches!(said.last(), Some(Arrival::Frame { .. })));
        assert!(!said.contains(&incomplete(Some(6), 1, 2, &[(1, 1)])) && !said.contains(&incomplete(None, 0, 0, &[])));
    }

    #[test]
    fn after_a_loss_a_frame_that_mends_is_gone_on_from_as_a_keyframe_is() {
        let mut assembler = Assembler::new();
        all(&mut assembler, &split(1, 3, &frame(true, 1, 100), 1200));
        // Frame 2 is lost whole. Frame 3 builds on it and is no use; frame 4 says it mends.
        assert_eq!(
            all(&mut assembler, &split(3, 3, &frame(false, 3, 100), 1200)),
            [
                Arrival::Incomplete {
                    timestamp_us: None,
                    received: 0,
                    pieces: 0,
                    gaps: Vec::new(),
                },
                Arrival::Missing,
                Arrival::Unusable {
                    stream: 3,
                    timestamp_us: 3
                }
            ]
        );
        let mending = VideoFrame {
            mends: true,
            ..frame(false, 4, 3000)
        };
        assert_eq!(
            all(&mut assembler, &split(4, 3, &mending, 1200)),
            [Arrival::Frame {
                stream: 3,
                frame: mending
            }]
        );
        // And what follows it builds on it.
        let next = frame(false, 5, 100);
        assert_eq!(
            all(&mut assembler, &split(5, 3, &next, 1200)),
            [Arrival::Frame { stream: 3, frame: next }]
        );
    }

    #[test]
    fn which_pieces_did_not_arrive_is_said_in_runs() {
        let gaps_of = |arrive: &dyn Fn(usize) -> bool, pieces: usize| {
            let mut assembler = Assembler::new();
            all(&mut assembler, &split(1, 3, &frame(true, 1, 100), 1200));
            let sent = split(2, 3, &frame(false, 2, pieces * 1000), 1000 + HEADER);
            assert_eq!(sent.len(), pieces);
            let arrived: Vec<Vec<u8>> = sent
                .into_iter()
                .enumerate()
                .filter(|(index, _)| arrive(*index))
                .map(|(_, piece)| piece)
                .collect();
            all(&mut assembler, &arrived);
            match all(&mut assembler, &split(3, 3, &frame(true, 3, 100), 1200)).remove(0) {
                Arrival::Incomplete { gaps, .. } => gaps,
                other => panic!("expected the frame to be given up on, got {other:?}"),
            }
        };
        // Three in a row from the fourth, the tenth alone, and the last two.
        let lost = [3, 4, 5, 9, 18, 19];
        assert_eq!(gaps_of(&|index| !lost.contains(&index), 20), [(3, 3), (9, 1), (18, 2)]);
        // Every other piece: the first runs are said, and no more than that many.
        let gaps = gaps_of(&|index| index % 2 == 0, 60);
        assert_eq!(gaps.len(), MOST_GAPS);
        assert_eq!(gaps[..2], [(1, 1), (3, 1)]);
    }

    #[test]
    fn what_is_not_a_piece_of_a_frame_is_ignored() {
        let mut assembler = Assembler::new();
        assert_eq!(assembler.push(&[1, 2, 3]), []);
        let mut datagram = split(1, 3, &frame(true, 1, 10), 1200).remove(0);
        datagram[14..16].copy_from_slice(&9u16.to_be_bytes()); // piece 9 of 1
        assert_eq!(assembler.push(&datagram), []);
    }

    #[test]
    fn a_frame_sent_with_spares_is_whole_once_enough_of_it_is_there() {
        let sent = frame(true, 7, 5000);
        let (datagrams, spares) = split_with_spares(1, 3, &sent, 1200, |pieces| {
            assert_eq!(pieces, 5);
            2
        });
        assert_eq!((datagrams.len(), spares), (7, 2));
        assert!(datagrams.iter().all(|datagram| datagram.len() <= 1200));
        let whole = [Arrival::Frame {
            stream: 3,
            frame: sent.clone(),
        }];
        // Any two of the seven may be lost, and in any order the rest may come.
        for (one, other) in (0..7).flat_map(|one| (0..one).map(move |other| (one, other))) {
            let mut left = datagrams.clone();
            left.remove(one);
            left.remove(other);
            assert_eq!(all(&mut Assembler::new(), &left), whole, "without {one} and {other}");
            left.reverse();
            assert_eq!(all(&mut Assembler::new(), &left), whole, "without {one} and {other}");
        }
        // With three lost it is not whole, and what is said of it counts its pieces alone.
        let mut assembler = Assembler::new();
        assert_eq!(all(&mut assembler, &datagrams[3..]), []);
        let next = split(2, 3, &frame(true, 8, 10), 1200);
        let gaps = vec![(0, 3)];
        assert_eq!(
            all(&mut assembler, &next)[0],
            Arrival::Incomplete {
                timestamp_us: Some(7),
                received: 2,
                pieces: 5,
                gaps
            }
        );
        // A receiver from before spares goes by the index alone, and passes over them.
        for (index, datagram) in datagrams.iter().enumerate() {
            let said = u16::from_be_bytes([datagram[14], datagram[15]]);
            assert_eq!((usize::from(said), datagram[17]), (index, 5));
        }
    }
}
