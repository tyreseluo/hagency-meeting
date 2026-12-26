//! Local, trusted executables only. No shell interpolation or remotely supplied paths.
use super::*;
use crate::{ApprovedAction, TaskGuard};
use serde_json::{json, Value};
use std::{
    env, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};

const RPC_LIMIT: u64 = 8 * 1024 * 1024;
const LINE_LIMIT: u64 = 128 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}
fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "agent cancelled")
}
async fn line(
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    max: u64,
) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader.take(max + 1).read_until(b'\n', &mut buf).await?;
    if n == 0 {
        return Ok(None);
    }
    if n as u64 > max {
        return Err(invalid("agent line too long"));
    }
    Ok(Some(
        String::from_utf8(buf).map_err(|_| invalid("invalid UTF-8"))?,
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub enum FreefallStatus {
    Ready { path: PathBuf, version: String },
    MissingBinary { install_hint: String },
    PermissionMissing { detail: String },
}
pub struct FreefallProbe;
impl FreefallProbe {
    pub fn discover() -> Option<PathBuf> {
        if let Some(bin) = env::var_os("HAGENCY_FREEFALL_BIN") {
            return executable(PathBuf::from(bin));
        }
        let name = if cfg!(windows) {
            "freefall.exe"
        } else {
            "freefall"
        };
        env::split_paths(&env::var_os("PATH")?).find_map(|dir| executable(dir.join(name)))
    }
    pub async fn doctor() -> FreefallStatus {
        match Self::discover() {
            Some(path) => Self::check(&path).await,
            None => FreefallStatus::MissingBinary {
                install_hint: "Install Freefall and set HAGENCY_FREEFALL_BIN to the executable"
                    .into(),
            },
        }
    }
    pub async fn check(path: &Path) -> FreefallStatus {
        match timeout(DEFAULT_TIMEOUT, doctor(path)).await {
            Ok(Ok(version)) => FreefallStatus::Ready {
                path: path.into(),
                version,
            },
            Ok(Err(e)) => FreefallStatus::PermissionMissing {
                detail: e.to_string(),
            },
            Err(_) => FreefallStatus::PermissionMissing {
                detail: "doctor timed out".into(),
            },
        }
    }
}
fn executable(path: PathBuf) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata().ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    path.canonicalize().ok()
}
async fn doctor(path: &Path) -> io::Result<String> {
    let mut child = Command::new(path)
        .arg("doctor")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut version = None;
    while let Some(s) = line(&mut reader, LINE_LIMIT).await? {
        let lower = s.to_lowercase();
        if lower.starts_with("freefall ") {
            version = s.split_whitespace().nth(1).map(String::from)
        }
        if [
            "accessibility",
            "screen recording",
            "post events",
            "input monitoring",
            "permission",
        ]
        .iter()
        .any(|key| lower.contains(key))
            && ["missing", "denied", "not granted", "required"]
                .iter()
                .any(|word| lower.contains(word))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Freefall reports missing desktop permissions",
            ));
        }
    }
    if !child.wait().await?.success() {
        return Err(invalid("freefall doctor failed"));
    }
    Ok(version.unwrap_or_else(|| "unknown".into()))
}

fn tool_data(raw: Value) -> io::Result<Value> {
    if let Some(data) = raw.get("structuredContent") {
        return Ok(data.clone());
    }
    if let Some(text) = raw["content"][0]["text"].as_str() {
        return Ok(serde_json::from_str(text)?);
    }
    Ok(raw)
}

