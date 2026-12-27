use super::{CascadeMediaPacket as Packet, MediaTrackKind as Kind, MAX_FRAME};
use axum::body::Bytes;

// Version, three u8-length UTF-8 IDs, kind/codec/PT, flags, RTP header,
// optional-extension slots and the remaining encoded RTP payload.
impl Packet {
    fn valid(&self) -> bool {
        self.pt < 128
            && !self.payload.is_empty()
            && self.codec <= 5
            && (self.kind == Kind::Audio) == (self.codec < 4)
    }
    pub(super) fn encode(&self) -> Option<Bytes> {
        if !self.valid() || self.payload.len() > MAX_FRAME {
            return None;
        }
        let mut b = Vec::with_capacity(96 + self.payload.len());
        b.push(1);
        for text in [&self.meeting_code, &self.peer_id, &self.track_id] {
            if text.is_empty() {
                return None;
            }
            b.push(text.len().try_into().ok()?);
            b.extend(text.as_bytes());
        }
        let flags = u8::from(self.marker)
            | (u8::from(self.is_presentation) << 1)
            | (u8::from(self.audio_level.is_some()) << 2)
            | (u8::from(self.voice_activity.is_some()) << 3)
            | (u8::from(self.voice_activity.unwrap_or(false)) << 4)
            | (u8::from(self.video_orientation.is_some()) << 5);
        b.extend([
            match self.kind {
                Kind::Audio => 0,
                Kind::Camera => 1,
                Kind::ScreenShare => 2,
            },
            self.codec,
            self.pt,
            flags,
        ]);
        b.extend(self.seq_no.to_be_bytes());
        b.extend(self.rtp_timestamp.to_be_bytes());
        b.extend(self.ssrc.to_be_bytes());
        b.extend([
            self.audio_level.unwrap_or(0) as u8,
            self.video_orientation.unwrap_or(0),
        ]);
        b.extend_from_slice(&self.payload);
        (b.len() <= MAX_FRAME).then(|| b.into())
    }
    pub(super) fn decode(mut b: &[u8]) -> Option<Self> {
        if b.len() > MAX_FRAME || take::<1>(&mut b)? != [1] {
            return None;
        }
        let mut string = || {
            let len = take::<1>(&mut b)?[0] as usize;
            if len == 0 {
                return None;
            }
            let (id, rest) = b.split_at_checked(len)?;
            b = rest;
            Some(std::str::from_utf8(id).ok()?.to_owned())
        };
        let meeting_code = string()?;
        let peer_id = string()?;
        let track_id = string()?;
        let [kind, codec, pt, flags] = take(&mut b)?;
        let kind = match kind {
            0 => Kind::Audio,
            1 => Kind::Camera,
            2 => Kind::ScreenShare,
            _ => return None,
        };
        let seq_no = u64::from_be_bytes(take(&mut b)?);
        let rtp_timestamp = u32::from_be_bytes(take(&mut b)?);
        let ssrc = u32::from_be_bytes(take(&mut b)?);
        let [level, orientation] = take(&mut b)?;
        let p = Self {
            meeting_code,
            peer_id,
            track_id,
            kind,
            codec,
            pt,
            marker: flags & 1 != 0,
            is_presentation: flags & 2 != 0,
            seq_no,
            rtp_timestamp,
            ssrc,
            audio_level: (flags & 4 != 0).then_some(level as i8),
            voice_activity: (flags & 8 != 0).then_some(flags & 16 != 0),
            video_orientation: (flags & 32 != 0).then_some(orientation),
            payload: b.into(),
        };
        p.valid().then_some(p)
    }
}
fn take<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
    let (head, rest) = b.split_at_checked(N)?;
    *b = rest;
    head.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_or_oversized_frames_are_rejected() {
        let mut packet = Packet {
            meeting_code: "123456789".into(),
            peer_id: "owner".into(),
            track_id: "v".into(),
            kind: Kind::Camera,
            codec: 4,
            pt: 96,
            marker: false,
            seq_no: 1,
            rtp_timestamp: 0,
            ssrc: 0,
            audio_level: None,
            voice_activity: None,
            video_orientation: None,
            is_presentation: false,
            payload: vec![42].into(),
        };
        let encoded = packet.encode().unwrap();
        assert_eq!(Packet::decode(&encoded).as_ref(), Some(&packet));
        for len in 0..encoded.len() {
            assert!(Packet::decode(&encoded[..len]).is_none());
        }
        packet.codec = 0;
        assert!(packet.encode().is_none());
        packet.kind = Kind::Audio;
        packet.payload = vec![0; MAX_FRAME].into();
        assert!(packet.encode().is_none());
        assert!(Packet::decode(&vec![1; MAX_FRAME + 1]).is_none());
    }
}
