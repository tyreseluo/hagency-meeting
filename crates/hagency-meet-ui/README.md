# Hagency Meet native widgets

Call `hagency_meet_ui::script_mod(vm)` after `makepad_widgets::script_mod(vm)` and before registering the application UI. Import `mod.widgets.*` in the application script. Use the generated widget accessors with `cx` and `ids!(...)`, then `borrow_mut()` for Rust setters.

The host forwards Makepad events, including `Event::Actions`, to the widget tree. It receives app actions through `cx.action`. Inspect each action with `action.downcast_ref::<MeetUiAction>()`. Actions can contain invitation credentials and chat text. Keep them out of logs.

- **MeetingHubView** accepts `set_server_url`, `set_personal_meeting_id` and `set_meetings`. Quick meetings emit `StartQuickMeeting`. The other three launch cards request standalone dialogs. The host owns their windows or mobile modal presentation.
- **JoinMeetingDialogView** opens on `OpenJoinDialog`. Call `prepare(cx, display_name, share_screen_immediately)` before supplying clipboard text via `set_clipboard_hint`. The user chooses whether to fill the detected invitation. For remembered PINs, read `typed_meeting_code(cx)` and return a matching lookup with `set_remembered_passcode(cx, &code, pass)`. The dialog skips nonempty fields and clears an automatically filled PIN when the code changes. Handle `JoinDirect` in the host and use `set_error` for failures.
- **ScheduleMeetingDialogView** opens on `ScheduleMeetingRequested`. Use `set_matrix_room` to identify the destination. The user chooses a six-digit meeting PIN. Forward the separate optional `Schedule.host_passcode` to the server. A blank field yields `None` for server generation. `Schedule` carries a start in Unix milliseconds and duration in minutes. Open a Matrix room picker when sharing is requested without a room ID. Both dialogs emit `CloseModalDialog` on cancellation.
- **PreJoinLobbyView** receives `set_devices_enabled`, `set_device_label`, `set_microphone_level` (0–1), and `set_frame` or `set_rgba`. Hold the original join context in the host until `Join` or `CancelPreJoin`. The host handles permission requests, device selection and stopping preview capture.
- **MeetingStageView** fills a desktop secondary window or a full-screen mobile page. Call `set_meeting` first. Pass the verified security mode via `set_security`, the local peer ID via `set_local_peer`, and update `set_local_role`, `set_locked`, `set_media`, `set_participants` and `set_waiting` from the session. Waiting entries are pairs of wait ID and display name. Relay chat broadcasts with `push_chat`. After layout or roster changes, `visible_tracks()` reports the current peer IDs and screen-share flags for video subscriptions. Deliver decoded NV12 frames to `set_frame` on the UI thread. The server enforces host privileges. Reapply actual media and route state if a device request fails.
- For a desktop window with native caption controls, call `set_integrated_titlebar(cx, true, left_inset, right_inset)` on the stage. Reserve the width of those controls in logical points. In a window drag query, use `is_header_drag_point(cx, abs)`. Map `Some(true)` to a draggable caption, leave `Some(false)` to the buttons, and use the normal hit test for `None`.
- **MeetingMiniPipView** fills a desktop mini-window. Use a transparent window and clear the pass to transparent black so the speaker tile defines the only rounded edge. On mobile, mount it in a parent-sized overlay above the application. The visible card snaps inside the safe area. Override the platform default with `set_overlay`. Supply the active participant with `set_speaker`, then their camera frames via `set_frame`. Window lifetime and minimize/restore transitions belong to the host.
- **TimelineMeetingCard** binds `org.hagency.meeting.invite` through `set_invite`. Apply subsequent `org.hagency.meeting.state` content through `set_state`. A false return means the meeting code did not match. For live counts, match the event to `meeting_code()` before calling `set_live_status`.

## Joining from a room

The timeline card displays the formatted meeting code and the participant passcode, when present. For older events, call `set_known_passcode(cx, Some(pin))` after `set_invite` using the room cache for this meeting. Pass `None` to clear it. Copy includes both fields when a PIN is available. Handle `JoinFromTimelineCard { meeting_code, passcode, pwd_token }` by joining directly with the current profile and device settings. Ended cards disable joining. Keep host credentials out of room messages and the participant passcode cache.