pub struct FreefallMcpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    seq: u64,
    timeout: Duration,
    tools: Vec<String>,
}
impl FreefallMcpSession {
    pub async fn start(path: &Path) -> io::Result<Self> {
        let mut cmd = Command::new(path);
        cmd.arg("mcp");
        Self::spawn(cmd, DEFAULT_TIMEOUT).await
    }
    pub async fn spawn(mut cmd: Command, limit: Duration) -> io::Result<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut this = Self {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            seq: 0,
            timeout: limit,
            tools: vec![],
        };
        let init = this
            .rpc(
                "initialize",
                json!({
                    "protocolVersion":"2025-06-18",
                    "capabilities":{},
                    "clientInfo":{"name":"hagency","version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        if init["protocolVersion"] != "2025-06-18" || !init["capabilities"]["tools"].is_object() {
            return Err(invalid(
                "unsupported MCP version or missing tools capability",
            ));
        }
        timeout(
            limit,
            this.write(json!({"jsonrpc":"2.0","method":"notifications/initialized"})),
        )
        .await??;
        let list = this.rpc("tools/list", json!({})).await?;
        this.tools = list["tools"]
            .as_array()
            .ok_or_else(|| invalid("missing MCP tools"))?
            .iter()
            .filter_map(|v| v["name"].as_str().map(String::from))
            .collect();
        Ok(this)
    }
    pub fn tools(&self) -> &[String] {
        &self.tools
    }
    async fn write(&mut self, value: Value) -> io::Result<()> {
        let mut data = serde_json::to_vec(&value)?;
        data.push(b'\n');
        self.stdin.write_all(&data).await?;
        self.stdin.flush().await
    }
    async fn rpc(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.seq += 1;
        let id = self.seq;
        let response = timeout(self.timeout, async {
            self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
                .await?;
            loop {
                let data = line(&mut self.stdout, RPC_LIMIT)
                    .await?
                    .ok_or_else(|| invalid("MCP EOF"))?;
                let packet: Value = serde_json::from_str(&data)?;
                if packet["jsonrpc"] != "2.0" {
                    return Err(invalid("bad RPC version"));
                }
                if packet.get("id").is_none() && packet["method"].is_string() {
                    continue;
                }
                if packet["id"] != id {
                    return Err(invalid("unexpected response id"));
                }
                if packet.get("error").is_some() || packet["result"]["isError"] == true {
                    return Err(invalid("MCP tool error"));
                }
                return packet
                    .get("result")
                    .cloned()
                    .ok_or_else(|| invalid("missing RPC result"));
            }
        })
        .await;
        if response.is_err() {
            let _ = self.child.kill().await;
        }
        response?
    }
    async fn call(&mut self, guard: &mut TaskGuard, name: &str, args: Value) -> io::Result<Value> {
        if !self.tools.iter().any(|t| t == name) {
            return Err(invalid("tool not advertised"));
        }
        tokio::select! {
            biased;
            _=guard.cancelled()=>{
                self.stop().await;
                Err(stopped())
            },
            result=self.rpc("tools/call",json!({"name":name,"arguments":args}))=>result
        }
    }
    pub async fn observe(&mut self, guard: &mut TaskGuard) -> io::Result<Value> {
        self.call(guard, "freefall_observe", json!({})).await
    }
    /// For a planning-only MCP adapter. Stock Freefall also supports dry-run task planning.
    pub async fn plan(
        &mut self,
        guard: &mut TaskGuard,
        goal: &str,
    ) -> io::Result<Vec<PlannedDesktopStep>> {
        if goal.trim().is_empty() || goal.len() > 4096 {
            return Err(invalid("goal too long"));
        }
        let raw = if self.tools.iter().any(|s| s == "freefall_plan") {
            self.call(guard, "freefall_plan", json!({"goal":goal}))
                .await?
        } else {
            self.call(
                guard,
                "freefall_run_task",
                json!({"text":goal,"mode":"dry-run"}),
            )
            .await?
        };
        let data = tool_data(raw)?;
        if let Some(steps) = data.get("steps") {
            let steps: Vec<PlannedDesktopStep> = serde_json::from_value(steps.clone())?;
            if steps.is_empty() || steps.len() > 256 || steps.iter().any(|step| !step.valid()) {
                return Err(invalid("invalid MCP plan"));
            }
            return Ok(steps);
        }
        let id = data["task_id"]
            .as_u64()
            .ok_or_else(|| invalid("no structured plan returned"))?;
        // A stock Freefall preview is asynchronous. Keep the stop guard active
        // throughout the task. Its notes are observations, never commands.
        let result = timeout(self.timeout, self.wait_preview(guard, id)).await;
        match result {
            Ok(Ok(steps)) => Ok(steps),
            Ok(Err(e)) => {
                if e.kind() != io::ErrorKind::Interrupted {
                    self.stop().await;
                }
                Err(e)
            }
            Err(_) => {
                self.stop().await;
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Freefall task timed out",
                ))
            }
        }
    }
    async fn wait_preview(
        &mut self,
        guard: &mut TaskGuard,
        id: u64,
    ) -> io::Result<Vec<PlannedDesktopStep>> {
        loop {
            let status = tool_data(
                self.call(guard, "freefall_task_status", json!({"id":id}))
                    .await?,
            )?;
            match status.get("outcome") {
                Some(Value::Null) => {
                    tokio::select! {
                        _ = guard.cancelled() => {
                            self.stop().await;
                            return Err(stopped());
                        }
                        _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                    }
                }
                Some(Value::String(s)) if s == "completed" || s == "needs_input" => {
                    let mut steps = Vec::new();
                    if let Some(notes) = status["notes"].as_array() {
                        for note in notes.iter().filter_map(|n| n.as_str()).take(256) {
                            let step = PlannedDesktopStep::new(note, DesktopAction::Preview);
                            if step.valid() {
                                steps.push(step);
                            }
                        }
                    }
                    if steps.is_empty() {
                        steps.push(PlannedDesktopStep::new(
                            format!("Freefall dry-run #{id} · {s}"),
                            DesktopAction::Preview,
                        ));
                    }
                    return Ok(steps);
                }
                _ => return Err(invalid("Freefall task stopped or unavailable")),
            }
        }
    }
    pub async fn execute(&mut self, mut job: ApprovedAction) -> io::Result<Value> {
        let DesktopAction::Mcp { line } = job.action else {
            return Err(invalid("not an MCP action"));
        };
        self.call(&mut job.guard, "freefall_act", json!({"lines":[line]}))
            .await
    }
    /// Use a dedicated server per lease. Never stop unrelated users' tasks.
    pub async fn stop(&mut self) {
        if self.tools.iter().any(|s| s == "freefall_stop") {
            let _ = timeout(
                Duration::from_millis(150),
                self.rpc("tools/call", json!({"name":"freefall_stop","arguments":{}})),
            )
            .await;
        }
        let _ = self.child.kill().await;
    }
}

