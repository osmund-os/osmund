#![forbid(unsafe_code)]
//! Touch, pointer, scroll, and keyboard input queue bridging `osmund-abi-core::InputEvent`
//! to Android `MotionEvent` / `KeyEvent` and `SoftKeyboardBackend`.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use std::collections::VecDeque;

use osmund_abi_core::{
    InputBackend, InputEvent, KeyState, PointerButton, SoftKeyboardBackend, TouchPhase,
};

/// Android `MotionEvent` action translated from `osmund-abi-core` touch/pointer events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidMotionAction {
    Down,
    Move,
    Up,
    Cancel,
}

/// Translated Android `MotionEvent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AndroidMotionEvent {
    pub pointer_id: u16,
    pub action: AndroidMotionAction,
    pub x_px: i32,
    pub y_px: i32,
    pub pressure_milli: u16,
}

/// Android `KeyEvent` keycode subset for text input & navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidKeyCode {
    Back,
    Enter,
    Backspace,
    Tab,
    Char(char),
    Unknown(u32),
}

impl AndroidKeyCode {
    /// Decodes a Linux evdev / ASCII-mapped scancode into an `AndroidKeyCode`.
    pub const fn from_scancode(scancode: u32) -> Self {
        match scancode {
            1 => Self::Back,       // KEY_ESC -> Android Back
            14 => Self::Backspace, // KEY_BACKSPACE
            15 => Self::Tab,       // KEY_TAB
            28 => Self::Enter,     // KEY_ENTER
            57 => Self::Char(' '), // KEY_SPACE
            // Direct ASCII printable range (0x20..=0x7E) also supported for cross-platform injection
            32..=126 => Self::Char((scancode as u8) as char),
            other => Self::Unknown(other),
        }
    }
}

/// Zero-allocation FIFO input queue implementing `InputBackend` and `SoftKeyboardBackend`.
#[derive(Debug, Default)]
pub struct AndroidInputQueue {
    events: VecDeque<InputEvent>,
    keyboard_visible: bool,
    keyboard_surface: Option<u64>,
}

impl AndroidInputQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, event: InputEvent) {
        self.events.push_back(event);
    }

    pub fn push_text_as_keys(&mut self, text: &str) {
        for ch in text.chars() {
            if ch.is_ascii() && (ch as u32) >= 32 && (ch as u32) <= 126 {
                self.push(InputEvent::Key {
                    scancode: ch as u32,
                    state: KeyState::Pressed,
                });
                self.push(InputEvent::Key {
                    scancode: ch as u32,
                    state: KeyState::Released,
                });
            }
        }
    }

    pub fn is_keyboard_visible(&self) -> bool {
        self.keyboard_visible
    }

    pub fn keyboard_surface(&self) -> Option<u64> {
        self.keyboard_surface
    }

    pub fn translate_motion(
        event: InputEvent,
        last_pointer: (i32, i32),
    ) -> Option<AndroidMotionEvent> {
        match event {
            InputEvent::Touch(t) => Some(AndroidMotionEvent {
                pointer_id: t.pointer_id,
                action: match t.phase {
                    TouchPhase::Began => AndroidMotionAction::Down,
                    TouchPhase::Moved => AndroidMotionAction::Move,
                    TouchPhase::Ended => AndroidMotionAction::Up,
                    TouchPhase::Cancelled => AndroidMotionAction::Cancel,
                },
                x_px: t.x_milli / 1000,
                y_px: t.y_milli / 1000,
                pressure_milli: t.pressure_milli,
            }),
            InputEvent::PointerMove { x_px, y_px } => Some(AndroidMotionEvent {
                pointer_id: 0,
                action: AndroidMotionAction::Move,
                x_px,
                y_px,
                pressure_milli: 0,
            }),
            InputEvent::PointerButton {
                button: PointerButton::Left,
                pressed,
            } => Some(AndroidMotionEvent {
                pointer_id: 0,
                action: if pressed {
                    AndroidMotionAction::Down
                } else {
                    AndroidMotionAction::Up
                },
                x_px: last_pointer.0,
                y_px: last_pointer.1,
                pressure_milli: if pressed { 1000 } else { 0 },
            }),
            _ => None,
        }
    }
}

impl InputBackend for AndroidInputQueue {
    fn poll_event(&mut self) -> Option<InputEvent> {
        self.events.pop_front()
    }
}

impl SoftKeyboardBackend for AndroidInputQueue {
    fn show_keyboard(&mut self, surface_handle: u64) -> Result<(), String> {
        if surface_handle == 0 {
            return Err("cannot show soft keyboard on null surface".into());
        }
        self.keyboard_visible = true;
        self.keyboard_surface = Some(surface_handle);
        Ok(())
    }

    fn hide_keyboard(&mut self) -> Result<(), String> {
        self.keyboard_visible = false;
        self.keyboard_surface = None;
        Ok(())
    }
}
