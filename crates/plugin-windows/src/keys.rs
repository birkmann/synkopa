//! The computer keyboard while a plugin window has the focus (FL Studio's wrapper, "Typing
//! keyboard priority").
//!
//! A plugin's editor is a native window, so once the user clicks a knob in it the keyboard goes
//! there and not to the webview: with the typing keyboard on, the letters stopped playing the
//! selected instrument. FL Studio answers keys first and passes on what it does not use; a button
//! in its wrapper (lit = on) lets the plugin have them first instead, for plugins with text fields
//! or keys of their own.
//!
//! Synkopa does the same. While a plugin window has the focus and its header's keyboard button is
//! off (the default), the keys Synkopa uses are **taken** from the plugin and reported to the app
//! ([`Service::set_key_handler`](crate::Service::set_key_handler)), which runs them through the
//! main window's key handling: the typing keyboard's piano keys and octave keys (only while the
//! typing keyboard is on, [`set_typing_keyboard`]), Space (play / stop) and a few global shortcuts
//! ([`takes`]). Every other key reaches the plugin as before. With the button on
//! ([`set_keys_to_plugin`]) every key goes to the plugin.
//!
//! A key whose press was taken has its release taken too, wherever the button or the typing
//! keyboard went meanwhile, and a window that loses the focus releases every key it took
//! ([`release_window`]): no note is left hanging.
//!
//! The decision is pure ([`Router`]); the backends only translate native events into
//! [`Mods`] and a [`code`](code_for_scancode) and swallow what the router took.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

/// The typing keyboard's piano keys, as the UI names them (`KeyboardEvent.code`,
/// `ui/src/state/typingKeys.ts`): the low row from the base C, then the high row an octave up.
pub const PIANO_KEYS: [&str; 37] = [
    "KeyZ",
    "KeyS",
    "KeyX",
    "KeyD",
    "KeyC",
    "KeyV",
    "KeyG",
    "KeyB",
    "KeyH",
    "KeyN",
    "KeyJ",
    "KeyM",
    "Comma",
    "KeyL",
    "Period",
    "Semicolon",
    "Slash",
    "KeyQ",
    "Digit2",
    "KeyW",
    "Digit3",
    "KeyE",
    "KeyR",
    "Digit5",
    "KeyT",
    "Digit6",
    "KeyY",
    "Digit7",
    "KeyU",
    "KeyI",
    "Digit9",
    "KeyO",
    "Digit0",
    "KeyP",
    "BracketLeft",
    "Equal",
    "BracketRight",
];

/// Modifier keys held with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The Windows / Super key.
    pub meta: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, meta: false };
    pub const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false, meta: false };
    pub const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false, meta: false };
}

/// Whether Synkopa answers `code` pressed with `mods` in a plugin window (FL: the host first),
/// `typing` = the typing keyboard is on.
///
/// The set is deliberately small: what a musician expects to work wherever the focus is.
/// Undo, copy / paste, arrows, Delete, Esc and Enter stay with the plugin (its own undo, its
/// lists and text fields), as in FL, whose Ctrl+Z goes to the plugin unless asked otherwise.
pub fn takes(code: &str, mods: Mods, typing: bool) -> bool {
    if mods.meta {
        return false;
    }
    let plain = !mods.ctrl && !mods.alt;
    // the typing keyboard: piano keys (Shift = full velocity) and the octave keys
    if typing && plain && (PIANO_KEYS.contains(&code) || code == "PageUp" || code == "PageDown") {
        return true;
    }
    match code {
        // play / stop
        "Space" => plain && !mods.shift,
        // the typing keyboard on / off; stop sound (panic)
        "KeyT" | "KeyH" => mods.ctrl && !mods.alt && !mods.shift,
        // save, save as
        "KeyS" => mods.ctrl && !mods.alt,
        // FL's window keys: Playlist, Channel Rack, Piano roll, Mixer
        "F5" | "F6" | "F7" | "F9" => !mods.ctrl && !mods.alt,
        _ => false,
    }
}

