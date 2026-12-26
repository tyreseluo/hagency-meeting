//! Run simulated guests in a test meeting. See the crate README for usage.
#![forbid(unsafe_code)]
#[path = "simulate_multiparty/scene.rs"]
mod scene;

use hagency_meet_proto::{
    ClientSignalMsg as Client, HostControlCommand as Control, JoinGuestRequest, MeetingCode,
    ServerSignalMsg as Server,
};
use hagency_rtc::{
    media::{MediaBridge, VideoAccessUnit},
    MeetApiClient, RtcClientEvent as Event, RtcSessionController,
};
use scene::PEOPLE;
use std::{env, sync::Arc, time::Duration};
use tokio::time::{interval, sleep, Instant, MissedTickBehavior};

const USAGE: &str = "simulate_multiparty --code 123-456-782 [--url BASE_URL] [--pin 123456] [--pwd TOKEN] [--count 1..8] [--duration-secs 1800] [--share-screen | --no-share-screen] [--decline-takeover]";

struct Options {
    url: String,
    code: MeetingCode,
    pin: Option<String>,
    pwd: Option<String>,
    count: usize,
    duration: Duration,
    presenter: Option<usize>,
    decline_takeover: bool,
}
impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut url =
            env::var("HAGENCY_MEET_URL").unwrap_or_else(|_| "http://127.0.0.1:8090".into());
        let (mut code, mut pin, mut pwd) = (None, None, None);
        let (mut count, mut secs) = (3, 1800);
        let mut share = None;
        let mut decline_takeover = false;
        while let Some(flag) = args.next() {
            if flag == "--decline-takeover" {
                decline_takeover = true;
                continue;
            }
            if matches!(flag.as_str(), "--share-screen" | "--no-share-screen") {
                if share.replace(flag == "--share-screen").is_some() {
                    return Err("choose only one screen sharing flag".into());
                }
                continue;
            }
            let value = args
                .next()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or(USAGE)?;
            match flag.as_str() {
                "--url" => url = value,
                "--code" => code = Some(MeetingCode::parse(&value).map_err(|e| e.to_string())?),
                "--pin" if value.len() == 6 && value.bytes().all(|b| b.is_ascii_digit()) => {
                    pin = Some(value)
                }
                "--pin" => return Err("expected six digits for --pin".into()),
                "--pwd" => pwd = Some(value),
                "--count" => {
                    count = value
                        .parse()
                        .ok()
                        .filter(|n| (1..=PEOPLE.len()).contains(n))
                        .ok_or("expected --count 1..8")?
                }
                "--duration-secs" => {
                    secs = value
                        .parse()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("expected a positive duration")?
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(Self {
            url,
            code: code.ok_or(USAGE)?,
            pin,
            pwd,
            count,
            duration: Duration::from_secs(secs),
            decline_takeover,
            presenter: share
                .unwrap_or(count >= 2)
                .then_some(usize::from(count >= 2)),
        })
    }
}

struct PendingTakeover {
    request_id: String,
    requester_name: String,
    deadline: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mic {
    Idle,
    Speaking,
    MutedByHost,
    Blocked,
}

impl Mic {
    fn media_updated(&mut self, audio_muted: bool, unmute_blocked: bool) {
        // A muted echo between turns is normal. An unexpected mute during
        // speech must stop this guest until the moderator allows them back.
        if unmute_blocked {
            *self = Self::Blocked;
        } else if *self == Self::Blocked || (*self == Self::MutedByHost && !audio_muted) {
            *self = Self::Idle;
        } else if audio_muted && *self == Self::Speaking {
            *self = Self::MutedByHost;
        }
    }

    fn moderate(&mut self, own: &str, command: &Control) {
        match command {
            Control::SetPeerUnmuteAllowed {
                peer_id,
                allow_self_unmute,
            } if peer_id == own => {
                if !allow_self_unmute {
                    *self = Self::Blocked;
                } else if *self != Self::Speaking {
                    *self = Self::Idle;
                }
            }
            Control::MutePeer { peer_id } if peer_id == own && *self != Self::Blocked => {
                *self = Self::MutedByHost;
            }
            Control::RequestUnmute { peer_id } if peer_id == own && *self == Self::MutedByHost => {
                *self = Self::Idle;
            }
            Control::MuteAll { allow_self_unmute } => {
                *self = if *allow_self_unmute {
                    Self::MutedByHost
                } else {
                    Self::Blocked
                };
            }
            _ => {}
        }
    }

    fn scheduled(self, in_turn: bool) -> Self {
        match self {
            Self::Idle if in_turn => Self::Speaking,
            Self::Speaking if !in_turn => Self::Idle,
            _ => self,
        }
    }
}

struct Guest {
    index: usize,
    rtc: RtcSessionController,
    bridge: Arc<MediaBridge>,
    self_id: Option<String>,
    mic: Mic,
    presenter: bool,
    sharing: bool,
    yielded: bool,
    decline_takeover: bool,
    pending: Option<PendingTakeover>,
}
fn media_state(mic: Mic, sharing: bool) -> Client {
    Client::UpdateMediaState {
        audio_muted: mic != Mic::Speaking,
        video_muted: false,
        screen_sharing: sharing,
    }
}

impl Guest {
    async fn join(index: usize, api: &MeetApiClient, opts: &Options) -> Result<Self, String> {
        let join = api
            .join_as_guest(
                opts.code.digits(),
                &JoinGuestRequest {
                    display_name: PEOPLE[index].name.into(),
                    passcode: opts.pin.clone(),
                    pwd_token: opts.pwd.clone(),
                    resume_ticket: None,
                },
            )
            .await?;
        let bridge = Arc::new(MediaBridge::default());
        let rtc =
            RtcSessionController::start(join, bridge.clone(), None).map_err(|e| e.to_string())?;
        Ok(Self {
            index,
            rtc,
            bridge,
            self_id: None,
            mic: Mic::Idle,
            presenter: opts.presenter == Some(index),
            sharing: false,
            yielded: false,
            decline_takeover: opts.decline_takeover,
            pending: None,
        })
    }

    fn set_sharing(&mut self, allowed: bool) -> Result<(), String> {
        self.sharing = self.presenter && allowed && !self.yielded;
        if !self.sharing {
            self.pending = None;
        }
        if self.presenter && !self.yielded {
            let state = if allowed {
                "sharing dashboard"
            } else {
                "waiting for host to allow guest screen sharing"
            };
            println!("{} {state}", PEOPLE[self.index].name);
        }
        self.rtc.send(media_state(self.mic, self.sharing))
    }

    fn respond_if_due(&mut self, now: Instant) -> Result<(), String> {
        let Some(request) = self.pending.take_if(|r| now >= r.deadline) else {
            return Ok(());
        };
        let approved = !self.decline_takeover;
        self.rtc
            .respond_screen_share_request(request.request_id, approved)?;
        if approved {
            self.yielded = true;
            self.set_sharing(false)?;
            let requester_name = request.requester_name;
            self.rtc.send(Client::ChatMessage {
                text: format!("好的，已让出屏幕共享给 {requester_name}。"),
            })?;
            println!(
                "{} yielded screen share to {requester_name}",
                PEOPLE[self.index].name
            );
        }
        Ok(())
    }

    fn tick(&mut self, turn: Option<u64>) -> Result<bool, String> {
        let person = &PEOPLE[self.index];
        let mut disconnected = None;
        while let Some(event) = self.rtc.pop_event() {
            match event {
                Event::WaitingForHost { .. } => println!("{} waiting for host", person.name),
                Event::Connected {
                    meeting,
                    self_participant,
                } => {
                    self.self_id = Some(self_participant.peer_id);
                    self.mic.media_updated(
                        self_participant.audio_muted,
                        self_participant.unmute_blocked,
                    );
                    self.set_sharing(meeting.guest_screen_share_allowed)?;
                    self.rtc.send(Client::ChatMessage {
                        text: person.greeting.into(),
                    })?;
                    println!("{} joined", person.name);
                }
                Event::Disconnected { reason } => disconnected = Some(reason),
                _ => {}
            }
        }
        let was_speaking = self.mic == Mic::Speaking;
        while let Some(msg) = self.rtc.pop_signal() {
            match msg {
                Server::MeetingEnded { reason } => {
                    println!("Meeting ended ({reason})");
                    return Ok(false);
                }
                Server::ScreenShareRequested {
                    request_id,
                    requester_name,
                    ..
                } if self.sharing => {
                    // Keep the original deadline on retransmission.
                    if let Some(current) = &self.pending {
                        if current.request_id != request_id {
                            self.rtc.respond_screen_share_request(request_id, false)?;
                        }
                    } else {
                        self.pending = Some(PendingTakeover {
                            request_id,
                            requester_name,
                            deadline: Instant::now() + Duration::from_millis(900),
                        });
                    }
                }
                // The controller forwards only our own media updates here.
                Server::PeerMediaUpdated {
                    audio_muted,
                    unmute_blocked,
                    screen_sharing,
                    ..
                } => {
                    self.mic.media_updated(audio_muted, unmute_blocked);
                    if !screen_sharing {
                        self.sharing = false;
                        self.pending = None;
                    }
                }
                Server::HostControlApplied { command, .. } => {
                    if let Some(id) = &self.self_id {
                        self.mic.moderate(id, &command);
                    }
                    if let Control::SetGuestScreenShare { allowed } = command {
                        if self.presenter && !self.yielded {
                            self.set_sharing(allowed)?;
                        }
                    }
                }
                Server::Error { code, .. } => eprintln!("{} signaling error {code}", person.name),
                _ => {}
            }
        }
        if let Some(reason) = disconnected {
            return Err(format!("{} disconnected ({reason})", person.name));
        }
        if self.self_id.is_none() {
            return Ok(true);
        }
        if was_speaking && self.mic != Mic::Speaking {
            self.bridge.audio.clear_mic();
        }
        self.respond_if_due(Instant::now())?;
        let next = self.mic.scheduled(turn.is_some());
        if self.mic != next {
            self.mic = next;
            self.bridge.audio.clear_mic();
            self.rtc.send(media_state(self.mic, self.sharing))?;
            if self.mic == Mic::Speaking {
                println!("{} speaking", person.name);
            }
        }
        if let Some(block) = turn.filter(|_| self.mic == Mic::Speaking) {
            self.bridge.audio.push_mic_pcm_f32(&person.voice(block));
        }
        Ok(true)
    }

    fn video(&self, frame: u64, screen: bool) {
        if self.self_id.is_some() && (!screen || self.sharing) {
            self.bridge.push_encoded(VideoAccessUnit {
                peer_id: String::new(),
                is_screen_share: screen,
                pts_us: frame * 1_000_000 / if screen { 8 } else { 12 },
                annex_b: if screen {
                    scene::dashboard(frame)
                } else {
                    PEOPLE[self.index].frame(frame, self.mic == Mic::Speaking)
                },
            });
        }
    }
}

// Start after one second of ICE setup. Each slot has 125 voiced blocks
// followed by 75 silent blocks. All peers use the same monotonic clock.
fn turn(block: u64, count: usize, index: usize) -> Option<u64> {
    let n = block.checked_sub(50)?;
    (n / 200 % count as u64 == index as u64 && n % 200 < 125).then_some(n % 200)
}

async fn simulate(opts: &Options, guests: &mut Vec<Guest>) -> Result<(), String> {
    let api = MeetApiClient::new(&opts.url)?;
    for i in 0..opts.count {
        guests.push(Guest::join(i, &api, opts).await?);
    }
    let start = Instant::now();
    let mut audio = tokio::time::interval_at(start, Duration::from_millis(20));
    let mut video = interval(Duration::from_nanos(1_000_000_000 / 12));
    let mut slides = interval(Duration::from_millis(125));
    slides.set_missed_tick_behavior(MissedTickBehavior::Skip);
    audio.set_missed_tick_behavior(MissedTickBehavior::Skip);
    video.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frame = 0;
    let mut slide = 0;
    loop {
        tokio::select! {
            at = audio.tick() => {
                let block = (at.duration_since(start).as_millis() / 20) as u64;
                for guest in guests.iter_mut() {
                    if !guest.tick(turn(block, opts.count, guest.index))? {
                        return Ok(());
                    }
                }
            }
            _ = video.tick() => {
                for guest in guests.iter() { guest.video(frame, false); }
                frame += 1;
            }
            _ = slides.tick(), if opts.presenter.is_some() => {
                for guest in guests.iter() { guest.video(slide, true); }
                slide += 1;
            }
        }
    }
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            _ = term.recv() => Ok(()),
            result = tokio::signal::ctrl_c() => result,
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    if env::args()
        .skip(1)
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!("{USAGE}");
        return Ok(());
    }
    let opts = Options::parse(env::args().skip(1))?;
    let mut guests = Vec::new();
    let result = tokio::select! {
        r = simulate(&opts, &mut guests) => r,
        r = shutdown_signal() => r.map_err(|e|e.to_string()),
        _ = sleep(opts.duration) => Ok(()),
    };
    for guest in &mut guests {
        guest.rtc.stop();
    }
    for guest in guests {
        guest.rtc.closed().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use hagency_rtc::audio::rms;
    #[test]
    fn options_and_bounds() {
        let parse = |s: &str| Options::parse(s.split_whitespace().map(str::to_owned));
        let opts = parse("--code 891-142-937 --pin 001234 --pwd abc").unwrap();
        assert_eq!(opts.presenter, Some(1));
        assert_eq!(parse("--code 891142937 --count 1").unwrap().presenter, None);
        assert_eq!(
            parse("--code 891142937 --count 1 --share-screen")
                .unwrap()
                .presenter,
            Some(0)
        );
        assert_eq!(
            parse("--no-share-screen --code 891142937")
                .unwrap()
                .presenter,
            None
        );
        assert_ne!(scene::dashboard(0), scene::dashboard(1));
        assert_eq!(opts.pin.as_deref(), Some("001234"));
        assert_eq!(opts.pwd.as_deref(), Some("abc"));
        assert_eq!((opts.count, opts.duration.as_secs()), (3, 1800));
        assert_eq!(opts.code, parse("--code 891142937 --count 8").unwrap().code);
        for bad in [
            "--share-screen --no-share-screen",
            "--pin 123",
            "--count 0",
            "--count 9",
            "--duration-secs 0",
            "--pwd",
            "--oops 1",
        ] {
            assert!(parse(&format!("--code 891142937 {bad}")).is_err());
        }
        assert!(parse("").is_err());
    }
    #[test]
    fn takeover_policy_is_opt_out() {
        let parse = |s: &str| Options::parse(s.split_whitespace().map(str::to_owned)).unwrap();
        assert!(!parse("--code 891142937 --pin 001234").decline_takeover);
        let opts = parse("--decline-takeover --code 891142937 --pin 001234 --count 2");
        assert!(opts.decline_takeover);
        assert_eq!(opts.presenter, Some(1));
        assert_eq!(opts.pin.as_deref(), Some("001234"));
    }

    #[test]
    fn blocked_mic_skips_turns_and_stays_muted_while_sharing() {
        for initial in [Mic::Idle, Mic::Speaking] {
            let mut mic = initial;
            mic.media_updated(true, true);
            for active in [true, false, true] {
                mic = mic.scheduled(active);
                assert_eq!(mic, Mic::Blocked);
                assert!(matches!(
                    media_state(mic, true),
                    Client::UpdateMediaState {
                        audio_muted: true,
                        screen_sharing: true,
                        ..
                    }
                ));
            }
            mic.media_updated(true, false);
            assert_eq!(mic, Mic::Idle);
            assert_eq!(mic.scheduled(true), Mic::Speaking);
        }
    }

    #[test]
    fn distinguish_turn_end_from_host_mute_and_targeted_permissions() {
        let mut mic = Mic::Speaking.scheduled(false);
        mic.media_updated(true, false);
        mic = mic.scheduled(true);
        assert_eq!(mic, Mic::Speaking);

        mic.media_updated(true, false);
        assert_eq!(mic.scheduled(true), Mic::MutedByHost);
        let permission = |peer: &str, allow| Control::SetPeerUnmuteAllowed {
            peer_id: peer.into(),
            allow_self_unmute: allow,
        };
        mic.moderate("bob", &permission("bob", false));
        mic.moderate("bob", &permission("alice", true));
        mic.moderate(
            "bob",
            &Control::RequestUnmute {
                peer_id: "bob".into(),
            },
        );
        assert_eq!(mic.scheduled(true), Mic::Blocked);
        mic.moderate("bob", &permission("bob", true));
        assert_eq!(mic.scheduled(true), Mic::Speaking);
    }

    #[test]
    fn one_voice_at_a_time() {
        for n in 0..1600 {
            let voices: Vec<_> = (0..8).filter(|i| turn(n + 50, 8, *i).is_some()).collect();
            if n % 200 < 125 {
                assert_eq!(voices, [n as usize / 200]);
            } else {
                assert!(voices.is_empty());
            }
        }
        for person in PEOPLE {
            assert!((0.02..0.06).contains(&rms(&person.voice(60))));
            assert_ne!(person.frame(0, false), person.frame(1, false));
        }
    }
}
