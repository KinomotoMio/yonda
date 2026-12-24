//! What is heard on the host, on its way to the client: Opus, 48 kHz, two channels, in
//! packets of 20 ms, each a packet of its own.
//!
//! A late packet is worth nothing, so none is sent again and nothing waits for one. The
//! packets are numbered by when they were captured, not by which were sent: silence is not
//! sent, and what comes after it still says where it belongs.

/// How long a packet sounds.
pub const PACKET_US: u64 = 20_000;
/// The name by which a client asks for the shape above, the only one there is.
pub const OPUS: &str = "opus";

/// 20 ms of sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundPacket {
    /// Counts 20 ms at a time, also through silence, from anywhere.
    pub number: u32,
    /// When it was captured, in microseconds on the host's clock, as a picture says it.
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

impl SoundPacket {
    /// Flags (1, none yet), stream (1), number (4), timestamp (8).
    const HEADER: usize = 14;

    /// The payload of an [`attach::FRAME_SOUND`](crate::attach::FRAME_SOUND), marked as
    /// `stream`'s, as datagrams are.
    pub fn encode(&self, stream: u8) -> Vec<u8> {
        let mut payload = Vec::with_capacity(Self::HEADER + self.data.len());
        payload.extend_from_slice(&[0, stream]);
        payload.extend_from_slice(&self.number.to_be_bytes());
        payload.extend_from_slice(&self.timestamp_us.to_be_bytes());
        payload.extend_from_slice(&self.data);
        payload
    }

    /// The stream it belongs to, and the packet.
    pub fn decode(mut payload: Vec<u8>) -> Option<(u8, Self)> {
        if payload.len() < Self::HEADER {
            return None;
        }
        let stream = payload[1];
        let number = u32::from_be_bytes(payload[2..6].try_into().ok()?);
        let timestamp_us = u64::from_be_bytes(payload[6..Self::HEADER].try_into().ok()?);
        payload.drain(..Self::HEADER);
        let packet = SoundPacket {
            number,
            timestamp_us,
            data: payload,
        };
        Some((stream, packet))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_survives_a_round_trip_with_its_stream() {
        for data in [vec![], vec![0xFC, 1, 2]] {
            let packet = SoundPacket {
                number: 0x0102_0304,
                timestamp_us: 1_234_567_890_123,
                data,
            };
            let payload = packet.encode(7);
            assert_eq!(payload[..6], [0, 7, 1, 2, 3, 4]);
            assert_eq!(SoundPacket::decode(payload), Some((7, packet)));
        }
        assert_eq!(SoundPacket::decode(vec![0; SoundPacket::HEADER - 1]), None);
    }
}