/// A key the app should handle as if it had been pressed in the main window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// The window's [`WindowOptions::tag`](crate::WindowOptions::tag).
    pub tag: u64,
    /// `KeyboardEvent.code`: the physical key.
    pub code: &'static str,
    /// `KeyboardEvent.key` on a US layout (what the UI's handlers read besides the code).
    pub key: &'static str,
    /// Pressed (`true`) or released.
    pub down: bool,
    pub mods: Mods,
}

/// What a backend does with a native key event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Leave it to the plugin.
    Pass,
    /// Swallow it; tell the app if there is something to tell (not for auto-repeat).
    Take(Option<KeyEvent>),
}

/// Which keys a plugin window took, so their releases are taken too. Pure: the backends
/// keep one per UI thread ([`on_key`]).
#[derive(Debug, Default)]
pub struct Router {
    /// Keys whose press was taken and whose release has not come yet, with the window.
    held: Vec<(&'static str, &'static str, u64)>,
}

impl Router {
    /// A key event in the window tagged `tag`: `code` / `key` from [`code_for_scancode`],
    /// `repeat` = an auto-repeated press, `typing` = the typing keyboard is on, `to_plugin` =
    /// the window's keyboard button is on.
    #[allow(clippy::too_many_arguments)]
    pub fn on_key(
        &mut self,
        tag: u64,
        code: &'static str,
        key: &'static str,
        down: bool,
        repeat: bool,
        mods: Mods,
        typing: bool,
        to_plugin: bool,
    ) -> Verdict {
        let held = self.held.iter().position(|(c, _, _)| *c == code);
        if !down {
            // a release follows its press, whatever changed in between
            return match held {
                Some(i) => {
                    let (code, key, tag) = self.held.swap_remove(i);
                    Verdict::Take(Some(KeyEvent { tag, code, key, down: false, mods }))
                }
                None => Verdict::Pass,
            };
        }
        if held.is_some() {
            // auto-repeat of a key Synkopa has: the app ignores repeats, the plugin must not see them
            return Verdict::Take(None);
        }
        // A repeated key we didn't take may belong to the plugin, even if the routing mode
        // changed since its first press.
        if repeat || to_plugin || !takes(code, mods, typing) {
            return Verdict::Pass;
        }
        self.held.push((code, key, tag));
        Verdict::Take(Some(KeyEvent { tag, code, key, down: true, mods }))
    }

    /// The window lost focus or closed: release only the keys it took.
    pub fn release_window(&mut self, tag: u64) -> Vec<KeyEvent> {
        let mut released = Vec::new();
        self.held.retain(|&(code, key, owner)| {
            if owner != tag {
                return true;
            }
            released.push(KeyEvent { tag, code, key, down: false, mods: Mods::NONE });
            false
        });
        released
    }
}

