const MOUSE: u8 = 1 << 0;
const ACTION: u8 = 1 << 1;
const CONTROL: u8 = 1 << 2;
const EXT_REQUIRED: u8 = 1 << 3;
const EXT_FORBIDDEN: u8 = 1 << 4;

const BOTH: u8 = ACTION | CONTROL;
const NAV: u8 = BOTH | EXT_REQUIRED;

pub const VK_ESCAPE: u8 = 0x1B;
const VK_LCONTROL: u8 = 0xA2;
const ALTGR_FAKE_CTRL_SCAN: u32 = 0x200;

struct Entry {
    vk: u8,
    token: &'static str,
    label: &'static str,
    flags: u8,
}

const fn e(vk: u8, token: &'static str, label: &'static str, flags: u8) -> Entry {
    Entry {
        vk,
        token,
        label,
        flags,
    }
}

static CATALOG: &[Entry] = &[
    e(0x01, "mouse.left", "Left Mouse", MOUSE | ACTION),
    e(0x02, "mouse.right", "Right Mouse", MOUSE | BOTH),
    e(0x04, "mouse.middle", "Middle Mouse", MOUSE | BOTH),
    e(0x05, "mouse.x1", "Mouse 4", MOUSE | BOTH),
    e(0x06, "mouse.x2", "Mouse 5", MOUSE | BOTH),
    e(0x08, "keyboard.backspace", "Backspace", BOTH),
    e(0x09, "keyboard.tab", "Tab", BOTH),
    e(0x0D, "keyboard.enter", "Enter", BOTH | EXT_FORBIDDEN),
    e(0x20, "keyboard.space", "Space", BOTH),
    e(0x21, "keyboard.page_up", "Page Up", NAV),
    e(0x22, "keyboard.page_down", "Page Down", NAV),
    e(0x23, "keyboard.end", "End", NAV),
    e(0x24, "keyboard.home", "Home", NAV),
    e(0x25, "keyboard.left", "Left Arrow", NAV),
    e(0x26, "keyboard.up", "Up Arrow", NAV),
    e(0x27, "keyboard.right", "Right Arrow", NAV),
    e(0x28, "keyboard.down", "Down Arrow", NAV),
    e(0x2D, "keyboard.insert", "Insert", NAV),
    e(0x2E, "keyboard.delete", "Delete", NAV),
    e(0x30, "keyboard.0", "0", BOTH),
    e(0x31, "keyboard.1", "1", BOTH),
    e(0x32, "keyboard.2", "2", BOTH),
    e(0x33, "keyboard.3", "3", BOTH),
    e(0x34, "keyboard.4", "4", BOTH),
    e(0x35, "keyboard.5", "5", BOTH),
    e(0x36, "keyboard.6", "6", BOTH),
    e(0x37, "keyboard.7", "7", BOTH),
    e(0x38, "keyboard.8", "8", BOTH),
    e(0x39, "keyboard.9", "9", BOTH),
    e(0x41, "keyboard.a", "A", BOTH),
    e(0x42, "keyboard.b", "B", BOTH),
    e(0x43, "keyboard.c", "C", BOTH),
    e(0x44, "keyboard.d", "D", BOTH),
    e(0x45, "keyboard.e", "E", BOTH),
    e(0x46, "keyboard.f", "F", BOTH),
    e(0x47, "keyboard.g", "G", BOTH),
    e(0x48, "keyboard.h", "H", BOTH),
    e(0x49, "keyboard.i", "I", BOTH),
    e(0x4A, "keyboard.j", "J", BOTH),
    e(0x4B, "keyboard.k", "K", BOTH),
    e(0x4C, "keyboard.l", "L", BOTH),
    e(0x4D, "keyboard.m", "M", BOTH),
    e(0x4E, "keyboard.n", "N", BOTH),
    e(0x4F, "keyboard.o", "O", BOTH),
    e(0x50, "keyboard.p", "P", BOTH),
    e(0x51, "keyboard.q", "Q", BOTH),
    e(0x52, "keyboard.r", "R", BOTH),
    e(0x53, "keyboard.s", "S", BOTH),
    e(0x54, "keyboard.t", "T", BOTH),
    e(0x55, "keyboard.u", "U", BOTH),
    e(0x56, "keyboard.v", "V", BOTH),
    e(0x57, "keyboard.w", "W", BOTH),
    e(0x58, "keyboard.x", "X", BOTH),
    e(0x59, "keyboard.y", "Y", BOTH),
    e(0x5A, "keyboard.z", "Z", BOTH),
    e(0x60, "keyboard.numpad_0", "Numpad 0", CONTROL),
    e(0x61, "keyboard.numpad_1", "Numpad 1", CONTROL),
    e(0x62, "keyboard.numpad_2", "Numpad 2", CONTROL),
    e(0x63, "keyboard.numpad_3", "Numpad 3", CONTROL),
    e(0x64, "keyboard.numpad_4", "Numpad 4", CONTROL),
    e(0x65, "keyboard.numpad_5", "Numpad 5", CONTROL),
    e(0x66, "keyboard.numpad_6", "Numpad 6", CONTROL),
    e(0x67, "keyboard.numpad_7", "Numpad 7", CONTROL),
    e(0x68, "keyboard.numpad_8", "Numpad 8", CONTROL),
    e(0x69, "keyboard.numpad_9", "Numpad 9", CONTROL),
    e(0x6A, "keyboard.numpad_multiply", "Numpad *", CONTROL),
    e(0x6B, "keyboard.numpad_add", "Numpad +", CONTROL),
    e(0x6D, "keyboard.numpad_subtract", "Numpad -", CONTROL),
    e(0x6E, "keyboard.numpad_decimal", "Numpad .", CONTROL),
    e(0x6F, "keyboard.numpad_divide", "Numpad /", CONTROL),
    e(0x70, "keyboard.f1", "F1", BOTH),
    e(0x71, "keyboard.f2", "F2", BOTH),
    e(0x72, "keyboard.f3", "F3", BOTH),
    e(0x73, "keyboard.f4", "F4", BOTH),
    e(0x74, "keyboard.f5", "F5", BOTH),
    e(0x75, "keyboard.f6", "F6", BOTH),
    e(0x76, "keyboard.f7", "F7", BOTH),
    e(0x77, "keyboard.f8", "F8", BOTH),
    e(0x78, "keyboard.f9", "F9", BOTH),
    e(0x79, "keyboard.f10", "F10", BOTH),
    e(0x7A, "keyboard.f11", "F11", BOTH),
    e(0x7B, "keyboard.f12", "F12", BOTH),
    e(0x7C, "keyboard.f13", "F13", BOTH),
    e(0x7D, "keyboard.f14", "F14", BOTH),
    e(0x7E, "keyboard.f15", "F15", BOTH),
    e(0x7F, "keyboard.f16", "F16", BOTH),
    e(0x80, "keyboard.f17", "F17", BOTH),
    e(0x81, "keyboard.f18", "F18", BOTH),
    e(0x82, "keyboard.f19", "F19", BOTH),
    e(0x83, "keyboard.f20", "F20", BOTH),
    e(0x84, "keyboard.f21", "F21", BOTH),
    e(0x85, "keyboard.f22", "F22", BOTH),
    e(0x86, "keyboard.f23", "F23", BOTH),
    e(0x87, "keyboard.f24", "F24", BOTH),
    e(
        0xA0,
        "keyboard.left_shift",
        "Left Shift",
        CONTROL | EXT_FORBIDDEN,
    ),
    e(
        0xA1,
        "keyboard.right_shift",
        "Right Shift",
        CONTROL | EXT_FORBIDDEN,
    ),
    e(0xA2, "keyboard.left_ctrl", "Left Ctrl", CONTROL),
    e(0xA3, "keyboard.right_ctrl", "Right Ctrl", CONTROL),
    e(0xA4, "keyboard.left_alt", "Left Alt", CONTROL),
    e(0xA5, "keyboard.right_alt", "Right Alt", CONTROL),
];

