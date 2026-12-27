//! The hub serializes changes to the live meeting index and its SQLite backing store.
//! Persist only credential verifiers. A meeting instance has a new id even on PMI reuse.
use crate::{
    auth::{matches_digest, random_id, sign},
    now_ms, ApiError, Config, Result,
};
use hagency_meet_proto::{
    validate_passcode, CreateMeetingRequest, MeetingCode, MeetingInfo, MeetingStatus, Passcode,
};
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

const COOLDOWN_MS: i64 = 72 * 60 * 60 * 1000;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Stored {
    #[serde(default)]
    pub revision: (i64, String),
    #[serde(default = "default_unmute")]
    pub allow_self_unmute: bool,
    pub info: MeetingInfo,
    pub rtc: bool,
    pass_digest: String,
    #[serde(default)]
    pub(crate) host_pass_digest: String,
    token_digest: String,
}

fn default_unmute() -> bool {
    true
}
pub(crate) fn sanitize(info: &mut MeetingInfo) {
    info.passcode = None;
    info.host_passcode = None;
    info.pwd_token = None;
    info.join_url = hagency_meet_proto::strip_pwd_from_join_url(&info.join_url);
    info.deep_link_url = format!("hagency://meet/{}", info.meeting_code);
}

impl Stored {
    pub fn accepts_pass(&self, cfg: &Config, pass: Option<&str>) -> bool {
        let id = &self.info.meeting_id;
        pass.is_some_and(|p| {
            matches_digest(
                &sign(cfg.secret(), format!("pass:{id}:{p}").as_bytes()),
                &self.pass_digest,
            )
        })
    }

    pub fn accepts_host_pass(&self, cfg: &Config, pass: Option<&str>) -> bool {
        let id = &self.info.meeting_id;
        !self.host_pass_digest.is_empty()
            && pass.is_some_and(|p| {
                validate_passcode(p)
                    && matches_digest(
                        &sign(cfg.secret(), format!("host_pass:{id}:{p}").as_bytes()),
                        &self.host_pass_digest,
                    )
            })
    }

    pub fn accepts_token(&self, cfg: &Config, token: Option<&str>) -> bool {
        let id = &self.info.meeting_id;
        token.is_some_and(|t| {
            matches_digest(
                &sign(cfg.secret(), format!("token:{id}:{t}").as_bytes()),
                &self.token_digest,
            )
        })
    }
}

