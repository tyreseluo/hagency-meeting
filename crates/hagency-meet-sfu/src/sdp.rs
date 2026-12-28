use fluxrtc_proto::{CodecKind as Codec, QualityLayer as Quality};
use fluxrtc_transport::str0m::media::{Mid, Rid};
use hagency_meet_proto::{MediaTrackKind as Kind, VideoQualityLayer as Layer};
use std::collections::{HashMap, HashSet};

pub(super) fn prefer_g722(sdp: &str) -> String {
    let mut result = String::with_capacity(sdp.len());
    for line in sdp.lines() {
        if line.starts_with("m=audio ") {
            let mut fields: Vec<_> = line.split_ascii_whitespace().collect();
            if let Some(i) = fields.iter().skip(3).position(|v| *v == "9") {
                fields[3..=3 + i].rotate_right(1);
            }
            result.push_str(&fields.join(" "));
        } else {
            result.push_str(line);
        }
        result.push_str("\r\n");
    }
    result
}

// PT assignments are scoped to a media section. Keep each H.264 profile
// next to its RTX PT, preserving profile order and all fallback codecs.
pub(super) fn prefer_h264(sdp: &str) -> String {
    let lines: Vec<_> = sdp.split_inclusive('\n').collect();
    let mut result = String::with_capacity(sdp.len());
    for (index, &line) in lines.iter().enumerate() {
        if !line.starts_with("m=video ") {
            result.push_str(line);
            continue;
        }
        let mut h264 = HashSet::new();
        let mut apt = HashMap::new();
        for attr in lines[index + 1..]
            .iter()
            .take_while(|l| !l.starts_with("m="))
        {
            if let Some(map) = attr.strip_prefix("a=rtpmap:") {
                let mut fields = map.split_ascii_whitespace();
                if let (Some(pt), Some(codec)) = (fields.next(), fields.next()) {
                    if codec.eq_ignore_ascii_case("H264/90000") {
                        h264.insert(pt);
                    }
                }
            } else if let Some((pt, params)) = attr
                .strip_prefix("a=fmtp:")
                .and_then(|s| s.split_once(char::is_whitespace))
            {
                for (key, value) in params.split(';').filter_map(|p| p.split_once('=')) {
                    if key.trim().eq_ignore_ascii_case("apt") {
                        apt.insert(pt, value.trim());
                    }
                }
            }
        }
        let mut fields: Vec<_> = line.split_ascii_whitespace().collect();
        if h264.is_empty() || fields.len() < 4 {
            result.push_str(line);
            continue;
        }
        let order: HashMap<_, _> = fields[3..]
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, pt)| h264.contains(pt))
            .map(|(i, pt)| (pt, i))
            .collect();
        fields[3..].sort_by_key(|pt| {
            let primary = apt.get(pt).unwrap_or(pt);
            match order.get(primary) {
                Some(&rank) => (rank, primary != pt),
                None => (usize::MAX, false),
            }
        });
        result.push_str(&fields.join(" "));
        result.push_str(&line[line.trim_end_matches(['\r', '\n']).len()..]);
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TrackInfo {
    pub mid: Mid,
    pub kind: Kind,
    pub is_screen_audio: bool,
    pub codecs: Vec<Codec>,
    pub(super) rids: Vec<Rid>,
}
impl TrackInfo {
    pub fn simulcast(&self) -> bool {
        self.rids.len() > 1
    }
    pub fn needs_g722(&self) -> bool {
        self.codecs.contains(&Codec::G722) && !self.codecs.contains(&Codec::Opus)
    }
    pub fn rid(&self, layer: Layer) -> Option<Rid> {
        let (conventional, index) = match layer {
            Layer::Low => (["q", "low"], 0),
            Layer::Medium => (["h", "medium"], 1),
            Layer::High => (["f", "high"], self.rids.len().saturating_sub(1)),
        };
        self.rids
            .iter()
            .find(|r| conventional.contains(&r.as_ref()))
            .or_else(|| self.rids.get(index))
            .or_else(|| self.rids.last())
            .copied()
    }
    pub fn quality(&self, rid: Option<Rid>) -> Option<Quality> {
        if self.kind == Kind::Audio {
            return Some(Quality::AudioOnly);
        }
        if self.rids.is_empty() {
            return rid.is_none().then_some(Quality::High);
        }
        [Layer::High, Layer::Medium, Layer::Low]
            .into_iter()
            .find(|l| self.rid(*l) == rid)
            .map(|l| match l {
                Layer::Low => Quality::Low,
                Layer::Medium => Quality::Medium,
                Layer::High => Quality::High,
            })
    }
    pub fn layers(&self) -> &'static [Quality] {
        if self.kind == Kind::Audio {
            &[]
        } else if self.rids.is_empty() {
            &[Quality::High]
        } else {
            &[Quality::Low, Quality::Medium, Quality::High]
        }
    }
}

