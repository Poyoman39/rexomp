//! Op ids: ULID-like `<48-bit ms><80-bit random>`, ordered per client and causally across clients (§12.5).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const RANDOM_BITS: u32 = 80;
const RANDOM_MASK: u128 = (1 << RANDOM_BITS) - 1;
const LEN: usize = 26;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct OpId(u128);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid op id {0:?}")]
pub struct InvalidOpId(pub String);

impl OpId {
    /// The id for `now_ms` and `random`, raised above `floor`: the larger of this client's previous
    /// id and every pending id it saw, so an op made after seeing another always sorts after it.
    pub fn next(now_ms: u64, random: u128, floor: Option<OpId>) -> OpId {
        let millis = u128::from(now_ms) & ((1 << 48) - 1);
        let candidate = OpId((millis << RANDOM_BITS) | (random & RANDOM_MASK));
        match floor {
            Some(floor) if floor >= candidate => OpId(floor.0.saturating_add(1)),
            _ => candidate,
        }
    }

    pub fn millis(self) -> u64 {
        u64::try_from(self.0 >> RANDOM_BITS).unwrap_or(u64::MAX)
    }
}

impl fmt::Display for OpId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = [0u8; LEN];
        for (index, slot) in out.iter_mut().enumerate() {
            let shift = 5 * (LEN - 1 - index);
            *slot = ALPHABET[((self.0 >> shift) & 0x1f) as usize];
        }
        f.write_str(std::str::from_utf8(&out).map_err(|_| fmt::Error)?)
    }
}

impl FromStr for OpId {
    type Err = InvalidOpId;

    fn from_str(text: &str) -> Result<OpId, InvalidOpId> {
        let invalid = || InvalidOpId(text.to_owned());
        // 26 base32 digits hold 130 bits; the first digit carries only the top 3 bits of 128.
        if text.len() != LEN || !matches!(text.as_bytes()[0], b'0'..=b'7') {
            return Err(invalid());
        }
        text.bytes()
            .try_fold(0u128, |value, byte| {
                let digit = ALPHABET
                    .iter()
                    .position(|c| *c == byte)
                    .ok_or_else(invalid)?;
                Ok((value << 5) | digit as u128)
            })
            .map(OpId)
    }
}

impl Serialize for OpId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for OpId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<OpId, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::OpId;

    #[test]
    fn text_round_trips_and_sorts_like_the_number() {
        let low = OpId::next(1, 5, None);
        let high = OpId::next(u64::MAX, u128::MAX, None);
        for id in [low, high, OpId::next(1_764_547_200_000, 0xdead_beef, None)] {
            assert_eq!(id.to_string().parse::<OpId>(), Ok(id));
        }
        assert!(low.to_string() < high.to_string());
    }

    #[test]
    fn rejects_malformed_text() {
        for text in [
            "",
            "0",
            "8ZZZZZZZZZZZZZZZZZZZZZZZZZ",
            "0000000000000000000000000I",
        ] {
            assert!(text.parse::<OpId>().is_err(), "{text}");
        }
    }

    #[test]
    fn next_is_above_the_floor_even_with_a_clock_behind() {
        let seen = OpId::next(2_000, 0, None);
        let next = OpId::next(1_000, u128::MAX, Some(seen));
        assert!(next > seen);
        assert_eq!(OpId::next(3_000, 7, Some(seen)).millis(), 3_000);
    }
}