pub(crate) struct Store(Connection);

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            CREATE TABLE IF NOT EXISTS meetings(
                code TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE, data TEXT NOT NULL, ended_ms INTEGER
            );
            CREATE TABLE IF NOT EXISTS pmi_bindings(
                user_id TEXT PRIMARY KEY, code TEXT UNIQUE NOT NULL
            );
            CREATE TABLE IF NOT EXISTS banned_identities(
                meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
                identity TEXT NOT NULL, PRIMARY KEY(meeting_id,identity)
            );
            CREATE TABLE IF NOT EXISTS admissions(
                meeting_id TEXT NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
                peer_id TEXT NOT NULL, identity TEXT NOT NULL, expires_ms INTEGER NOT NULL,
                PRIMARY KEY(meeting_id,peer_id)
            );
            CREATE INDEX IF NOT EXISTS admissions_expiry ON admissions(expires_ms);
            PRAGMA foreign_keys=ON;
        ",
        )?;
        Ok(Self(conn))
    }
    pub fn load(&self) -> Result<Vec<Stored>> {
        let mut stmt = self
            .0
            .prepare("SELECT data FROM meetings WHERE ended_ms IS NULL")?;
        let mut out = Vec::new();
        for row in stmt.query_map([], |row| row.get::<_, String>(0))? {
            let mut record: Stored = serde_json::from_str(&row?)?;
            record.info.has_host_passcode = !record.host_pass_digest.is_empty();
            sanitize(&mut record.info);
            out.push(record);
        }
        Ok(out)
    }
    fn available(conn: &Connection, code: &str, now: i64) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT NOT EXISTS(
            SELECT 1 FROM meetings WHERE code=?1 AND (ended_ms IS NULL OR ended_ms>?2)
            UNION ALL SELECT 1 FROM pmi_bindings WHERE code=?1
        )",
            params![code, now - COOLDOWN_MS],
            |r| r.get(0),
        )?)
    }
    fn allocate(conn: &Connection, pmi_owner: Option<&str>) -> Result<MeetingCode> {
        if let Some(user) = pmi_owner {
            if let Some(code) = conn
                .query_row(
                    "SELECT code FROM pmi_bindings WHERE user_id=?",
                    [user],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                if conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM meetings WHERE code=? AND ended_ms IS NULL)",
                    [&code],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Err(ApiError::conflict("pmi_already_live"));
                }
                return MeetingCode::parse(&code).map_err(|_| ApiError::INTERNAL);
            }
        }
        let range = if pmi_owner.is_some() {
            90_000_000..100_000_000
        } else {
            10_000_000..90_000_000
        };
        for _ in 0..64 {
            let prefix = rand::rngs::OsRng.gen_range(range.clone());
            let code =
                MeetingCode::from_prefix8(&prefix.to_string()).map_err(|_| ApiError::INTERNAL)?;
            if Self::available(conn, code.digits(), now_ms())? {
                if let Some(user) = pmi_owner {
                    conn.execute(
                        "INSERT INTO pmi_bindings VALUES(?,?)",
                        [user, code.digits()],
                    )?;
                }
                return Ok(code);
            }
        }
        Err(ApiError::conflict("codes_exhausted"))
    }

    pub fn create(
        &mut self,
        cfg: &Config,
        user: Option<String>,
        req: CreateMeetingRequest,
        rtc: bool,
    ) -> Result<(Stored, MeetingInfo)> {
        let now = now_ms();
        if req.title.trim().is_empty()
            || req.title.len() > 512
            || req
                .host_display_name
                .as_ref()
                .is_some_and(|v| v.len() > 256)
            || req
                .scheduled_end_ms
                .is_some_and(|end| end <= now || end <= req.scheduled_start_ms.unwrap_or(now))
        {
            return Err(ApiError::bad("invalid_meeting"));
        }
        let pass = req.passcode.unwrap_or_else(Passcode::generate_6digit);
        if !validate_passcode(&pass) {
            return Err(ApiError::bad("invalid_passcode"));
        }
        let host_pass = match req.host_passcode {
            Some(raw) if validate_passcode(raw.trim()) => raw.trim().to_owned(),
            Some(_) => return Err(ApiError::bad("invalid_host_passcode")),
            None => Passcode::generate_6digit(),
        };
        let tx = self.0.transaction()?;
        let pmi_owner = if req.use_pmi {
            Some(user.as_deref().ok_or(ApiError::OPENID)?)
        } else {
            None
        };
        let code = Self::allocate(&tx, pmi_owner)?;
        let digits = code.digits();
        let id = random_id();
        // A previously shared invite must not confer host rights if a code and PIN
        // are ever reused. Matrix-owned rooms keep the original v1 signing key.
        let creator_key = user
            .is_none()
            .then(|| sign(cfg.secret(), format!("creator:{id}").as_bytes()));
        let token = hagency_meet_proto::sign_pwd_token(
            creator_key.as_deref().unwrap_or(cfg.secret()).as_bytes(),
            &code,
            &pass,
        );

        let pass_digest = sign(cfg.secret(), format!("pass:{id}:{pass}").as_bytes());
        let host_pass_digest = sign(
            cfg.secret(),
            format!("host_pass:{id}:{host_pass}").as_bytes(),
        );
        let token_digest = sign(cfg.secret(), format!("token:{id}:{token}").as_bytes());
        let mut info = MeetingInfo {
            meeting_id: id,
            meeting_code: digits.to_owned(),
            formatted_code: code.formatted(),
            title: req.title.trim().to_owned(),
            host_display_name: req
                .host_display_name
                .filter(|s| !s.trim().is_empty())
                .or_else(|| user.clone())
                .unwrap_or_else(|| "Host".into()),
            host_user_id: user,
            live_started_at_ms: None,
            server_now_ms: None,
            recording_active: false,
            recording_by_name: None,
            // A ticket or a start time alone does not make a room live.
            status: MeetingStatus::Scheduled,
            guest_join_policy: req.guest_join_policy,
            locked: false,
            guest_screen_share_allowed: true,
            has_passcode: true,
            has_host_passcode: true,
            host_passcode: None,
            passcode: None,
            pwd_token: None,
            join_url: cfg.join_url(digits),
            deep_link_url: format!("hagency://meet/{digits}"),
            participant_count: 0,
            scheduled_start_ms: req.scheduled_start_ms,
            scheduled_end_ms: req.scheduled_end_ms,
            matrix_room_id: req.matrix_room_id,
        };
        let record = Stored {
            revision: (now_ms(), cfg.meet_node_id.clone()),
            allow_self_unmute: true,
            info: info.clone(),
            rtc,
            pass_digest,
            host_pass_digest,
            token_digest,
        };
        tx.execute(
            "INSERT OR REPLACE INTO meetings(code,id,data) VALUES(?,?,?)",
            params![digits, info.meeting_id, serde_json::to_string(&record)?],
        )?;
        tx.commit()?;
        info.server_now_ms = Some(now_ms());
        info.passcode = Some(pass);
        info.host_passcode = Some(host_pass);
        info.pwd_token = Some(token);
        Ok((record, info))
    }
    // Never resurrect an ended instance or overwrite an unrelated active code.
    pub fn upsert_replicated(&self, record: &Stored) -> Result<bool> {
        if record.rtc {
            return Ok(true);
        }
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM meetings WHERE code=? AND id<>? AND ended_ms IS NOT NULL",
            params![record.info.meeting_code, record.info.meeting_id],
        )?;
        let changed = tx.execute(
            "INSERT INTO meetings(code,id,data) VALUES(?,?,?)
            ON CONFLICT(code) DO UPDATE SET data=excluded.data
            WHERE meetings.id=excluded.id AND meetings.ended_ms IS NULL",
            params![
                record.info.meeting_code,
                record.info.meeting_id,
                serde_json::to_string(record)?
            ],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    }
    pub fn ended(&self) -> Result<Vec<(String, String)>> {
        let mut st = self
            .0
            .prepare("SELECT code,id FROM meetings WHERE ended_ms>=?")?;
        let rows = st.query_map([now_ms() - COOLDOWN_MS], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn bans(&self, id: &str) -> Result<Vec<String>> {
        let mut st = self
            .0
            .prepare("SELECT identity FROM banned_identities WHERE meeting_id=?")?;
        let rows = st.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn update(&self, record: &Stored) -> Result<()> {
        self.0.execute(
            "UPDATE meetings SET data=?,ended_ms=? WHERE id=?",
            params![
                serde_json::to_string(record)?,
                (record.info.status == MeetingStatus::Ended).then(now_ms),
                record.info.meeting_id
            ],
        )?;
        Ok(())
    }
    // Signed claims identify a meeting code, which can be reused. Bind the peer
    // to the actual meeting instance and original ban identity, never the raw ticket.
    pub fn admit(&self, id: &str, peer_id: &str, identity: &str, expires_ms: i64) -> Result<()> {
        self.0.execute(
            "INSERT INTO admissions(meeting_id,peer_id,identity,expires_ms) VALUES(?,?,?,?)",
            params![id, peer_id, identity, expires_ms],
        )?;
        Ok(())
    }

    pub fn admission(&self, id: &str, peer_id: &str, now: i64) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT identity FROM admissions WHERE meeting_id=? AND peer_id=? AND expires_ms>?",
                params![id, peer_id, now],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn prune_admissions(&self, now: i64) -> Result<()> {
        self.0
            .execute("DELETE FROM admissions WHERE expires_ms<=?", [now])?;
        Ok(())
    }

    pub fn ban(&self, id: &str, identity: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO banned_identities VALUES(?,?)",
            [id, identity],
        )?;
        Ok(())
    }
    pub fn banned(&self, id: &str, identity: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM banned_identities WHERE meeting_id=? AND identity=?)",
            [id, identity],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_cooldown_and_pmi_reservation() {
        let db = Store::open(Path::new(":memory:")).unwrap();
        db.0.execute("INSERT INTO meetings VALUES('a','id','{}',1000)", [])
            .unwrap();
        assert!(!Store::available(&db.0, "a", 999 + COOLDOWN_MS).unwrap());
        assert!(Store::available(&db.0, "a", 1000 + COOLDOWN_MS).unwrap());
        db.0.execute("INSERT INTO pmi_bindings VALUES('user','a')", [])
            .unwrap();
        assert!(!Store::available(&db.0, "a", 1000 + COOLDOWN_MS).unwrap());
    }
}