pub struct FreefallCliRunner {
    path: PathBuf,
    positional: bool,
    pub timeout: Duration,
}
impl FreefallCliRunner {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            positional: false,
            timeout: DEFAULT_TIMEOUT,
        }
    }
    /// Trusted single-action JSONL adapters whose last argument is positional.
    pub fn positional(path: impl Into<PathBuf>) -> Self {
        Self {
            positional: true,
            ..Self::new(path)
        }
    }
    pub async fn plan(
        &self,
        guard: &mut TaskGuard,
        goal: &str,
        on_step: impl FnMut(PlannedDesktopStep),
    ) -> io::Result<()> {
        self.run(guard, goal, false, on_step).await
    }
    pub async fn execute(
        &self,
        mut job: ApprovedAction,
        on_step: impl FnMut(PlannedDesktopStep),
    ) -> io::Result<()> {
        let DesktopAction::Cli { goal } = job.action else {
            return Err(invalid("not a CLI action"));
        };
        self.run(&mut job.guard, &goal, true, on_step).await
    }
    async fn run(
        &self,
        guard: &mut TaskGuard,
        goal: &str,
        live: bool,
        mut on_step: impl FnMut(PlannedDesktopStep),
    ) -> io::Result<()> {
        if goal.trim().is_empty()
            || goal.len() > 4096
            || goal.starts_with('-')
            || goal.contains(['\r', '\n', '\0'])
        {
            return Err(invalid("invalid goal"));
        }
        if !guard.active() {
            return Err(stopped());
        }
        let mut cmd = Command::new(&self.path);
        cmd.arg("run")
            .arg(if live { "--live" } else { "--dry-run" });
        if !self.positional {
            if live {
                cmd.args(["--max-turns", "1"]);
            }
            cmd.arg("--text");
        }
        let mut child = cmd
            .arg(goal)
            .kill_on_drop(true)
            .stdin(if live && !self.positional {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut cancel = guard.clone();
        let stream = async {
            let mut count = 0;
            while let Some(s) = line(&mut reader, LINE_LIMIT).await? {
                if !guard.active() {
                    return Err(stopped());
                }
                let s = s.trim();
                if s.is_empty() {
                    continue;
                }
                count += 1;
                if count > 256 {
                    return Err(invalid("too many steps"));
                }
                let step = if s.starts_with('{') {
                    serde_json::from_str(s)?
                } else {
                    PlannedDesktopStep::new(s, DesktopAction::Preview)
                };
                if !step.valid() {
                    return Err(invalid("invalid step"));
                }
                on_step(step);
            }
            if !child.wait().await?.success() {
                return Err(invalid("freefall run failed"));
            }
            Ok(())
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(stopped()),
            result = timeout(self.timeout, stream) => result?
        }
    }
}
