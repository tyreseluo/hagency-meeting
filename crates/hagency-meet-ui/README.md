# Hagency Meet native widgets

Call `hagency_meet_ui::script_mod(vm)` after `makepad_widgets::script_mod(vm)` and before registering the application UI. Import `mod.widgets.*` in the application script. Use the generated widget accessors with `cx` and `ids!(...)`, then `borrow_mut()` for Rust setters.

The host forwards Makepad events, including `Event::Actions`, to the widget tree. It receives app actions through `cx.action`. Inspect each action with `action.downcast_ref::<MeetUiAction>()`. Actions can contain invitation credentials and chat text. Keep them out of logs.

- **MeetingHubView** accepts `set_server_url`, `set_personal_meeting_id`, `set_meetings`, `set_matrix_room` and `set_clipboard_hint`. Pass clipboard text only after obtaining it through the platform. The user chooses whether to fill in a detected meeting. A scheduled start is expressed in Unix milliseconds and duration in minutes. Open a Matrix room picker when sharing is requested without a room ID.
- **PreJoinLobbyView** receives `set_devices_enabled`, `set_device_label`, `set_microphone_level` (0–1), and `set_frame` or `set_rgba`. Hold the original join context in the host until `Join` or `CancelPreJoin`. The host handles permission requests, device selection and stopping preview capture.
- **MeetingStageView** fills a desktop secondary window or a full-screen mobile page. Call `set_meeting` first. Pass the verified security mode via `set_security`, the local peer ID via `set_local_peer`, and update `set_host`, `set_locked`, `set_media`, `set_participants` and `set_waiting` from the session. Waiting entries are pairs of wait ID and display name. Relay chat broadcasts with `push_chat`. After layout or roster changes, `visible_tracks()` reports the current peer IDs and screen-share flags for video subscriptions. Deliver decoded NV12 frames to `set_frame` on the UI thread. The server enforces host privileges. Reapply actual media and route state if a device request fails.
- **MeetingMiniPipView** fills a desktop mini-window. On mobile, mount it in a parent-sized overlay above the application. The visible card snaps inside the safe area. Override the platform default with `set_overlay`. Supply the active participant with `set_speaker`, then their camera frames via `set_frame`. Window lifetime and minimize/restore transitions belong to the host.
- **TimelineMeetingCard** binds `org.hagency.meeting.invite` through `set_invite`. Apply subsequent `org.hagency.meeting.state` content through `set_state`. A false return means the meeting code did not match.

## Pre-join fields

Use the lobby's own `heading`, `display_name`, `passcode_group` and `passcode` widgets. Initialize the preview with `set_display_name` and the meeting badge with `set_meeting_code`. An empty code hides the badge. Read both input values from the lobby when handling `Join`.

## Member controls and chat

Handle `MeetUiAction::SetHandRaised(bool)` through the session and call `set_hand_raised` to confirm or revert the optimistic UI. The local roster entry also updates the hand button. Set the local peer ID to enable this synchronization. The stage reads the initial guest sharing policy from `MeetingInfo`. Apply policy changes through `set_guest_screen_share_allowed` after the server confirms them. Forward host controls including `RequestUnmute`, `AdmitAllWaiting`, and `SetGuestScreenShare` to the server.

Pass the original sender display name to `push_chat`. Only a unique roster match to the local peer receives the local message tint. Unread messages are marked until the chat drawer opens.

## Screen sharing

Call `MeetingStageView::set_screen_share_sources` with stable, unique source IDs. Refresh the list when a window or display disappears. A removed selection must be picked again.

- With no sources, the stage requests the platform default via `SetScreenSharing(true)`.
- With one source, the stage sends `StartScreenShareWithSource { source_id }` immediately. With several sources, it sends the same single action after confirmation in the picker.
- Both stop buttons send `SetScreenSharing(false)`.

The stage updates optimistically. Start or stop capture in the host, then pass the actual device and sharing state to `set_media`, including after permission denial or an external stop.

Run `CARGO_INCREMENTAL=0 cargo test -p hagency-meet-ui` for headless script, draw, texture and interaction checks. Native media devices and operating system windows require host integration tests.