fn mid(section: &str) -> Option<Mid> {
    section
        .lines()
        .find_map(|l| l.strip_prefix("a=mid:"))
        .map(Mid::from)
}
fn codecs(section: &str, video: bool) -> Vec<Codec> {
    let mut codecs = Vec::new();
    for pt in section
        .lines()
        .next()
        .unwrap_or_default()
        .split_ascii_whitespace()
        .skip(3)
    {
        let name = section.lines().find_map(|l| {
            l.strip_prefix("a=rtpmap:")?
                .split_once(' ')
                .filter(|(id, _)| *id == pt)
                .and_then(|(_, spec)| spec.split('/').next())
        });
        let codec = match name.unwrap_or(pt).to_ascii_lowercase().as_str() {
            "opus" => Codec::Opus,
            "g722" | "9" => Codec::G722,
            "pcmu" | "0" => Codec::Pcmu,
            "pcma" | "8" => Codec::Pcma,
            "h264" => Codec::H264,
            "vp8" => Codec::Vp8,
            _ => continue,
        };
        if video == matches!(codec, Codec::H264 | Codec::Vp8) && !codecs.contains(&codec) {
            codecs.push(codec)
        }
    }
    codecs
}

fn sends(section: &str) -> bool {
    (section.split_ascii_whitespace().nth(1) != Some("0")
        || section.lines().any(|l| l == "a=bundle-only"))
        && !section
            .lines()
            .any(|l| matches!(l, "a=recvonly" | "a=inactive"))
}

pub(super) fn receiving_mids(answer: &str) -> HashSet<Mid> {
    answer
        .split("\nm=")
        .skip(1)
        .filter(|s| {
            s.split_ascii_whitespace().nth(1) != Some("0")
                && !s.lines().any(|l| matches!(l, "a=sendonly" | "a=inactive"))
        })
        .filter_map(mid)
        .collect()
}

pub(super) fn sending_mids(answer: &str) -> HashSet<Mid> {
    answer
        .split("\nm=")
        .skip(1)
        .filter(|s| sends(s))
        .filter_map(mid)
        .collect()
}

// Use the remote offer for track identity and RID order, and the accepted
// local answer for direction and payloads. Never treat an SFU downlink as input.
pub(super) fn publications(offer: &str, answer: &str, downlinks: &HashSet<Mid>) -> Vec<TrackInfo> {
    let mut result = Vec::new();
    let mut has_camera = false;
    let mut has_mic_audio = false;
    let mut has_screen_slot = false;
    for section in offer.split("\nm=").skip(1) {
        let video = section.starts_with("video ");
        if !video && !section.starts_with("audio ") {
            continue;
        }
        let Some(id) = mid(section) else { continue };
        // SFU-owned MIDs, including previously retired ones, never
        // occupy a slot in the publisher's camera/screen ordering.
        if downlinks.contains(&id) {
            continue;
        }
        // Inactive publisher slots still reserve the first camera/mic.
        // Explicit slides (including their audio) don't occupy those slots.
        let primary = if video {
            &mut has_camera
        } else {
            &mut has_mic_audio
        };
        let presentation = *primary
            || section.lines().any(|l| {
                l == "a=content:slides"
                    || ((l.starts_with("a=msid:") || l.contains(" msid:"))
                        && l.to_ascii_lowercase().contains("screen"))
            });
        has_screen_slot |= video && presentation;
        if !presentation {
            *primary = true;
        }
        let Some(local) = answer.split("\nm=").skip(1).find(|s| mid(s) == Some(id)) else {
            continue;
        };
        if !sends(section)
            || local
                .lines()
                .any(|l| matches!(l, "a=sendonly" | "a=inactive"))
            || local.split_ascii_whitespace().nth(1) == Some("0")
        {
            continue;
        }
        let codecs = codecs(local, video);
        if codecs.is_empty() {
            continue;
        }
        let kind = if !video {
            Kind::Audio
        } else if presentation {
            Kind::ScreenShare
        } else {
            Kind::Camera
        };
        let rids = if let Some(list) = section
            .lines()
            .find_map(|l| l.strip_prefix("a=simulcast:send "))
        {
            list.split_ascii_whitespace()
                .next()
                .unwrap_or("")
                .split(';')
                .filter_map(|s| s.split(',').next())
                .map(|r| Rid::from(r.trim_start_matches('~')))
                .collect()
        } else {
            section
                .lines()
                .filter_map(|l| l.strip_prefix("a=rid:")?.split_once(' '))
                .filter(|(_, dir)| dir.starts_with("send"))
                .map(|(id, _)| Rid::from(id))
                .collect()
        };
        result.push(TrackInfo {
            mid: id,
            kind,
            is_screen_audio: !video && presentation,
            rids,
            codecs,
        });
    }
    // A sender may stop the slides transceiver before stopping its audio.
    // Retire both together, even if that audio m-line still says sendonly.
    if has_screen_slot && !result.iter().any(|t| t.kind == Kind::ScreenShare) {
        result.retain(|t| !t.is_screen_audio);
    }
    result
}

