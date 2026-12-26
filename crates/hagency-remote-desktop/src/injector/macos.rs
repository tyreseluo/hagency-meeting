//! The only unsafe boundary. SDK types below use the 64-bit macOS ABI.
use super::*;
use crate::{KeyModifiersMask, PointerButton};
use std::{ffi::c_void, ptr::null_mut};

type Ref = *mut c_void;
#[repr(C)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
struct Rect {
    origin: Point,
    width: f64,
    height: f64,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(id: u32) -> Rect;
    fn CGEventCreateMouseEvent(source: Ref, kind: u32, point: Point, button: u32) -> Ref;
    fn CGEventSetIntegerValueField(event: Ref, field: u32, value: i64);
    fn CGEventCreateScrollWheelEvent(source: Ref, units: u32, count: u32, y: i32, ...) -> Ref;
    fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
    fn CGEventKeyboardSetUnicodeString(event: Ref, len: usize, text: *const u16);
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventPost(tap: u32, event: Ref);
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: Ref);
}

struct Event(Ref);
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: new only accepts non-null +1 references from CGEventCreate*.
        unsafe { CFRelease(self.0) }
    }
}
impl Event {
    fn new(raw: Ref) -> Result<Self, InjectorError> {
        if raw.is_null() {
            Err(InjectorError::NativeFailure)
        } else {
            Ok(Self(raw))
        }
    }
    fn post(self) -> Result<(), InjectorError> {
        // SAFETY: the event belongs to self until after CGEventPost returns.
        unsafe {
            if AXIsProcessTrusted() == 0 {
                return Err(InjectorError::AccessibilityPermissionRequired);
            }
            CGEventPost(0, self.0);
        }
        Ok(())
    }
}

type ClipboardWriter = dyn Fn(&str) -> Result<(), InjectorError> + Send + Sync;
#[derive(Default)]
pub struct MacOsCgEventInjector {
    held: Mutex<Option<PointerButton>>,
    clipboard: Option<Box<ClipboardWriter>>,
}
impl MacOsCgEventInjector {
    pub fn with_clipboard(
        mut self,
        writer: impl Fn(&str) -> Result<(), InjectorError> + Send + Sync + 'static,
    ) -> Self {
        self.clipboard = Some(Box::new(writer));
        self
    }
    pub fn main_display() -> DisplayBounds {
        // SAFETY: neither function accepts pointers.
        let r = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        DisplayBounds {
            origin_x: r.origin.x as i32,
            origin_y: r.origin.y as i32,
            width: r.width as u32,
            height: r.height as u32,
        }
    }
}

// ANSI virtual key codes in alphabetical / decimal order.
const LETTERS: [u16; 26] = [
    0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6,
];
const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
fn keycode(key: &str) -> Option<u16> {
    let key = key
        .strip_prefix("Key")
        .or_else(|| key.strip_prefix("Digit"))
        .unwrap_or(key);
    match key {
        "Enter" | "Return" => Some(36),
        "Tab" => Some(48),
        "Space" => Some(49),
        "Backspace" => Some(51),
        "Escape" | "Esc" => Some(53),
        "MetaLeft" => Some(55),
        "ShiftLeft" => Some(56),
        "AltLeft" => Some(58),
        "ControlLeft" => Some(59),
        "Delete" => Some(117),
        "ArrowLeft" => Some(123),
        "ArrowRight" => Some(124),
        "ArrowDown" => Some(125),
        "ArrowUp" => Some(126),
        "Home" => Some(115),
        "End" => Some(119),
        "PageUp" => Some(116),
        "PageDown" => Some(121),
        "Minus" => Some(27),
        "Equal" => Some(24),
        "LBracket" | "BracketLeft" => Some(33),
        "RBracket" | "BracketRight" => Some(30),
        "Backslash" => Some(42),
        "Quote" => Some(39),
        "Semicolon" => Some(41),
        "Backtick" | "Backquote" => Some(50),
        "F1" => Some(122),
        "F2" => Some(120),
        "F3" => Some(99),
        "F4" => Some(118),
        "F5" => Some(96),
        "F6" => Some(97),
        "F7" => Some(98),
        "F8" => Some(100),
        "F9" => Some(101),
        "F10" => Some(109),
        "F11" => Some(103),
        "F12" => Some(111),
        "Comma" => Some(43),
        "Period" => Some(47),
        "Slash" => Some(44),
        _ if key.len() == 1 => {
            let code = key.as_bytes()[0].to_ascii_uppercase();
            match code {
                b'A'..=b'Z' => Some(LETTERS[(code - b'A') as usize]),
                b'0'..=b'9' => Some(DIGITS[(code - b'0') as usize]),
                _ => None,
            }
        }
        _ => None,
    }
}