/// `KeyboardEvent.code` and a US-layout `key` of a PC set-1 scancode (`extended`: the E0
/// prefix). Only the keys [`takes`] can answer; `None` for the rest.
pub fn code_for_scancode(scan: u32, extended: bool) -> Option<(&'static str, &'static str)> {
    if extended {
        return match scan {
            0x49 => Some(("PageUp", "PageUp")),
            0x51 => Some(("PageDown", "PageDown")),
            _ => None,
        };
    }
    Some(match scan {
        0x03 => ("Digit2", "2"),
        0x04 => ("Digit3", "3"),
        0x06 => ("Digit5", "5"),
        0x07 => ("Digit6", "6"),
        0x08 => ("Digit7", "7"),
        0x0A => ("Digit9", "9"),
        0x0B => ("Digit0", "0"),
        0x0D => ("Equal", "="),
        0x10 => ("KeyQ", "q"),
        0x11 => ("KeyW", "w"),
        0x12 => ("KeyE", "e"),
        0x13 => ("KeyR", "r"),
        0x14 => ("KeyT", "t"),
        0x15 => ("KeyY", "y"),
        0x16 => ("KeyU", "u"),
        0x17 => ("KeyI", "i"),
        0x18 => ("KeyO", "o"),
        0x19 => ("KeyP", "p"),
        0x1A => ("BracketLeft", "["),
        0x1B => ("BracketRight", "]"),
        0x1F => ("KeyS", "s"),
        0x20 => ("KeyD", "d"),
        0x22 => ("KeyG", "g"),
        0x23 => ("KeyH", "h"),
        0x24 => ("KeyJ", "j"),
        0x26 => ("KeyL", "l"),
        0x27 => ("Semicolon", ";"),
        0x2C => ("KeyZ", "z"),
        0x2D => ("KeyX", "x"),
        0x2E => ("KeyC", "c"),
        0x2F => ("KeyV", "v"),
        0x30 => ("KeyB", "b"),
        0x31 => ("KeyN", "n"),
        0x32 => ("KeyM", "m"),
        0x33 => ("Comma", ","),
        0x34 => ("Period", "."),
        0x35 => ("Slash", "/"),
        0x39 => ("Space", " "),
        0x3F => ("F5", "F5"),
        0x40 => ("F6", "F6"),
        0x41 => ("F7", "F7"),
        0x43 => ("F9", "F9"),
        _ => return None,
    })
}

static TYPING: AtomicBool = AtomicBool::new(false);
/// Windows (by tag) whose keyboard button is on: every key goes to the plugin.
static TO_PLUGIN: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

/// Whether the typing keyboard is on (the UI's Ctrl+T). Any thread.
pub fn set_typing_keyboard(on: bool) {
    TYPING.store(on, Ordering::Relaxed);
}

/// Whether the typing keyboard is on, as last set.
pub fn typing_keyboard() -> bool {
    TYPING.load(Ordering::Relaxed)
}

/// Whether the window tagged `tag` (open now or later) sends every key to its plugin
/// (`true`) or lets Synkopa answer its keys first. Any thread; the header follows at its
/// next paint.
pub fn set_keys_to_plugin(tag: u64, on: bool) {
    let mut set = TO_PLUGIN.lock();
    if on {
        set.get_or_insert_with(HashSet::new).insert(tag);
    } else if let Some(set) = set.as_mut() {
        set.remove(&tag);
    }
}

/// Whether the window tagged `tag` sends every key to its plugin.
pub fn keys_to_plugin(tag: u64) -> bool {
    TO_PLUGIN.lock().as_ref().is_some_and(|s| s.contains(&tag))
}

/// What the app does with a taken key; and with a click on the keyboard button.
type KeyHandler = Rc<dyn Fn(&KeyEvent)>;
type ToPluginHandler = Rc<dyn Fn(u64, bool)>;

thread_local! {
    static ROUTER: RefCell<Router> = RefCell::new(Router::default());
    static KEY: RefCell<Option<KeyHandler>> = const { RefCell::new(None) };
    static TO_PLUGIN_HANDLER: RefCell<Option<ToPluginHandler>> = const { RefCell::new(None) };
}

pub(crate) fn set_key_handler(handler: KeyHandler) {
    KEY.with(|h| *h.borrow_mut() = Some(handler));
}

pub(crate) fn set_to_plugin_handler(handler: ToPluginHandler) {
    TO_PLUGIN_HANDLER.with(|h| *h.borrow_mut() = Some(handler));
}

fn report(event: &KeyEvent) {
    let handler = KEY.with(|h| h.borrow().clone());
    if let Some(handler) = handler {
        handler(event);
    }
}

