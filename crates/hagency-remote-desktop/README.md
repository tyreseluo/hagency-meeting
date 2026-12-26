# Hagency remote desktop co-pilot

This crate handles consent, normalized input, agent supervision and an optional Makepad controller. Hagency's existing screen-share track supplies the picture. No video encoder, transport, global keyboard hook or background service starts when the crate loads.

## Workspace integration

The integrator adds `crates/hagency-remote-desktop` to the workspace members. Enable `makepad-ui` in the client that displays the remote screen. The crate inherits the workspace package metadata and uses the same Makepad revision as `hagency-meet-ui`.

```toml
hagency-remote-desktop = { path = "../hagency-remote-desktop", features = ["makepad-ui"] }
```

### Host in hagency-desktop

1. Create a `RemoteDesktopSession::new(bounds, injector)` per shared display. On macOS use `MacOsCgEventInjector::main_display()` for the main display and `Arc::new(MacOsCgEventInjector::default())`. For a different screen pass its global display bounds in Quartz coordinates. Check `is_accessibility_trusted()` and surface `AccessibilityPermissionRequired` to the host. Other platforms can provide a `DesktopInputInjector` or use the portable `RecordingDryRunInjector`.
2. Serialize `RemoteDesktopMessage` with `serde_json::to_vec`. Use an authenticated, ordered DataChannel or WebSocket bound to the peer, screen and current grant. Limit incoming messages before buffering, call `RemoteDesktopMessage::decode`, then `session.receive(authenticated_peer_id, message)`. Never derive identity from the payload. Discard queued input on reconnect, revocation or screen changes. Revoke and require fresh consent on disconnect. The app owns replay protection and rate limiting. Prioritize emergency control over queued motion events.
3. Present each accepted `RequestControl` to the host using the authenticated identity, requested mode and reason. Only a local host action should call `respond_control(peer, approved, mode, ttl_secs)`. Return the resulting control message to the requester. Grants last 1–3600 seconds. The session starts in `ViewOnly`. Call `poll()` regularly even during silence to release held keys and buttons on expiry. Clipboard writes require `allow_clipboard(true)` per grant and a platform writer such as `MacOsCgEventInjector::with_clipboard`. The text limit is 64 KiB of UTF-8.
4. Feed physical Escape down edges without repeats to `press_escape(EscSource::Host, instant)` even when the stage lacks focus. The controller widget also recognizes double Escape within 450 ms. Route either local stop directly to `emergency_stop()` and transmit `ControlGrantState::EmergencyStop` to the other endpoint. Clear the UI and cancel workers before accepting a new grant. Stop is independent of task approval.

### Makepad view in hagency-meet-ui

Register `hagency_remote_desktop::script_mod(vm)` after `makepad_widgets::script_mod(vm)`. Place `copilot := RemoteDesktopCopilotView{}` in a fill-sized parent. Borrow the view with `root.widget(cx, ids!(copilot)).borrow_mut::<RemoteDesktopCopilotView>()`. Pass a decoded screen texture to `set_screen(cx, texture)`. The texture must represent the entire controlled display without baked-in padding. The image, pointer and hit tests share one UV crop. `screen_rect(cx)` gives its rendered area.

Call `set_mode(cx, session.mode(), takeover)` on confirmed state changes, where takeover means `AutopilotState::HumanTakeover`. Drain `pop_telemetry()` into `view.telemetry(cx, &event)`. For separate devices forward telemetry only to the authorized supervisor. Treat action summaries, screenshots, clipboard contents, task output and preview recordings as sensitive.

Handle typed `RemoteCopilotUiAction` values in the Makepad actions loop using `action.downcast_ref::<RemoteCopilotUiAction>()`.

| Action | Host handling |
| --- | --- |
| `RequestMode` | Request a new grant, or revoke for view-only. A button press grants no permission. |
| `Input(event)` | Send `RemoteDesktopMessage::Input(event)` to the host. Preserve press/release ordering. |
| `Start { goal, dry_run }` | Use a trusted task coordinator with the active autopilot lease. See below. |
| `Decide` | Validate the supervisor, grant and pending approval ID. Call `decide` once. |
| `ResumeAutopilot` | Call `resume_autopilot()` after manual intervention. |
| `EmergencyStop` | Immediately revoke control and notify the other endpoint. |

