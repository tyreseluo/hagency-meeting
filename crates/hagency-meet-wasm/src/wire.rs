#[cfg(not(target_arch = "wasm32"))]
use makepad_wasm_bridge::*;
#[cfg(target_arch = "wasm32")]
use makepad_widgets::makepad_wasm_bridge::*;

#[derive(FromWasm)]
pub struct FromWasmMeetCommand {
    pub data: WasmDataU8,
}

#[derive(ToWasm)]
pub struct ToWasmMeetEvent {
    pub data: WasmDataU8,
}
#[test]
fn host_message_ids() {
    let host = include_str!("../../hagency-meet-web/host/meet_wasm_host.js");
    let command = FromWasmMeetCommand::live_id();
    let event = ToWasmMeetEvent::live_id();
    for (name, id) in [("COMMAND_ID", command), ("EVENT_ID", event)] {
        assert!(host.contains(&format!("const {name} = [{}, {}]", id.lo(), id.hi())));
    }
    assert_eq!([command.lo(), command.hi()], [2500296360, 15548]);
    assert_eq!([event.lo(), event.hi()], [2877261108, 5965]);
}

pub fn send(cx: &mut makepad_widgets::Cx, command: serde_json::Value) {
    #[cfg(target_arch = "wasm32")]
    cx.os.from_wasm(FromWasmMeetCommand {
        data: WasmDataU8::from_vec_u8(serde_json::to_vec(&command).expect("JSON command")),
    });
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (cx, command);
}