// The pinned transport adds one MID per offer. Preserve m-line indices and
// mark retired senders inactive in subsequent offers.
pub(super) fn offer(
    sdp: String,
    retired: &HashSet<Mid>,
    screens: &HashSet<Mid>,
    g722: bool,
) -> String {
    let sdp = prefer_h264(&sdp);
    let sdp = if g722 { prefer_g722(&sdp) } else { sdp };
    if retired.is_empty() && screens.is_empty() {
        return sdp;
    }
    let mut sections = sdp.split("\nm=");
    let mut out = String::from(sections.next().unwrap_or_default());
    for s in sections {
        out.push_str("\nm=");
        let id = mid(s);
        if id.is_some_and(|m| retired.contains(&m)) {
            out.push_str(
                &s.replace("a=sendonly", "a=inactive")
                    .replace("a=sendrecv", "a=inactive"),
            );
        } else if s.starts_with("video ")
            && id.is_some_and(|m| screens.contains(&m))
            && sends(s)
            && !s.lines().any(|l| l == "a=content:slides")
        {
            out.push_str(&s.replacen("a=mid:", "a=content:slides\r\na=mid:", 1));
        } else {
            out.push_str(s)
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rids_follow_simulcast_order_and_second_video_is_presentation() {
        let sdp = "v=0\r\nm=video 9 RTP/AVP 96\r\na=mid:0\r\na=rtpmap:96 VP8/90000\r\na=simulcast:send small;~mid;large\r\nm=video 9 RTP/AVP 97\r\na=mid:1\r\na=rtpmap:97 H264/90000\r\n";
        let tracks = publications(sdp, sdp, &HashSet::new());
        assert_eq!(tracks[0].kind, Kind::Camera);
        assert_eq!(tracks[0].rid(Layer::Low), Some("small".into()));
        assert_eq!(tracks[0].rid(Layer::Medium), Some("mid".into()));
        assert_eq!(tracks[0].rid(Layer::High), Some("large".into()));
        assert_eq!(tracks[1].kind, Kind::ScreenShare);
    }

    #[test]
    fn explicit_slides_and_screen_msid_override_m_line_position() {
        for mark in ["a=content:slides", "a=msid:guest-screen desktop"] {
            let sdp = format!("v=0\nm=video 9 RTP/AVP 96\na=mid:0\na=rtpmap:96 VP8/90000\n{mark}\nm=video 9 RTP/AVP 96\na=mid:1\na=rtpmap:96 VP8/90000\n");
            let tracks = publications(&sdp, &sdp, &HashSet::new());
            assert_eq!(tracks[0].kind, Kind::ScreenShare);
            assert_eq!(tracks[1].kind, Kind::Camera);
        }
    }

    #[test]
    fn answer_drops_rejected_and_non_sending_mids() {
        let answer = "v=0\nm=audio 0 RTP/AVP 9\na=mid:a\nm=video 9 RTP/AVP 96\na=mid:b\na=inactive\nm=video 9 RTP/AVP 96\na=mid:c\na=recvonly\nm=audio 9 RTP/AVP 9\na=mid:d\na=sendonly\n";
        assert_eq!(receiving_mids(answer), HashSet::from([Mid::from("c")]));
        assert_eq!(sending_mids(answer), HashSet::from([Mid::from("d")]));
    }

    #[test]
    fn audio_slots_respect_msid_slides_inactive_mics_and_downlinks() {
        let audio = |id, attrs| {
            format!("m=audio 9 RTP/AVP 111\na=mid:{id}\na=rtpmap:111 opus/48000/2\n{attrs}\n")
        };
        for marker in [
            "a=content:slides",
            "a=msid:alice-screen share",
            "a=msid:alice SCREEN",
            "a=ssrc:12 msid:alice-screen x",
        ] {
            let sdp = format!(
                "v=0\n{}{}{}",
                audio("remote", ""),
                audio("slides", marker),
                audio("mic", "a=msid:alice mic")
            );
            let tracks = publications(&sdp, &sdp, &HashSet::from([Mid::from("remote")]));
            assert_eq!(tracks.len(), 2);
            assert!(tracks[0].is_screen_audio);
            assert!(!tracks[1].is_screen_audio);
        }
        let sdp = format!("v=0\n{}{}", audio("mic", "a=inactive"), audio("system", ""));
        let tracks = publications(&sdp, &sdp, &HashSet::new());
        assert_eq!(tracks.len(), 1);
        assert!(tracks[0].is_screen_audio);
    }

    #[test]
    fn inactive_or_rejected_camera_reserves_first_video_slot() {
        for first in ["9 RTP/AVP 96\na=inactive", "0 RTP/AVP 96"] {
            let sdp = format!("v=0\nm=video {first}\na=mid:0\na=rtpmap:96 VP8/90000\nm=video 9 RTP/AVP 96\na=mid:1\na=rtpmap:96 VP8/90000\n");
            let tracks = publications(&sdp, &sdp, &HashSet::new());
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].kind, Kind::ScreenShare);
        }
    }

    #[test]
    fn active_and_retired_downlinks_do_not_take_the_camera_slot() {
        let offer = "v=0\nm=video 0 RTP/AVP 96\na=mid:old\na=inactive\nm=video 9 RTP/AVP 96\na=mid:remote\na=recvonly\nm=video 9 RTP/AVP 96\na=mid:own\na=sendonly\na=rtpmap:96 VP8/90000\n";
        let answer = "v=0\nm=video 9 RTP/AVP 96\na=mid:own\na=recvonly\na=rtpmap:96 VP8/90000\n";
        let downlinks = HashSet::from([Mid::from("old"), Mid::from("remote")]);
        let tracks = publications(offer, answer, &downlinks);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].kind, Kind::Camera);
    }

    #[test]
    fn h264_order_preserves_rtx_pairs_fallbacks_and_per_mid_assignments() {
        let sdp = concat!(
            "v=0\r\nm=audio 9 RTP/AVP 111 9\r\na=rtpmap:111 opus/48000/2\r\n",
            "m=video 9 RTP/AVP 96 97 110 108 109 111 120\r\n",
            "a=rtpmap:96 VP8/90000\r\na=rtpmap:97 rtx/90000\r\na=fmtp:97 apt=96\r\n",
            "a=rtpmap:108 H264/90000\r\na=fmtp:108 profile-level-id=42e01f\r\n",
            "a=rtpmap:109 rtx/90000\r\na=fmtp:109 apt=108\r\n",
            "a=rtpmap:110 h264/90000\r\na=fmtp:110 profile-level-id=42001f\r\n",
            "a=rtpmap:111 rtx/90000\r\na=fmtp:111 rtx-time=200; apt=110\r\n",
            "a=rtpmap:120 VP9/90000\r\n",
            "m=video 9 RTP/AVP 96 108\r\na=rtpmap:96 VP8/90000\r\na=rtpmap:108 VP9/90000\r\n",
            "m=video 9 RTP/AVP 98 96\r\na=rtpmap:98 VP8/90000\r\na=rtpmap:96 H264/90000\r\n",
        );
        let expected = sdp
            .replace("96 97 110 108 109 111 120", "110 111 108 109 96 97 120")
            .replace("AVP 98 96", "AVP 96 98");
        assert_eq!(prefer_h264(sdp), expected);
        assert_eq!(prefer_h264(&expected), expected);
    }

    #[test]
    fn slides_marker_is_unique_and_limited_to_active_screen_mids() {
        let sdp = concat!(
            "v=0\r\nm=video 9 RTP/AVP 108\r\na=mid:cam\r\na=sendonly\r\n",
            "m=video 9 RTP/AVP 108\r\na=mid:screen\r\na=sendonly\r\n",
            "m=video 9 RTP/AVP 108\r\na=mid:old\r\na=sendonly\r\n",
            "m=video 9 RTP/AVP 108\r\na=mid:paused\r\na=inactive\r\n",
        );
        let screens = HashSet::from([Mid::from("screen"), Mid::from("old"), Mid::from("paused")]);
        let retired = HashSet::from([Mid::from("old")]);
        let result = offer(sdp.to_owned(), &retired, &screens, false);
        assert_eq!(result.matches("a=content:slides").count(), 1);
        assert!(result.contains("a=content:slides\r\na=mid:screen\r\n"));
        assert_eq!(offer(result.clone(), &retired, &screens, false), result);
    }
}