The generic inbound `receive` path rejects approvals, grants and resume messages. Only the trusted human supervisor path may dispatch those commands. On rejection, restore the authoritative UI and pending prompt.

The widget measures its container on draw. Hosts can also hint via `set_viewport_width(cx, width)` and query `is_mobile_layout()`. Below 720 pt the top bar stays visible when the lower sheet collapses. Trackpad mode uses relative motion. Direct mode maps the tap through the current crop. Two fingers pan and zoom within 1–5×. Tap the modifier chip once before a key, or enter one ASCII letter in the remote field and tap send. Use `set_primary_is_control(true)` for Ctrl targets. Other text is transmitted as UTF-8. Mobile takeover focuses the paused target at 2.5× or higher, clamped to screen edges. On short landscape displays, expand the sheet to reach the resume button.

## Safety brake and execution loop

For an offline preview, obtain an autopilot lease and call `start_scripted_preview(peer, "移动 0.2 0.5; 点击 0.7 0.3 支付; 输入 Hello")`. The parser supports move, click and type in Chinese and English. Unknown instructions remain descriptive previews. Dry runs and dry-run human takeovers write only to `preview().drain()`.

For a structured plan call `start_task(peer, steps, dry_run)`. While `brake().state()` is `Running`, call `advance()` **once per step**, then drain telemetry. The session checks the proposed action, target, typed text and labels before dispatch. Credential, financial, destructive, publication and system changes pause for review. Keyboard, clipboard, external agent actions and explicit confirmations also pause. Inspect `brake().pending_step()` locally before approving. Keyword detection is heuristic. Require explicit confirmation for ambiguous actions and constrain the planner to trusted apps and operations.

- `ApproveOnce` consumes the exact paused step. A stale ID cannot authorize another step.
- `HumanTakeover` releases held inputs and leaves the current action to the human. Resuming continues with the next step.
- `Abort` cancels the task. Emergency stop additionally revokes the lease.

Both `advance` and `decide` may return a single-use `ApprovedAction`. Save its ID, move it into the corresponding driver's `execute` on a separate Tokio task, and call `complete_action(id, success)` after checking the result. Keep the session event loop responsive while awaiting workers. Never hold its lock during a process call. Use `task_guard(peer)` for planning. Recheck that the guard remains active before adopting a returned plan.

### Freefall on desktop hosts

- `FreefallProbe::doctor()` checks a locally configured `HAGENCY_FREEFALL_BIN` or searches PATH. Only start trusted local executables. Provide a Tokio runtime with time and I/O enabled. Mobile builds use the controller and offline planner.
- `FreefallMcpSession::start(path)` launches `freefall mcp`. Use `spawn(command, timeout)` for compatible stdio adapters. Call `observe` and `plan` with a guard. Structured adapters can expose `freefall_plan` returning `steps`. For [Freefall's MCP tools](https://github.com/walidboulanouar/freefall/blob/main/src/freefall/mcp/__init__.py), the fallback starts a dry-run task and polls its status. Notes remain previews. Live MCP dispatch sends one approved line to `freefall_act`. Use the observed JPEG dimensions for its pixel coordinates. Use a dedicated process per lease and call `stop().await` on shutdown. An external service must implement cancellation for work it spins off.
- `FreefallCliRunner::new(path)` uses [Freefall CLI](https://github.com/walidboulanouar/freefall/blob/main/src/freefall/cli.py) arguments `run --dry-run --text <goal>` or `run --live --max-turns 1 --text <goal>`, preserving native confirmation. `positional(path)` supports trusted single-action adapters accepting `run --dry-run <goal>` and `run --live <goal>`. Each JSONL line can contain a `PlannedDesktopStep`, for example `{"summary":"Move","action":{"kind":"input","event":{"type":"mouse_move","x_norm":0.2,"y_norm":0.6}}}`. Plain lines are previews. A live CLI approval authorizes the entire invocation. The session cannot intercept internal actions generated by another process. For per-action enforcement use structured inputs, one-line MCP actions or a strictly single-action adapter.

## Verification

Run `CARGO_INCREMENTAL=0 cargo test -p hagency-remote-desktop --all-features` and `cargo clippy -p hagency-remote-desktop --all-targets --all-features -- -D warnings`. The tests use a recording injector, a local mock stdio process on Unix desktops and headless Makepad. No Accessibility grant, live agent or network meeting is required.
