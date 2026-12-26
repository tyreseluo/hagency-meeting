//! Native H.264 sample adaptation. Hardware output is often a sequence of
//! big-endian length-prefixed NAL units. The RTP path consumes Annex B.
use crate::ring::MAX_H264;

pub(crate) fn valid_header(byte: u8) -> bool {
    byte & 0x80 == 0 && (1..=23).contains(&(byte & 31))
}

/// Convert a four-byte AVCC access unit in place, leaving invalid input
/// untouched. Keep codec configuration (SPS/PPS) ahead of the corresponding IDR.
pub fn avcc_to_annex_b(sample: &mut [u8]) -> bool {
    if sample.is_empty() || sample.len() > MAX_H264 {
        return false;
    }
    let mut rest = &sample[..];
    while !rest.is_empty() {
        let Some((prefix, nal)) = rest.split_first_chunk::<4>() else {
            return false;
        };
        let len = u32::from_be_bytes(*prefix) as usize;
        if len == 0 || len > nal.len() || !valid_header(nal[0]) {
            return false;
        }
        rest = &nal[len..];
    }
    let mut rest = sample;
    while let Some((prefix, nal)) = rest.split_first_chunk_mut::<4>() {
        let len = u32::from_be_bytes(*prefix) as usize;
        *prefix = [0, 0, 0, 1];
        rest = &mut nal[len..];
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn length_prefixed_multinal_hardware_output() {
        let mut sample = [0, 0, 0, 2, 0x67, 5, 0, 0, 0, 3, 0x65, 9, 8];
        assert!(avcc_to_annex_b(&mut sample));
        assert_eq!(sample, [0, 0, 0, 1, 0x67, 5, 0, 0, 0, 1, 0x65, 9, 8]);
    }
    #[test]
    fn invalid_second_nal_does_not_partially_rewrite() {
        let input = [0, 0, 0, 2, 0x67, 5, 0xff, 0xff, 0xff, 0xff, 0x65];
        let mut sample = input;
        assert!(!avcc_to_annex_b(&mut sample));
        assert_eq!(sample, input);
        assert!(!avcc_to_annex_b(&mut [0, 0, 0, 0]));
        assert!(!avcc_to_annex_b(&mut [0, 0, 0, 1, 0xff]));
    }
}
