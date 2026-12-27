//! The directory serializes membership changes only. The socket tasks and
//! each shard's router run independently of this signaling queue.
use crate::{
    cascade::{self, Operation},
    invalid,
    media::State,
    Command, Request, SfuConfig, SfuEngine,
};
use fluxrtc_proto::RoomKey;
use fluxrtc_transport::{Mux, MuxConfig, Shard};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::sync::{broadcast, mpsc};

pub(crate) async fn bind(mut cfg: SfuConfig) -> io::Result<SfuEngine> {
    let shards = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let (audio, _) = broadcast::channel(512);
    let (demand, _) = broadcast::channel(128);
    let (tx, cascade_rx) = cascade::channels();
    let mut states = Vec::with_capacity(shards);
    let mux = Mux::bind_config_with(
        MuxConfig {
            advertised_ips: cfg.advertised_ips.clone(),
            udp_port: cfg.udp_mux_port,
            tcp_port: cfg.ice_tcp_port,
            shards,
        },
        |_| {
            // Both access paths run exclusively on this shard, never across an await.
            let state = Arc::new(Mutex::new(State::with_cascade(
                audio.clone(),
                demand.clone(),
                tx.clone(),
            )));
            states.push(state.clone());
            move |s: &mut Shard, room, key, event| {
                state
                    .lock()
                    .expect("media shard")
                    .event(s, room, key, event)
            }
        },
    )
    .await?;
    let mux = Arc::new(mux);
    let turn = mux
        .turn(cfg.stun_turn_port, cfg.turn_secret.clone())
        .await?;
    cfg.udp_mux_port = mux.udp_port();
    cfg.ice_tcp_port = mux.tcp_port();
    cfg.stun_turn_port = turn.port();
    cfg.advertised_ips = mux.advertised_ips().to_vec();
    let (commands, mut rx) = mpsc::channel::<Request>(256);
    let path = MediaPath {
        mux,
        states: states.into(),
        rooms: Default::default(),
    };
    let mut directory = Directory {
        path: path.clone(),
        peers: HashMap::new(),
        next: 0,
    };
    tokio::spawn(async move {
        let _turn = turn;
        while let Some(req) = rx.recv().await {
            let result = directory.apply(req.room, req.id, req.command).await;
            let _ = req.result.send(result);
        }
    });
    Ok(SfuEngine {
        config: Arc::new(cfg),
        commands,
        path,
        cascade_rx: Arc::new(Mutex::new(Some(cascade_rx))),
        audio,
        demand,
    })
}

#[derive(Clone)]
pub(crate) struct MediaPath {
    pub mux: Arc<Mux>,
    states: Arc<[Arc<Mutex<State>>]>,
    rooms: Arc<RwLock<HashMap<String, RoomKey>>>,
}

impl MediaPath {
    pub fn lookup(&self, code: &str) -> Option<RoomKey> {
        self.rooms
            .read()
            .expect("room directory")
            .get(code)
            .copied()
    }
    pub fn owner(&self, wire: RoomKey) -> &Arc<Mutex<State>> {
        &self.states[self.mux.shard_for(wire)]
    }
}