static INDEX: [u8; 256] = build_index();

const fn build_index() -> [u8; 256] {
    let mut index = [0u8; 256];
    let mut position = 0;
    while position < CATALOG.len() {
        index[CATALOG[position].vk as usize] = (position + 1) as u8;
        position += 1;
    }
    index
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Input(u8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Action,
    Control,
}

impl Input {
    pub const LEFT_MOUSE: Input = Input(0x01);
    pub const RIGHT_MOUSE: Input = Input(0x02);
    pub const KEY_V: Input = Input(0x56);
    pub const KEY_F11: Input = Input(0x7A);
    pub const KEY_F12: Input = Input(0x7B);

    pub fn from_vk(vk: u32) -> Option<Self> {
        let vk = u8::try_from(vk).ok()?;
        (INDEX[vk as usize] != 0).then_some(Self(vk))
    }

    pub fn from_token(token: &str) -> Option<Self> {
        CATALOG
            .iter()
            .find(|entry| entry.token == token)
            .map(|entry| Self(entry.vk))
    }

    fn entry(self) -> &'static Entry {
        &CATALOG[INDEX[self.0 as usize] as usize - 1]
    }

    pub fn vk(self) -> u8 {
        self.0
    }

    pub fn token(self) -> &'static str {
        self.entry().token
    }

    pub fn label(self) -> &'static str {
        self.entry().label
    }

    pub fn is_mouse(self) -> bool {
        self.entry().flags & MOUSE != 0
    }

    pub fn is_extended_key(self) -> bool {
        self.entry().flags & EXT_REQUIRED != 0
    }

    pub fn allowed_for(self, role: Role) -> bool {
        let flag = match role {
            Role::Action => ACTION,
            Role::Control => CONTROL,
        };
        self.entry().flags & flag != 0
    }

    pub fn is_swappable_mouse_button(self) -> bool {
        self == Self::LEFT_MOUSE || self == Self::RIGHT_MOUSE
    }
}