fn keyboard(
    code: u16,
    down: bool,
    m: KeyModifiersMask,
    unicode: &[u16],
) -> Result<(), InjectorError> {
    let flags = ((m.shift as u64) << 17)
        | ((m.control as u64) << 18)
        | ((m.alt as u64) << 19)
        | ((m.meta as u64) << 20);
    // SAFETY: the UTF-16 slice remains live for the whole setter call.
    unsafe {
        let event = Event::new(CGEventCreateKeyboardEvent(null_mut(), code, down))?;
        CGEventSetFlags(event.0, flags);
        if !unicode.is_empty() {
            CGEventKeyboardSetUnicodeString(event.0, unicode.len(), unicode.as_ptr())
        }
        event.post()
    }
}

impl DesktopInputInjector for MacOsCgEventInjector {
    fn is_accessibility_trusted(&self) -> bool {
        // SAFETY: read-only, no arguments and no permission prompt.
        unsafe { AXIsProcessTrusted() != 0 }
    }
    fn inject(
        &self,
        event: &RemoteInputEvent,
        display: DisplayBounds,
    ) -> Result<(), InjectorError> {
        if !self.is_accessibility_trusted() {
            return Err(InjectorError::AccessibilityPermissionRequired);
        }
        if !event.valid() {
            return Err(InjectorError::InvalidInput);
        }
        use RemoteInputEvent::*;
        match event {
            MouseMove { .. } | MouseButton { .. } => {
                let (x, y) = event.target().unwrap();
                let (x, y) = display.map(x, y).ok_or(InjectorError::InvalidInput)?;
                let point = Point {
                    x: x.into(),
                    y: y.into(),
                };
                let mut held = self.held.lock().unwrap();
                let (kind, btn, click, next) = match *event {
                    MouseButton {
                        button,
                        down,
                        click_count,
                        ..
                    } => {
                        let (base, b) = match button {
                            PointerButton::Left => (1, 0),
                            PointerButton::Right => (3, 1),
                            PointerButton::Middle => (25, 2),
                        };
                        (
                            base + u32::from(!down),
                            b,
                            click_count,
                            if down {
                                Some(button)
                            } else {
                                held.filter(|p| *p != button)
                            },
                        )
                    }
                    _ => {
                        let (kind, btn) = match *held {
                            Some(PointerButton::Left) => (6, 0),
                            Some(PointerButton::Right) => (7, 1),
                            Some(PointerButton::Middle) => (27, 2),
                            None => (5, 0),
                        };
                        (kind, btn, 0, *held)
                    }
                };
                // SAFETY: null selects the default event source; the guard owns the result.
                unsafe {
                    let ev = Event::new(CGEventCreateMouseEvent(null_mut(), kind, point, btn))?;
                    if click > 0 {
                        CGEventSetIntegerValueField(ev.0, 1, click.into())
                    }
                    ev.post()?;
                }
                *held = next;
                Ok(())
            }
            Scroll { delta_x, delta_y } => {
                // SAFETY: two pixel wheels, with a single int32_t vararg for X.
                unsafe {
                    Event::new(CGEventCreateScrollWheelEvent(
                        null_mut(),
                        0,
                        2,
                        delta_y.round() as i32,
                        delta_x.round() as i32,
                    ))?
                    .post()
                }
            }
            Key {
                key_code,
                down,
                modifiers,
            } => keyboard(
                keycode(key_code).ok_or(InjectorError::UnsupportedKey)?,
                *down,
                *modifiers,
                &[],
            ),
            Text { text } => {
                // Batch UTF-16 to avoid posting two HID events per character.
                // Never split a surrogate pair at a chunk boundary.
                let mut buf = [0; 16];
                let mut chars = text.chars().peekable();
                while chars.peek().is_some() {
                    let mut used = 0;
                    while let Some(&ch) = chars.peek() {
                        if used + ch.len_utf16() > buf.len() {
                            break;
                        }
                        used += ch.encode_utf16(&mut buf[used..]).len();
                        chars.next();
                    }
                    keyboard(0, true, Default::default(), &buf[..used])?;
                    keyboard(0, false, Default::default(), &buf[..used])?;
                }
                Ok(())
            }
            ClipboardSync { text } => {
                self.clipboard
                    .as_ref()
                    .ok_or(InjectorError::ClipboardUnavailable)?(text)
            }
        }
    }
}