struct Directory {
    peers: HashMap<String, String>,
    path: MediaPath,
    next: u32,
}
impl Directory {
    async fn apply(
        &mut self,
        scope: Option<String>,
        id: String,
        command: Command,
    ) -> io::Result<()> {
        let code = match &command {
            Command::ClearAll => {
                let rooms: Vec<_> = self
                    .path
                    .rooms
                    .read()
                    .expect("room directory")
                    .keys()
                    .cloned()
                    .collect();
                for code in rooms {
                    let op = Command::Cascade(code.clone(), Operation::Clear);
                    self.dispatch(code, String::new(), op).await?;
                }
                return Ok(());
            }
            Command::Cascade(code, _) => code.clone(),
            Command::Join(code, _) => {
                if id.is_empty() || code.is_empty() {
                    return Err(invalid("empty peer or meeting ID"));
                }
                if self.peers.contains_key(&id) {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                code.clone()
            }
            Command::Signal(_) | Command::Leave => {
                let Some(code) = self.peers.get(&id) else {
                    return if matches!(command, Command::Leave) {
                        Ok(())
                    } else {
                        Err(io::ErrorKind::NotFound.into())
                    };
                };
                if scope.as_ref().is_some_and(|v| v != code) {
                    return Err(io::ErrorKind::NotFound.into());
                }
                code.clone()
            }
        };
        self.dispatch(code, id, command).await
    }

    async fn dispatch(&mut self, code: String, id: String, command: Command) -> io::Result<()> {
        let joining = matches!(command, Command::Join(..));
        let leaving = matches!(command, Command::Leave);
        let existing = self.path.lookup(&code);
        let wire = match existing {
            Some(key) => key,
            None if matches!(command, Command::Cascade(_, Operation::Keyframe(..))) => {
                return Err(io::ErrorKind::NotFound.into())
            }
            None if !joining
                && !matches!(
                    command,
                    Command::Cascade(_, Operation::Activate(true) | Operation::Upsert(..))
                ) =>
            {
                return Ok(())
            }
            None => {
                let key = RoomKey::new(self.next, 1);
                self.next = self.next.wrapping_add(1);
                key
            }
        };
        let mux = &self.path.mux;
        let owner = self.path.owner(wire);
        let state = owner.clone();
        let peer = id.clone();
        let (result, start_drain, alive) = mux
            .call(wire, move |shard| {
                let mut state = state.lock().expect("media shard");
                let result = state.command(shard, wire, peer, command);
                (result, state.start_leave_drain(), state.has_room(wire))
            })
            .await?;
        // The shard is authoritative: an active export or a remote-only room
        // can survive the departure of the last local WebRTC peer.
        if alive != existing.is_some() {
            let mut rooms = self.path.rooms.write().expect("room directory");
            if alive {
                rooms.insert(code.clone(), wire);
            } else {
                rooms.remove(&code);
            }
        }
        if leaving {
            self.peers.remove(&id);
        } else if joining && result.is_ok() {
            self.peers.insert(id, code);
        }
        if start_drain {
            // First let the dispatcher free route capacity without a timer.
            for _ in 0..8 {
                tokio::task::yield_now().await;
                if !retry_batch(mux, wire, owner).await {
                    return result;
                }
            }
            spawn_leave_drain(mux, wire, owner.clone());
        }
        result
    }
}

async fn retry_batch(mux: &Mux, wire: RoomKey, owner: &Arc<Mutex<State>>) -> bool {
    let state = owner.clone();
    mux.call(wire, move |s| {
        state.lock().expect("media shard").continue_leave_drain(s)
    })
    .await
    .unwrap_or(false)
}

fn spawn_leave_drain(
    mux: &Arc<Mux>,
    wire: RoomKey,
    owner: Arc<Mutex<State>>,
) -> tokio::task::JoinHandle<()> {
    // A sleeping retry must not keep the sockets open after engine shutdown.
    let mux = Arc::downgrade(mux);
    tokio::spawn(async move {
        let mut delay = Duration::from_millis(1);
        loop {
            tokio::time::sleep(delay).await;
            let Some(mux) = mux.upgrade() else { return };
            if !retry_batch(&mux, wire, &owner).await {
                return;
            }
            delay = (delay * 2).min(Duration::from_millis(64));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluxrtc_proto::PeerKey;

    #[tokio::test(flavor = "current_thread")]
    async fn idle_shard_retries_after_the_inline_budget_is_exhausted() {
        let mux = Arc::new(
            Mux::bind("127.0.0.1:0".parse().unwrap(), 1, |_, _, _, _| {})
                .await
                .unwrap(),
        );
        let wire = RoomKey::new(0, 1);
        let owner = Arc::new(Mutex::new(State::new(
            broadcast::channel(8).0,
            broadcast::channel(8).0,
        )));
        let shared = owner.clone();
        // Keep the real 4096-entry route queue full throughout all nine
        // attempts by staying inside a single synchronous shard callback.
        mux.call(wire, move |shard| {
            let mut state = shared.lock().unwrap();
            let (tx, _rx) = mpsc::channel(4);
            state
                .command(shard, wire, "bob".into(), Command::Join("room".into(), tx))
                .unwrap();
            for _ in 0..4096 {
                if shard.leave(PeerKey::new(999, 1)).is_err() {
                    break;
                }
            }
            state
                .command(shard, wire, "bob".into(), Command::Leave)
                .unwrap();
            assert!(state.start_leave_drain());
            for _ in 0..8 {
                assert!(state.continue_leave_drain(shard));
            }
            assert!(!state.start_leave_drain());
        })
        .await
        .unwrap();
        // The dispatcher can now run. No signaling or media events follow.
        let task = spawn_leave_drain(&mux, wire, owner.clone());
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!owner.lock().unwrap().has_pending_leaves());
    }
}