pub fn catalog() -> impl Iterator<Item = Input> {
    CATALOG.iter().map(|entry| Input(entry.vk))
}

pub fn resolve_keyboard(vk: u32, extended: bool, scan_code: u32) -> Option<u8> {
    let vk = u8::try_from(vk).ok()?;
    if vk == VK_ESCAPE {
        return Some(vk);
    }
    let input = Input::from_vk(u32::from(vk))?;
    if input.is_mouse() {
        return None;
    }
    let flags = input.entry().flags;
    if flags & EXT_REQUIRED != 0 && !extended {
        return None;
    }
    if flags & EXT_FORBIDDEN != 0 && extended {
        return None;
    }
    if vk == VK_LCONTROL && scan_code & ALTGR_FAKE_CTRL_SCAN != 0 {
        return None;
    }
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_unique_vks_and_tokens() {
        for (i, a) in CATALOG.iter().enumerate() {
            for b in &CATALOG[i + 1..] {
                assert_ne!(a.vk, b.vk, "duplicate vk {:#x}", a.vk);
                assert_ne!(a.token, b.token);
                assert_ne!(a.label, b.label);
            }
            assert!(a.flags & (ACTION | CONTROL) != 0);
        }
    }

    #[test]
    fn tokens_round_trip_for_every_entry() {
        for entry in CATALOG {
            let input = Input::from_vk(u32::from(entry.vk)).expect("catalog vk");
            assert_eq!(Input::from_token(input.token()), Some(input));
        }
    }

    #[test]
    fn announced_action_inputs_are_accepted() {
        let mut expected: Vec<u8> = vec![0x01, 0x02, 0x04, 0x05, 0x06, 0x08, 0x09, 0x0D, 0x20];
        expected.extend(0x21..=0x28);
        expected.extend([0x2D, 0x2E]);
        expected.extend(0x30..=0x39);
        expected.extend(0x41..=0x5A);
        expected.extend(0x70..=0x87);
        for vk in 0..=255u8 {
            let allowed =
                Input::from_vk(u32::from(vk)).is_some_and(|i| i.allowed_for(Role::Action));
            assert_eq!(allowed, expected.contains(&vk), "vk {vk:#x}");
        }
    }

    #[test]
    fn reserved_and_excluded_inputs_are_rejected() {
        for vk in [
            0x1B, 0x10, 0x11, 0x12, 0x5B, 0x5C, 0x14, 0x90, 0x91, 0x13, 0x2C, 0xBA, 0xC0, 0xDE,
            0x00, 0xFF, 0x07, 0x88,
        ] {
            assert!(Input::from_vk(vk).is_none(), "vk {vk:#x}");
        }
        assert!(Input::from_vk(0x1_01).is_none());
        assert!(!Input::LEFT_MOUSE.allowed_for(Role::Control));
        assert!(Input::RIGHT_MOUSE.allowed_for(Role::Control));
        let numpad = Input::from_vk(0x60).unwrap();
        assert!(numpad.allowed_for(Role::Control));
        assert!(!numpad.allowed_for(Role::Action));
    }

    #[test]
    fn keyboard_aliases_are_resolved_by_extended_flag() {
        assert_eq!(resolve_keyboard(0x25, true, 0x4B), Some(0x25));
        assert_eq!(resolve_keyboard(0x25, false, 0x4B), None);
        assert_eq!(resolve_keyboard(0x0D, false, 0x1C), Some(0x0D));
        assert_eq!(resolve_keyboard(0x0D, true, 0x1C), None);
        assert_eq!(resolve_keyboard(0xA0, true, 0x2A), None);
        assert_eq!(resolve_keyboard(0xA0, false, 0x2A), Some(0xA0));
        assert_eq!(resolve_keyboard(0xA2, false, 0x21D), None);
        assert_eq!(resolve_keyboard(0xA2, false, 0x1D), Some(0xA2));
        assert_eq!(resolve_keyboard(0x41, false, 0x1E), Some(0x41));
        assert_eq!(resolve_keyboard(0x1B, false, 0x01), Some(0x1B));
        assert_eq!(resolve_keyboard(0x14, false, 0x3A), None);
        assert_eq!(resolve_keyboard(0x01, false, 0), None);
    }

    #[test]
    fn extended_emission_matches_navigation_cluster() {
        for vk in 0..=255u32 {
            if let Some(input) = Input::from_vk(vk) {
                let nav = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E);
                assert_eq!(input.is_extended_key(), nav, "vk {vk:#x}");
            }
        }
    }
}