## Device selection, recording and handover

Use `set_device_options` to provide each device list in host order. `PickDevice` carries the selected zero-based index. The lobby updates immediately. On failure, restore the actual selection and call `show_toast(cx, message, true)`. Both the lobby and stage replace any previous notice and dismiss it after 3.2 seconds.

Handle `ToggleRecording` in the host. Update `set_recording_state` with local and room-wide state so a remote recording can show a badge without changing the local button to stop. Mirror the local sharing flag to PiP with `set_screen_sharing`. Route pending requests to the active stage or PiP via `set_screen_share_request`. On `RespondScreenShareTakeover`, relay the request ID and decision and clear both views with `None`. Also clear both views when a request expires.

## Pre-join fields

The preview mic and camera buttons mirror the form toggles and emit `SetMicrophone` and `SetCamera`. Call `set_devices_enabled` to synchronize both pairs after device changes. The quick controls hide while a device menu is open.

Use the lobby's own `heading`, `display_name`, `passcode_group` and `passcode` widgets. Initialize the preview with `set_display_name` and the meeting badge with `set_meeting_code`. An empty code hides the badge. Read both input values from the lobby when handling `Join`.

## Roles, microphone permissions and host claims

Update `set_local_role(cx, role)` on role changes. Legacy `set_host(true)` preserves an existing cohost role. Hosts and cohosts can mute everyone, optionally prohibiting self-unmute through `MuteAll { allow_self_unmute: false }`. Relay `SetPeerUnmuteAllowed` for individual restrictions. Cohosts can moderate members and guests. Hosts can also moderate cohosts, assign or revoke cohost status through `SetCoHost`, and end the meeting for everyone.

Apply `set_self_unmute_blocked(cx, blocked)` when microphone permissions change. A blocked attempt still emits `SetMicrophone(true)` for the host app to handle through the session. The stage keeps the mic muted until actual state arrives through `set_media`.

Relay `ClaimHost { host_passcode }` to the server. Wait for approval before updating the role and calling `set_host_passcode(cx, Some(pin))`. A private `MeetingInfo.host_passcode` can also initialize this field. Only the current host sees the copyable PIN. Demotion clears it. Never log these actions or include this PIN in invitations.

## Member controls and chat

Handle `MeetUiAction::SetHandRaised(bool)` through the session and call `set_hand_raised` to confirm or revert the optimistic UI. The local roster entry also updates the hand button. Set the local peer ID to enable this synchronization. The stage reads the initial guest sharing policy from `MeetingInfo`. Apply policy changes through `set_guest_screen_share_allowed` after the server confirms them. Forward host controls including `RequestUnmute`, `AdmitAllWaiting`, and `SetGuestScreenShare` to the server.

Pass the original sender display name to `push_chat`. Only a unique roster match to the local peer receives the local message tint. Unread messages are marked until the chat drawer opens.

## Screen sharing

Call `MeetingStageView::set_screen_share_sources` with stable, unique source IDs. Refresh the list when a window or display disappears. A removed selection must be picked again.

- With no sources, the stage requests the platform default via `SetScreenSharing(true)`.
- With one source, the stage sends `StartScreenShareWithSource { source_id }` immediately. With several sources, the user must select a source and confirm, or click the same card twice within 400 ms. Opening the picker emits no action.
- Both stop buttons send `SetScreenSharing(false)`.

Supply targets with `ScreenShareSource::new(id, title, is_display)`. When `is_source_picker_open()` becomes true or `RefreshScreenShareSources` arrives, refresh the list with `.with_thumbnail(width, height, rgba)` for each available preview. Use tightly packed RGBA8. Missing or invalid previews show a display or window icon. The picker releases its textures on close.

Handle `SetScreenShareQuality(mode)` in the host. Call `set_screen_share_quality(cx, mode, active_tier)` after each encoder change so the banner reflects the current automatic tier. Read the user's preference with `screen_share_quality_mode()`.

