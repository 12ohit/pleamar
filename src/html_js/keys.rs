//! The scene's keys, as a document's script reads them: xkb names (`Return`, `BackSpace`, `Left`, `a`) become DOM
//! ones (`Enter`, `Backspace`, `ArrowLeft`, `a`) in the events Blitz takes.

use blitz_traits::SmolStr;
use blitz_traits::events::{BlitzKeyEvent, KeyState};
use keyboard_types::{Code, Key, Location, Modifiers};
use std::str::FromStr;

/// A key the scene pressed or let go of.
#[derive(Debug, Clone, Default)]
pub struct KeyInput {
    pub name: String,
    /// What it types, if it types: `a`, `A`, `ñ`.
    pub typed: Option<String>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    pub down: bool,
}

/// The name a DOM `KeyboardEvent.key` has for an xkb key name, for the keys that do not type.
fn dom_name(xkb: &str) -> Option<&'static str> {
    Some(match xkb {
        "Return" | "KP_Enter" => "Enter",
        "BackSpace" => "Backspace",
        "Tab" | "ISO_Left_Tab" => "Tab",
        "Escape" => "Escape",
        "Up" | "KP_Up" => "ArrowUp",
        "Down" | "KP_Down" => "ArrowDown",
        "Left" | "KP_Left" => "ArrowLeft",
        "Right" | "KP_Right" => "ArrowRight",
        "Home" | "KP_Home" => "Home",
        "End" | "KP_End" => "End",
        "Prior" | "Page_Up" | "KP_Prior" => "PageUp",
        "Next" | "Page_Down" | "KP_Next" => "PageDown",
        "Delete" | "KP_Delete" => "Delete",
        "Insert" | "KP_Insert" => "Insert",
        "Shift_L" | "Shift_R" => "Shift",
        "Control_L" | "Control_R" => "Control",
        "Alt_L" | "Alt_R" | "ISO_Level3_Shift" => "Alt",
        "Super_L" | "Super_R" | "Meta_L" | "Meta_R" => "Meta",
        "Caps_Lock" => "CapsLock",
        "space" => " ",
        "F1" => "F1",
        "F2" => "F2",
        "F3" => "F3",
        "F4" => "F4",
        "F5" => "F5",
        "F6" => "F6",
        "F7" => "F7",
        "F8" => "F8",
        "F9" => "F9",
        "F10" => "F10",
        "F11" => "F11",
        "F12" => "F12",
        _ => return None,
    })
}

/// The DOM `code` of the same: where the key is, not what it types.
fn code_of(dom: &str, typed: &str) -> Code {
    let name = match dom {
        " " => "Space".to_owned(),
        "Control" => "ControlLeft".to_owned(),
        "Shift" => "ShiftLeft".to_owned(),
        "Alt" => "AltLeft".to_owned(),
        "Meta" => "MetaLeft".to_owned(),
        d if d.chars().count() == 1 && d.chars().all(|c| c.is_ascii_alphabetic()) => format!("Key{}", d.to_ascii_uppercase()),
        d if d.chars().count() == 1 && d.chars().all(|c| c.is_ascii_digit()) => format!("Digit{d}"),
        d => d.to_owned(),
    };
    let _ = typed;
    Code::from_str(&name).unwrap_or(Code::Unidentified)
}

pub fn key_event(k: &KeyInput) -> BlitzKeyEvent {
    let named = dom_name(&k.name);
    let typed = k.typed.as_deref().filter(|t| !t.is_empty() && !t.chars().all(char::is_control));
    // What it types decides the `key` (a Shift+a is «A»); a key that does not type is its DOM name.
    let key_text: String = match (typed, named) {
        (Some(t), _) => t.to_owned(),
        (None, Some(n)) => n.to_owned(),
        (None, None) => k.name.clone(),
    };
    let key = Key::from_str(&key_text).unwrap_or_else(|_| Key::Character(key_text.clone()));
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::CONTROL, k.ctrl);
    modifiers.set(Modifiers::ALT, k.alt);
    modifiers.set(Modifiers::SHIFT, k.shift);
    modifiers.set(Modifiers::META, k.logo);
    BlitzKeyEvent {
        key,
        code: code_of(&key_text, typed.unwrap_or("")),
        modifiers,
        location: Location::Standard,
        is_auto_repeating: false,
        is_composing: false,
        state: if k.down { KeyState::Pressed } else { KeyState::Released },
        // Only a key that types has a text, and only as it goes down.
        text: if k.down { typed.map(SmolStr::new) } else { None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scenes_keys_are_the_documents() {
        let enter = key_event(&KeyInput { name: "Return".into(), down: true, ..Default::default() });
        assert_eq!(enter.key, Key::Named(keyboard_types::NamedKey::Enter));
        assert_eq!(enter.code, Code::Enter);
        let a = key_event(&KeyInput { name: "a".into(), typed: Some("a".into()), down: true, ..Default::default() });
        assert_eq!(a.key, Key::Character("a".into()));
        assert_eq!(a.code, Code::KeyA);
        assert_eq!(a.text.as_deref(), Some("a"));
        let big = key_event(&KeyInput { name: "a".into(), typed: Some("A".into()), shift: true, down: true, ..Default::default() });
        assert_eq!(big.key, Key::Character("A".into()));
        assert!(big.modifiers.contains(Modifiers::SHIFT));
        let left = key_event(&KeyInput { name: "Left".into(), down: false, ..Default::default() });
        assert_eq!(left.key, Key::Named(keyboard_types::NamedKey::ArrowLeft));
        assert!(left.text.is_none());
        let tilde = key_event(&KeyInput { name: "ntilde".into(), typed: Some("ñ".into()), down: true, ..Default::default() });
        assert_eq!(tilde.key, Key::Character("ñ".into()));
    }
}
