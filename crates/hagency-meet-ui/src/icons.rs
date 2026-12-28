use makepad_widgets::{makepad_platform::script::res::CxScriptResourceData, *};
use std::rc::Rc;

script_mod! {
    use mod.prelude.widgets.*
    mod.widgets.MeetGlyph = {
        arrow_left: crate_resource("self://resources/icons/arrow-left.svg")
        video: crate_resource("self://resources/icons/video.svg")
        video_off: crate_resource("self://resources/icons/video-off.svg")
        mic: crate_resource("self://resources/icons/mic.svg")
        mic_off: crate_resource("self://resources/icons/mic-off.svg")
        volume_2: crate_resource("self://resources/icons/volume-2.svg")
        square_plus: crate_resource("self://resources/icons/square-plus.svg")
        calendar_plus: crate_resource("self://resources/icons/calendar-plus.svg")
        calendar: crate_resource("self://resources/icons/calendar.svg")
        monitor_up: crate_resource("self://resources/icons/monitor-up.svg")
        monitor_off: crate_resource("self://resources/icons/monitor-off.svg")
        monitor: crate_resource("self://resources/icons/monitor.svg")
        app_window: crate_resource("self://resources/icons/app-window.svg")
        shield_check: crate_resource("self://resources/icons/shield-check.svg")
        disc: crate_resource("self://resources/icons/disc.svg")
        square: crate_resource("self://resources/icons/square.svg")
        hand: crate_resource("self://resources/icons/hand.svg")
        sparkles: crate_resource("self://resources/icons/sparkles.svg")
        user_plus: crate_resource("self://resources/icons/user-plus.svg")
        users: crate_resource("self://resources/icons/users.svg")
        message_square: crate_resource("self://resources/icons/message-square.svg")
        layout_grid: crate_resource("self://resources/icons/layout-grid.svg")
        speaker_view: crate_resource("self://resources/icons/layout-spotlight.svg")
        picture_in_picture: crate_resource("self://resources/icons/picture-in-picture-2.svg")
        maximize_2: crate_resource("self://resources/icons/maximize-2.svg")
        phone_off: crate_resource("self://resources/icons/phone-off.svg")
        chevron_down: crate_resource("self://resources/icons/chevron-down.svg")
        chevron_up: crate_resource("self://resources/icons/chevron-up.svg")
        check: crate_resource("self://resources/icons/check.svg")
        square_check: crate_resource("self://resources/icons/square-check.svg")
    }
}

// Match the crate-qualified dependency, never a same-named host asset.
pub(crate) const ICONS: &[(&str, &[u8])] = &[
    (
        "arrow-left.svg",
        include_bytes!("../resources/icons/arrow-left.svg"),
    ),
    ("video.svg", include_bytes!("../resources/icons/video.svg")),
    (
        "video-off.svg",
        include_bytes!("../resources/icons/video-off.svg"),
    ),
    ("mic.svg", include_bytes!("../resources/icons/mic.svg")),
    (
        "mic-off.svg",
        include_bytes!("../resources/icons/mic-off.svg"),
    ),
    (
        "volume-2.svg",
        include_bytes!("../resources/icons/volume-2.svg"),
    ),
    (
        "square-plus.svg",
        include_bytes!("../resources/icons/square-plus.svg"),
    ),
    (
        "calendar-plus.svg",
        include_bytes!("../resources/icons/calendar-plus.svg"),
    ),
    (
        "calendar.svg",
        include_bytes!("../resources/icons/calendar.svg"),
    ),
    (
        "monitor-up.svg",
        include_bytes!("../resources/icons/monitor-up.svg"),
    ),
    (
        "monitor-off.svg",
        include_bytes!("../resources/icons/monitor-off.svg"),
    ),
    (
        "monitor.svg",
        include_bytes!("../resources/icons/monitor.svg"),
    ),
    (
        "app-window.svg",
        include_bytes!("../resources/icons/app-window.svg"),
    ),
    (
        "shield-check.svg",
        include_bytes!("../resources/icons/shield-check.svg"),
    ),
    ("disc.svg", include_bytes!("../resources/icons/disc.svg")),
    (
        "square.svg",
        include_bytes!("../resources/icons/square.svg"),
    ),
    ("hand.svg", include_bytes!("../resources/icons/hand.svg")),
    (
        "sparkles.svg",
        include_bytes!("../resources/icons/sparkles.svg"),
    ),
    (
        "user-plus.svg",
        include_bytes!("../resources/icons/user-plus.svg"),
    ),
    ("users.svg", include_bytes!("../resources/icons/users.svg")),
    (
        "message-square.svg",
        include_bytes!("../resources/icons/message-square.svg"),
    ),
    (
        "layout-grid.svg",
        include_bytes!("../resources/icons/layout-grid.svg"),
    ),
    (
        "layout-spotlight.svg",
        include_bytes!("../resources/icons/layout-spotlight.svg"),
    ),
    (
        "picture-in-picture-2.svg",
        include_bytes!("../resources/icons/picture-in-picture-2.svg"),
    ),
    (
        "maximize-2.svg",
        include_bytes!("../resources/icons/maximize-2.svg"),
    ),
    (
        "phone-off.svg",
        include_bytes!("../resources/icons/phone-off.svg"),
    ),
    (
        "chevron-down.svg",
        include_bytes!("../resources/icons/chevron-down.svg"),
    ),
    (
        "chevron-up.svg",
        include_bytes!("../resources/icons/chevron-up.svg"),
    ),
    ("check.svg", include_bytes!("../resources/icons/check.svg")),
    (
        "square-check.svg",
        include_bytes!("../resources/icons/square-check.svg"),
    ),
];

pub(crate) fn preload(vm: &mut ScriptVm) {
    let mut resources = vm.cx_mut().script_data.resources.resources.borrow_mut();
    for resource in resources.iter_mut() {
        let Some(file) = resource
            .dependency_path
            .as_deref()
            .and_then(|s| s.strip_prefix("hagency_meet_ui/resources/icons/"))
        else {
            continue;
        };
        if matches!(resource.data, CxScriptResourceData::NotLoaded) {
            if let Some((_, bytes)) = ICONS.iter().find(|(name, _)| *name == file) {
                resource.data = CxScriptResourceData::Loaded(Rc::new(bytes.to_vec()));
            }
        }
    }
}

/// Shared active/inactive artwork for stage, camera preview and mini window.
pub(crate) fn media(cx: &mut Cx, mut button: WidgetRef, camera: bool, off: bool) {
    match (camera, off) {
        (true, true) => {
            script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.video_off color: #xF87171}})
        }
        (true, false) => {
            script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.video color: #xEDF2FA}})
        }
        (false, true) => {
            script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.mic_off color: #xF87171}})
        }
        (false, false) => {
            script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.mic color: #xEDF2FA}})
        }
    };
}
