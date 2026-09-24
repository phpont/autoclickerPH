pub const DEFAULT_TOGGLE_VK: u32 = 0x56;

pub const VK_LBUTTON: u32 = 0x01;
pub const VK_RBUTTON: u32 = 0x02;
pub const VK_MBUTTON: u32 = 0x04;
pub const VK_XBUTTON1: u32 = 0x05;
pub const VK_XBUTTON2: u32 = 0x06;
pub const VK_ESCAPE: u32 = 0x1B;

pub fn is_mouse_bind(vk: u32) -> bool {
    matches!(vk, VK_RBUTTON | VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2)
}

pub fn is_supported(vk: u32) -> bool {
    (1..=254).contains(&vk) && vk != VK_LBUTTON && vk != VK_ESCAPE
}

pub fn label(vk: u32) -> String {
    match vk {
        VK_RBUTTON => return "Right Mouse".to_owned(),
        VK_MBUTTON => return "Middle".to_owned(),
        VK_XBUTTON1 => return "Mouse 4".to_owned(),
        VK_XBUTTON2 => return "Mouse 5".to_owned(),
        0x08 => return "Backspace".to_owned(),
        0x09 => return "Tab".to_owned(),
        0x0D => return "Enter".to_owned(),
        0x10 => return "Shift".to_owned(),
        0x11 => return "Ctrl".to_owned(),
        0x12 => return "Alt".to_owned(),
        0x13 => return "Pause".to_owned(),
        0x14 => return "Caps Lock".to_owned(),
        0x20 => return "Space".to_owned(),
        0x21 => return "Page Up".to_owned(),
        0x22 => return "Page Down".to_owned(),
        0x23 => return "End".to_owned(),
        0x24 => return "Home".to_owned(),
        0x25 => return "Left".to_owned(),
        0x26 => return "Up".to_owned(),
        0x27 => return "Right".to_owned(),
        0x28 => return "Down".to_owned(),
        0x2C => return "Print Screen".to_owned(),
        0x2D => return "Insert".to_owned(),
        0x2E => return "Delete".to_owned(),
        0x5B => return "Left Win".to_owned(),
        0x5C => return "Right Win".to_owned(),
        0x5D => return "Menu".to_owned(),
        0x6A => return "Numpad *".to_owned(),
        0x6B => return "Numpad +".to_owned(),
        0x6C => return "Separator".to_owned(),
        0x6D => return "Numpad -".to_owned(),
        0x6E => return "Numpad .".to_owned(),
        0x6F => return "Numpad /".to_owned(),
        0x90 => return "Num Lock".to_owned(),
        0x91 => return "Scroll Lock".to_owned(),
        _ => {}
    }

    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return char::from_u32(vk).unwrap_or('?').to_string();
    }

    if (0x60..=0x69).contains(&vk) {
        return format!("Numpad {}", vk - 0x60);
    }

    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }

    format!("VK 0x{vk:02X}")
}
