use fluxrtc_proto::{CodecKind as Codec, QualityLayer as Quality};
use fluxrtc_transport::str0m::media::{Mid, Rid};
use hagency_meet_proto::{MediaTrackKind as Kind, VideoQualityLayer as Layer};
use std::collections::HashSet;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TrackInfo {
    pub mid: Mid,
    pub kind: Kind,
    pub codecs: Vec<Codec>,
    rids: Vec<Rid>,
}
impl TrackInfo {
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
            return Some(Quality::High);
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
        // An inactive camera still occupies its original m-line slot.
        // Explicit presentation tracks do not consume the camera slot.
        let presentation = video
            && (has_camera
                || section.lines().any(|l| {
                    l == "a=content:slides"
                        || ((l.starts_with("a=msid:") || l.contains(" msid:"))
                            && l.to_ascii_lowercase().contains("screen"))
                }));
        if video && !presentation {
            has_camera = true;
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
            rids,
            codecs,
        });
    }
    result
}

// The pinned transport adds one MID per offer. Preserve m-line indices and
// mark retired senders inactive in subsequent offers.
pub(super) fn offer(sdp: String, retired: &HashSet<Mid>, g722: bool) -> String {
    let sdp = if g722 { prefer_g722(&sdp) } else { sdp };
    if retired.is_empty() {
        return sdp;
    }
    let mut sections = sdp.split("\nm=");
    let mut out = String::from(sections.next().unwrap_or_default());
    for s in sections {
        out.push_str("\nm=");
        if mid(s).is_some_and(|m| retired.contains(&m)) {
            out.push_str(
                &s.replace("a=sendonly", "a=inactive")
                    .replace("a=sendrecv", "a=inactive"),
            );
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
}
