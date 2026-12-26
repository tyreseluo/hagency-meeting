//! The hub serializes changes to the live meeting index and its SQLite backing store.
//! Persist only credential verifiers. A meeting instance has a new id even on PMI reuse.
use crate::{
    auth::{matches_digest, random_id, sign},
    now_ms, ApiError, Config, Result,
};
use hagency_meet_proto::{CreateMeetingRequest, MeetingCode, MeetingInfo, MeetingStatus};
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

const COOLDOWN_MS: i64 = 72 * 60 * 60 * 1000;

#[derive(Serialize, Deserialize)]
pub(crate) struct Stored {
    pub info: MeetingInfo,
    pub rtc: bool,
    pass_digest: String,
    token_digest: String,
}

impl Stored {
    pub fn accepts(&self, cfg: &Config, pass: Option<&str>, token: Option<&str>) -> bool {
        let id = &self.info.meeting_id;
        let pass_ok = pass.is_some_and(|p| {
            matches_digest(
                &sign(cfg.secret(), format!("pass:{id}:{p}").as_bytes()),
                &self.pass_digest,
            )
        });
        let token_ok = token.is_some_and(|t| {
            matches_digest(
                &sign(cfg.secret(), format!("token:{id}:{t}").as_bytes()),
                &self.token_digest,
            )
        });
        pass_ok || token_ok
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
            out.push(serde_json::from_str(&row?)?);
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
    fn allocate(conn: &Connection, pmi: bool, user: &str) -> Result<MeetingCode> {
        if pmi {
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
        let range = if pmi {
            90_000_000..100_000_000
        } else {
            10_000_000..90_000_000
        };
        for _ in 0..64 {
            let prefix = rand::rngs::OsRng.gen_range(range.clone());
            let code =
                MeetingCode::from_prefix8(&prefix.to_string()).map_err(|_| ApiError::INTERNAL)?;
            if Self::available(conn, code.digits(), now_ms())? {
                if pmi {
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
        user: String,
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
        let pass = req
            .passcode
            .unwrap_or_else(|| format!("{:06}", rand::rngs::OsRng.gen_range(0..1_000_000)));
        if pass.len() != 6 || !pass.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ApiError::bad("invalid_passcode"));
        }
        let tx = self.0.transaction()?;
        let code = Self::allocate(&tx, req.use_pmi, &user)?;
        let digits = code.digits();
        let id = random_id();
        let token = crate::auth::invite_token(cfg.secret(), digits, &pass);
        let pass_digest = sign(cfg.secret(), format!("pass:{id}:{pass}").as_bytes());
        let token_digest = sign(cfg.secret(), format!("token:{id}:{token}").as_bytes());
        let mut info = MeetingInfo {
            meeting_id: id,
            meeting_code: digits.to_owned(),
            formatted_code: code.formatted(),
            title: req.title.trim().to_owned(),
            host_display_name: req.host_display_name.unwrap_or_else(|| user.clone()),
            host_user_id: Some(user),
            status: if req.scheduled_start_ms.is_some_and(|start| start > now) {
                MeetingStatus::Scheduled
            } else {
                MeetingStatus::Live
            },
            guest_join_policy: req.guest_join_policy,
            locked: false,
            guest_screen_share_allowed: false,
            has_passcode: true,
            passcode: None,
            pwd_token: None,
            join_url: format!(
                "{}/j/{digits}",
                cfg.meet_public_base_url.as_str().trim_end_matches('/')
            ),
            deep_link_url: format!("hagency://meet/{digits}"),
            participant_count: 0,
            scheduled_start_ms: req.scheduled_start_ms,
            scheduled_end_ms: req.scheduled_end_ms,
            matrix_room_id: req.matrix_room_id,
        };
        let record = Stored {
            info: info.clone(),
            rtc,
            pass_digest,
            token_digest,
        };
        tx.execute(
            "INSERT OR REPLACE INTO meetings(code,id,data) VALUES(?,?,?)",
            params![digits, info.meeting_id, serde_json::to_string(&record)?],
        )?;
        tx.commit()?;
        info.join_url.push_str(&format!("?pwd={token}"));
        info.deep_link_url.push_str(&format!("?pwd={token}"));
        info.passcode = Some(pass);
        info.pwd_token = Some(token);
        Ok((record, info))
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
