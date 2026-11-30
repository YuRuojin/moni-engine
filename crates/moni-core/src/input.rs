//! Input service definitions: the engine-neutral keyboard and pointer state
//! games read, the events that drive it, and the sink the control plane and
//! the window frontend both feed. Providers (the `core.input` plugin) own the
//! live state; consumers (scripting, gameplay systems) depend on these types
//! only.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Physical key positions, independent of keyboard layout, named after the
/// US layout. Wire names are snake case (`key_a`, `digit_1`, `arrow_up`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyCode {
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    Escape,
    Space,
    Enter,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    CapsLock,
    ScrollLock,
    NumLock,
    PrintScreen,
    Pause,
    ShiftLeft,
    ShiftRight,
    ControlLeft,
    ControlRight,
    AltLeft,
    AltRight,
    SuperLeft,
    SuperRight,
    ContextMenu,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    NumpadDecimal,
    NumpadEnter,
    NumpadEqual,
    Backquote,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    /// Buttons beyond the five standard ones, by zero-based index.
    Other(u8),
}

/// One input event. Window events are converted into these by the frontend;
/// the control plane's `input` command injects the same events, so an agent
/// and a person at the window produce identical ticks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputEvent {
    KeyPressed {
        code: KeyCode,
    },
    KeyReleased {
        code: KeyCode,
    },
    /// A character produced by the keyboard layout (text fields).
    TextTyped {
        text: String,
    },
    ButtonPressed {
        button: MouseButton,
    },
    ButtonReleased {
        button: MouseButton,
    },
    /// Pointer position in logical pixels inside the window's client area.
    PointerMoved {
        x: f64,
        y: f64,
    },
    /// Scroll distance since the previous event, in logical pixels.
    Wheel {
        dx: f64,
        dy: f64,
    },
    FocusGained,
    FocusLost,
}

/// Keyboard and pointer state for exactly one logic tick. `held` sets answer
/// "is it down now"; `pressed` and `released` list what changed during the
/// tick. The provider rebuilds it from queued events at every tick boundary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputState {
    keys_held: BTreeSet<KeyCode>,
    keys_pressed: BTreeSet<KeyCode>,
    keys_released: BTreeSet<KeyCode>,
    buttons_held: BTreeSet<MouseButton>,
    buttons_pressed: BTreeSet<MouseButton>,
    buttons_released: BTreeSet<MouseButton>,
    pointer: (f64, f64),
    pointer_moved: bool,
    wheel: (f64, f64),
    text: String,
    focused: bool,
}

impl InputState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies every event queued since the previous tick and returns the
    /// state for the tick that is starting. Per-tick change sets are
    /// rebuilt here, so callers read them after this call.
    pub fn begin_tick(&mut self, events: impl IntoIterator<Item = InputEvent>) -> &Self {
        self.keys_pressed.clear();
        self.keys_released.clear();
        self.buttons_pressed.clear();
        self.buttons_released.clear();
        self.pointer_moved = false;
        self.wheel = (0.0, 0.0);
        self.text.clear();
        for event in events {
            match event {
                InputEvent::KeyPressed { code } => {
                    if self.keys_held.insert(code) {
                        self.keys_pressed.insert(code);
                    }
                }
                InputEvent::KeyReleased { code } => {
                    if self.keys_held.remove(&code) {
                        self.keys_released.insert(code);
                    }
                }
                InputEvent::TextTyped { text } => self.text.push_str(&text),
                InputEvent::ButtonPressed { button } => {
                    if self.buttons_held.insert(button) {
                        self.buttons_pressed.insert(button);
                    }
                }
                InputEvent::ButtonReleased { button } => {
                    if self.buttons_held.remove(&button) {
                        self.buttons_released.insert(button);
                    }
                }
                InputEvent::PointerMoved { x, y } => {
                    if x.is_finite() && y.is_finite() {
                        self.pointer = (x, y);
                        self.pointer_moved = true;
                    }
                }
                InputEvent::Wheel { dx, dy } => {
                    if dx.is_finite() && dy.is_finite() {
                        self.wheel.0 += dx;
                        self.wheel.1 += dy;
                    }
                }
                InputEvent::FocusGained => self.focused = true,
                InputEvent::FocusLost => {
                    // Losing focus ends every held key and button: no key
                    // stays stuck down after the window stops receiving
                    // release events.
                    for code in std::mem::take(&mut self.keys_held) {
                        self.keys_released.insert(code);
                    }
                    for button in std::mem::take(&mut self.buttons_held) {
                        self.buttons_released.insert(button);
                    }
                    self.focused = false;
                }
            }
        }
        self
    }

    pub fn key(&self, code: KeyCode) -> bool {
        self.keys_held.contains(&code)
    }

    pub fn key_down(&self, code: KeyCode) -> bool {
        self.keys_pressed.contains(&code)
    }

    pub fn key_up(&self, code: KeyCode) -> bool {
        self.keys_released.contains(&code)
    }

    pub fn mouse_button(&self, button: MouseButton) -> bool {
        self.buttons_held.contains(&button)
    }

    pub fn mouse_button_down(&self, button: MouseButton) -> bool {
        self.buttons_pressed.contains(&button)
    }

    pub fn mouse_button_up(&self, button: MouseButton) -> bool {
        self.buttons_released.contains(&button)
    }

    pub fn keys_held(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.keys_held.iter().copied()
    }

    pub fn keys_pressed(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.keys_pressed.iter().copied()
    }

    pub fn keys_released(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.keys_released.iter().copied()
    }

    pub fn buttons_held(&self) -> impl Iterator<Item = MouseButton> + '_ {
        self.buttons_held.iter().copied()
    }

    pub fn pointer(&self) -> (f64, f64) {
        self.pointer
    }

    pub fn pointer_moved(&self) -> bool {
        self.pointer_moved
    }

    pub fn wheel(&self) -> (f64, f64) {
        self.wheel
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn focused(&self) -> bool {
        self.focused
    }
}