The stage updates optimistically. Start or stop capture in the host, then pass the actual device and sharing state to `set_media`, including after permission denial or an external stop.

Run `CARGO_INCREMENTAL=0 cargo test -p hagency-meet-ui` for headless script, draw, texture and interaction checks. Native media devices and operating system windows require host integration tests.

## Meeting advisor

The AI 参谋 drawer belongs to `MeetingStageView`. Bind it after `set_meeting`. Changing the meeting ID clears the prompt, replies and task cards. Discard stale callbacks before updating the new stage.

- Populate `UiAdvisorState` from the room session and call `set_advisor_state(cx, listening, thinking, &topic)`. Forward `SetAdvisorListening(bool)` to the session and refresh the confirmed state.
- Map `AskMeetingAdvisor { prompt }` to `GiveOpinion`. Map `RequestAdvisorCatchUp` to `CatchMeUp` with the authenticated local peer ID. Call `push_advisor_reply(cx, title, body, is_private)` on the UI thread. Only send private replies to the requester's stage. The drawer shows the latest 50 replies as text.
- For each non-dismissed task supply `UiAgentTaskProposal { proposal_id, target_label, title, detail, meta, dispatched }` using the target's label, full instruction, timestamp and speaker from `meta()`, and confirmed delivery status. Call `set_task_proposals(cx, proposals)` with the room snapshot.
- Route `ApproveAdvisorTask { proposal_id }` and `DismissAdvisorTask { proposal_id }` to the matching session. Resubmit a snapshot when the action completes, including on error to enable retry. Use `show_toast` to surface delivery failures. The widget never calls a model or sends tasks itself.

## Joining and network feedback

- Call `MeetingHubView::set_busy_action(cx, Some("quick"))` or pass the selected meeting code before starting an asynchronous request. The selected action stays disabled across agenda refreshes. Pass `None` on success, failure or cancellation.
- On timeline join, call `TimelineMeetingCard::set_joining(cx, true)` and clear it on completion. A new invitation or status update also resets the button.
- Supply the meeting to `MeetingStageView::set_meeting`, then call `set_connecting_state(cx, true, detail)` as connection phases change. Pass `false` when media is ready or connection ends. An empty detail selects the default connecting message.
- Feed `set_network_quality(cx, UiNetworkQuality)` with the latest room snapshot. Loss is in percentage points, bitrates in decimal kbps and delays in milliseconds. Unknown timings use `None`. Bars run from 0 (measuring) to 4 (excellent). The header opens a live details card. The widget does not initiate network probes.

The SVGs in `resources/icons` are embedded during registration. They use Hagency Desktop's video, mic, mic-off and user-plus assets and matching Lucide icons from `lucide-static` 0.545.0. See [the included license](resources/icons/LICENSE). Keep the invisible first path and the 1.75-unit stroke when updating artwork. Register each new icon in both `MeetGlyph` and `ICONS` in `src/icons.rs`.

## Personal agents and private voice

Call `MeetingStageView::set_personal_agents(cx, options)` with a host-confirmed list of `UiPersonalAgentOption { id, name, active }`. The advisor drawer emits `TogglePersonalAgent { agent_id, active }`. Apply the change in the host and return the new snapshot. Supply the roster fields `personal_agent_count` and `personal_agents` through `set_participants` and `MeetingMiniPipView::set_speaker`. Only the count appears on video tiles. The members drawer lists names.

The public microphone emits `SetMicrophone`. The adjacent private voice button emits `SetPrivateWhisper(bool)`. Hold Alt/Option + Space outside a text field for push-to-whisper. Releasing either key or losing focus ends a keyboard hold.

The host owns microphone capture and routing. Confirm private capture and exclusion from the public mix before calling `set_private_whisper(cx, true, level, agent_count)`. Use the confirmed recipient count and normalized private microphone level. Apply start and stop requests in order, including a release during startup. Stop routing on teardown. Call `set_private_whisper(cx, false, 0., 0)` on stop or failure. The banner reports host state and does not isolate audio itself.