/// A native key event in the window tagged `tag` (UI thread, called by backends): `true` =
/// swallow it, Synkopa has it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn on_key(tag: u64, code: &'static str, key: &'static str, down: bool, repeat: bool, mods: Mods) -> bool {
    let verdict = ROUTER.with(|r| r.borrow_mut().on_key(tag, code, key, down, repeat, mods, typing_keyboard(), keys_to_plugin(tag)));
    match verdict {
        Verdict::Pass => false,
        Verdict::Take(event) => {
            if let Some(event) = event {
                report(&event);
            }
            true
        }
    }
}

/// A plugin window lost the focus: release every key it took (UI thread, called by backends).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn release_window(tag: u64) {
    let released = ROUTER.with(|r| r.borrow_mut().release_window(tag));
    for event in &released {
        report(event);
    }
}

/// The keyboard button of the window tagged `tag` was clicked: flip it and tell the app
/// (UI thread, called by backends). Returns the new state.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn toggle_to_plugin(tag: u64) -> bool {
    let on = !keys_to_plugin(tag);
    set_keys_to_plugin(tag, on);
    let handler = TO_PLUGIN_HANDLER.with(|h| h.borrow().clone());
    match handler {
        Some(handler) => handler(tag, on),
        None => log::debug!("plugin window {tag:#x}: keys to plugin set to {on}, but nobody listens"),
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(r: &mut Router, code: &'static str, mods: Mods, typing: bool, to_plugin: bool) -> Verdict {
        r.on_key(7, code, "k", true, false, mods, typing, to_plugin)
    }
    fn release(r: &mut Router, code: &'static str) -> Verdict {
        r.on_key(7, code, "k", false, false, Mods::NONE, false, false)
    }

    #[test]
    fn piano_keys_are_taken_only_while_the_typing_keyboard_is_on() {
        for code in PIANO_KEYS {
            assert!(takes(code, Mods::NONE, true), "{code}");
            assert!(takes(code, Mods::SHIFT, true), "{code}: Shift plays at full velocity");
            assert!(!takes(code, Mods { alt: true, ..Mods::NONE }, true), "{code}: Alt combos are not notes");
        }
        assert!(!takes("KeyZ", Mods::NONE, false), "typing keyboard off: letters go to the plugin");
        assert!(takes("PageUp", Mods::NONE, true) && takes("PageDown", Mods::NONE, true), "octave keys");
        assert!(!takes("PageUp", Mods::NONE, false));
        assert!(!takes("KeyA", Mods::NONE, true), "A is not a piano key");
    }

    #[test]
    fn global_shortcuts_are_taken_and_editing_keys_are_not() {
        assert!(takes("Space", Mods::NONE, false) && takes("Space", Mods::NONE, true));
        assert!(!takes("Space", Mods::CTRL, false));
        assert!(takes("KeyT", Mods::CTRL, false), "Ctrl+T turns the typing keyboard on from a plugin window");
        assert!(takes("KeyH", Mods::CTRL, false));
        assert!(takes("KeyS", Mods::CTRL, false) && takes("KeyS", Mods { shift: true, ..Mods::CTRL }, false));
        assert!(takes("F9", Mods::NONE, false) && !takes("F9", Mods::CTRL, false));
        assert!(!takes("KeyZ", Mods::CTRL, true), "Ctrl+Z is the plugin's undo");
        assert!(!takes("KeyC", Mods::CTRL, true), "copy stays with the plugin");
        assert!(!takes("KeyS", Mods { alt: true, ..Mods::CTRL }, true), "AltGr (Ctrl+Alt) types characters");
        assert!(!takes("Space", Mods { meta: true, ..Mods::NONE }, true));
    }

    #[test]
    fn a_taken_press_is_reported_and_its_release_follows_it() {
        let mut r = Router::default();
        let Verdict::Take(Some(down)) = press(&mut r, "KeyZ", Mods::SHIFT, true, false) else { panic!("taken") };
        assert_eq!((down.tag, down.code, down.down, down.mods), (7, "KeyZ", true, Mods::SHIFT));
        assert_eq!(r.on_key(7, "KeyZ", "z", true, true, Mods::NONE, true, false), Verdict::Take(None), "repeats are swallowed silently");
        let Verdict::Take(Some(up)) = release(&mut r, "KeyZ") else { panic!("the release is taken") };
        assert_eq!((up.code, up.down), ("KeyZ", false));
        assert_eq!(release(&mut r, "KeyZ"), Verdict::Pass, "only once");
    }

    #[test]
    fn keys_to_plugin_passes_everything_but_releases_of_keys_already_taken() {
        let mut r = Router::default();
        assert_eq!(press(&mut r, "Space", Mods::NONE, true, true), Verdict::Pass);
        assert_eq!(press(&mut r, "KeyZ", Mods::NONE, true, true), Verdict::Pass);
        assert_eq!(release(&mut r, "KeyZ"), Verdict::Pass, "the plugin had the press, it has the release");
        // the button flipped while a note was held: the note still ends
        assert!(matches!(press(&mut r, "KeyX", Mods::NONE, true, false), Verdict::Take(Some(_))));
        assert_eq!(r.on_key(7, "KeyX", "x", true, true, Mods::NONE, true, true), Verdict::Take(None));
        assert!(matches!(release(&mut r, "KeyX"), Verdict::Take(Some(KeyEvent { down: false, .. }))));
    }

    #[test]
    fn a_key_held_from_before_the_focus_came_is_not_a_new_note() {
        let mut r = Router::default();
        assert_eq!(press(&mut r, "KeyZ", Mods::NONE, false, false), Verdict::Pass);
        assert_eq!(r.on_key(7, "KeyZ", "z", true, true, Mods::NONE, true, false), Verdict::Pass);
        assert_eq!(release(&mut r, "KeyZ"), Verdict::Pass, "no note started, none to end");
    }

    #[test]
    fn losing_the_focus_releases_every_held_key_once() {
        let mut r = Router::default();
        press(&mut r, "KeyZ", Mods::NONE, true, false);
        r.on_key(9, "KeyQ", "q", true, false, Mods::NONE, true, false);
        let ups = r.release_window(7);
        assert_eq!(ups.iter().map(|e| (e.tag, e.code, e.down)).collect::<Vec<_>>(), vec![(7, "KeyZ", false)]);
        assert!(r.release_window(7).is_empty());
        assert_eq!(release(&mut r, "KeyZ"), Verdict::Pass, "the late release goes nowhere special");
        assert!(matches!(release(&mut r, "KeyQ"), Verdict::Take(Some(KeyEvent { tag: 9, down: false, .. }))));
    }

    #[test]
    fn scancodes_map_to_the_uis_codes() {
        for code in PIANO_KEYS {
            assert!((0..0x80).any(|s| code_for_scancode(s, false).is_some_and(|(c, _)| c == code)), "{code} has a scancode");
        }
        assert_eq!(code_for_scancode(0x2C, false), Some(("KeyZ", "z")));
        assert_eq!(code_for_scancode(0x39, false), Some(("Space", " ")));
        assert_eq!(code_for_scancode(0x49, true), Some(("PageUp", "PageUp")));
        assert_eq!(code_for_scancode(0x49, false), None, "numpad 9 without E0 is not Page Up");
        assert_eq!(code_for_scancode(0x1E, false), None, "A is not handled");
    }

    #[test]
    fn the_keyboard_button_is_remembered_per_window_and_reported() {
        set_keys_to_plugin(0xBEEF, true);
        assert!(keys_to_plugin(0xBEEF) && !keys_to_plugin(0xBEF0));
        let seen = Rc::new(std::cell::Cell::new((0, true)));
        let s = Rc::clone(&seen);
        set_to_plugin_handler(Rc::new(move |tag, on| s.set((tag, on))));
        assert!(!toggle_to_plugin(0xBEEF));
        assert_eq!(seen.get(), (0xBEEF, false));
        assert!(!keys_to_plugin(0xBEEF));
    }
}
