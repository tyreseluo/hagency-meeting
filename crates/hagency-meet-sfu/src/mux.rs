//! The directory serializes membership changes only. The socket tasks and
//! each shard's router run independently of this signaling queue.
use crate::{invalid, media::State, Command, Request, SfuConfig, SfuEngine};
use fluxrtc_proto::RoomKey;
use fluxrtc_transport::{Mux, MuxConfig, Shard};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
};
use tokio::sync::{broadcast, mpsc};

pub(crate) async fn bind(mut cfg: SfuConfig) -> io::Result<SfuEngine> {
    let shards = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let (audio, _) = broadcast::channel(512);
    let (demand, _) = broadcast::channel(128);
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
            let state = Arc::new(Mutex::new(State::new(audio.clone(), demand.clone())));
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
    let turn = mux
        .turn(cfg.stun_turn_port, cfg.turn_secret.clone())
        .await?;
    cfg.udp_mux_port = mux.udp_port();
    cfg.ice_tcp_port = mux.tcp_port();
    cfg.stun_turn_port = turn.port();
    cfg.advertised_ips = mux.advertised_ips().to_vec();
    let (commands, mut rx) = mpsc::channel::<Request>(256);
    tokio::spawn(async move {
        let _turn = turn;
        let mut directory = Directory::default();
        while let Some(req) = rx.recv().await {
            let result = directory
                .apply(&mux, &states, req.room, req.id, req.command)
                .await;
            let _ = req.result.send(result);
        }
    });
    Ok(SfuEngine {
        config: Arc::new(cfg),
        commands,
        audio,
        demand,
    })
}

#[derive(Default)]
struct Directory {
    peers: HashMap<String, String>,
    rooms: HashMap<String, (RoomKey, usize)>,
    next: u32,
}
impl Directory {
    async fn apply(
        &mut self,
        mux: &Mux,
        states: &[Arc<Mutex<State>>],
        scope: Option<String>,
        id: String,
        command: Command,
    ) -> io::Result<()> {
        let joining = matches!(command, Command::Join(..));
        let leaving = matches!(command, Command::Leave);
        let (code, wire) = if let Command::Join(code, _) = &command {
            if id.is_empty() || code.is_empty() {
                return Err(invalid("empty peer or meeting ID"));
            }
            if self.peers.contains_key(&id) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            let wire = self.rooms.get(code).map(|v| v.0).unwrap_or_else(|| {
                let key = RoomKey::new(self.next, 1);
                self.next = self.next.wrapping_add(1);
                key
            });
            (code.clone(), wire)
        } else {
            let code = self.peers.get(&id).ok_or(io::ErrorKind::NotFound)?;
            if scope.as_ref().is_some_and(|v| v != code) {
                return Err(io::ErrorKind::NotFound.into());
            }
            (code.clone(), self.rooms[code].0)
        };
        let state = states[mux.shard_for(wire)].clone();
        let peer = id.clone();
        mux.call(wire, move |shard| {
            state
                .lock()
                .expect("media shard")
                .command(shard, wire, peer, command)
        })
        .await??;
        if joining {
            self.peers.insert(id, code.clone());
            self.rooms.entry(code).or_insert((wire, 0)).1 += 1;
        } else if leaving {
            self.peers.remove(&id);
            let count = &mut self.rooms.get_mut(&code).unwrap().1;
            *count -= 1;
            if *count == 0 {
                self.rooms.remove(&code);
            }
        }
        Ok(())
    }
}