/// Where input events enter the engine. The provider queues them and folds
/// the queue into [`InputState`] at the next tick boundary.
pub trait InputSink: std::fmt::Debug {
    fn queue(&mut self, event: InputEvent);
}

/// Service name of the [`InputSink`] provider.
pub const INPUT_SINK_SERVICE: &str = "input.sink";
/// Service name of the `InputState` snapshot provider (read-only per tick).
pub const INPUT_STATE_SERVICE: &str = "input.state";

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> InputEvent {
        InputEvent::KeyPressed { code }
    }

    #[test]
    fn held_and_changed_sets_follow_the_tick_boundary() {
        let mut state = InputState::new();
        state.begin_tick([key(KeyCode::KeyA), key(KeyCode::Space)]);
        assert!(state.key(KeyCode::KeyA) && state.key(KeyCode::Space));
        assert!(state.key_down(KeyCode::KeyA));
        assert!(!state.key_up(KeyCode::KeyA));

        // The next tick: still held, no longer "just pressed".
        state.begin_tick([]);
        assert!(state.key(KeyCode::KeyA));
        assert!(!state.key_down(KeyCode::KeyA));

        state.begin_tick([InputEvent::KeyReleased {
            code: KeyCode::KeyA,
        }]);
        assert!(!state.key(KeyCode::KeyA));
        assert!(state.key_up(KeyCode::KeyA));
        assert!(state.key(KeyCode::Space), "other keys are untouched");
    }

    #[test]
    fn repeated_presses_and_releases_are_idempotent() {
        let mut state = InputState::new();
        state.begin_tick([key(KeyCode::KeyW), key(KeyCode::KeyW)]);
        assert!(state.key_down(KeyCode::KeyW));
        state.begin_tick([key(KeyCode::KeyW)]);
        // Already held: a second press is not a new press.
        assert!(state.key(KeyCode::KeyW));
        assert!(!state.key_down(KeyCode::KeyW));
        state.begin_tick([
            InputEvent::KeyReleased {
                code: KeyCode::KeyQ,
            },
            InputEvent::KeyReleased {
                code: KeyCode::KeyW,
            },
            InputEvent::KeyReleased {
                code: KeyCode::KeyW,
            },
        ]);
        // Releasing a key that was never down reports nothing; a double
        // release reports one release.
        assert!(!state.key_up(KeyCode::KeyQ));
        assert!(state.key_up(KeyCode::KeyW));
    }

    #[test]
    fn a_press_and_release_inside_one_tick_reports_both() {
        let mut state = InputState::new();
        state.begin_tick([
            key(KeyCode::KeyE),
            InputEvent::KeyReleased {
                code: KeyCode::KeyE,
            },
        ]);
        assert!(!state.key(KeyCode::KeyE));
        assert!(state.key_down(KeyCode::KeyE));
        assert!(state.key_up(KeyCode::KeyE));
    }

    #[test]
    fn losing_focus_releases_every_held_key_and_button() {
        let mut state = InputState::new();
        state.begin_tick([
            InputEvent::FocusGained,
            key(KeyCode::ShiftLeft),
            InputEvent::ButtonPressed {
                button: MouseButton::Left,
            },
        ]);
        assert!(state.focused());
        state.begin_tick([InputEvent::FocusLost]);
        assert!(!state.focused());
        assert!(!state.key(KeyCode::ShiftLeft));
        assert!(!state.mouse_button(MouseButton::Left));
        assert!(state.key_up(KeyCode::ShiftLeft));
        assert!(state.mouse_button_up(MouseButton::Left));
    }

    #[test]
    fn pointer_wheel_and_text_accumulate_per_tick() {
        let mut state = InputState::new();
        state.begin_tick([
            InputEvent::PointerMoved { x: 10.0, y: 4.0 },
            InputEvent::PointerMoved { x: 12.5, y: 4.0 },
            InputEvent::Wheel { dx: 0.0, dy: 3.0 },
            InputEvent::Wheel { dx: 0.0, dy: 1.5 },
            InputEvent::TextTyped {
                text: "ab".to_string(),
            },
            InputEvent::TextTyped {
                text: "c".to_string(),
            },
        ]);
        assert_eq!(state.pointer(), (12.5, 4.0));
        assert!(state.pointer_moved());
        assert_eq!(state.wheel(), (0.0, 4.5));
        assert_eq!(state.text(), "abc");

        // Values are per tick: without new events they reset, while the
        // pointer position itself is remembered.
        state.begin_tick([]);
        assert_eq!(state.pointer(), (12.5, 4.0));
        assert!(!state.pointer_moved());
        assert_eq!(state.wheel(), (0.0, 0.0));
        assert_eq!(state.text(), "");
    }

    #[test]
    fn non_finite_pointer_and_wheel_values_are_ignored() {
        let mut state = InputState::new();
        state.begin_tick([
            InputEvent::PointerMoved {
                x: f64::NAN,
                y: 1.0,
            },
            InputEvent::PointerMoved {
                x: 1.0,
                y: f64::INFINITY,
            },
            InputEvent::Wheel {
                dx: f64::NAN,
                dy: 1.0,
            },
        ]);
        assert_eq!(state.pointer(), (0.0, 0.0));
        assert!(!state.pointer_moved());
        assert_eq!(state.wheel(), (0.0, 0.0));
    }

    #[test]
    fn wire_names_round_trip_and_reject_unknown_values() {
        let event: InputEvent =
            serde_json::from_str(r#"{"type":"key_pressed","code":"arrow_up"}"#).expect("parses");
        assert_eq!(event, key(KeyCode::ArrowUp));
        let button: InputEvent =
            serde_json::from_str(r#"{"type":"button_pressed","button":{"other":3}}"#)
                .expect("numbered buttons carry their index");
        assert_eq!(
            button,
            InputEvent::ButtonPressed {
                button: MouseButton::Other(3)
            }
        );
        let left: InputEvent =
            serde_json::from_str(r#"{"type":"button_released","button":"left"}"#)
                .expect("named buttons parse");
        assert_eq!(
            left,
            InputEvent::ButtonReleased {
                button: MouseButton::Left
            }
        );
        // Unknown keys, unknown event types, and unknown fields are errors.
        assert!(
            serde_json::from_str::<InputEvent>(r#"{"type":"key_pressed","code":"nope"}"#).is_err()
        );
        assert!(serde_json::from_str::<InputEvent>(r#"{"type":"teleport"}"#).is_err());
        assert!(
            serde_json::from_str::<InputEvent>(
                r#"{"type":"key_pressed","code":"key_a","extra":1}"#
            )
            .is_err()
        );
        let serialized = serde_json::to_string(&InputEvent::PointerMoved { x: 1.5, y: -2.0 })
            .expect("serializes");
        assert_eq!(serialized, r#"{"type":"pointer_moved","x":1.5,"y":-2.0}"#);
    }
}
