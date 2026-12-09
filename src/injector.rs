use std::mem::size_of;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MapVirtualKeyW, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{XBUTTON1, XBUTTON2};

use crate::input::Input;
use crate::runtime::PulseOutcome;

const INPUT_TAG: usize = 0x5048_4143_4C49_434B;

pub fn pulse(input: Input) -> PulseOutcome {
    pulse_with(input, send)
}

fn send(inputs: &[INPUT]) -> (u32, u32) {
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    let error = if sent as usize == inputs.len() {
        0
    } else {
        unsafe { GetLastError() }
    };
    (sent, error)
}

fn pulse_with(input: Input, mut send: impl FnMut(&[INPUT]) -> (u32, u32)) -> PulseOutcome {
    let [down, up] = pair(input);
    let (accepted, error) = send(&[down, up]);
    if accepted == 2 {
        return PulseOutcome::Sent;
    }
    let stuck_possible = accepted == 1 && send(&[up]).0 != 1;
    PulseOutcome::Failed {
        accepted,
        error,
        stuck_possible,
    }
}

fn pair(input: Input) -> [INPUT; 2] {
    if input.is_mouse() {
        let (down, up, data) = match input.vk() {
            0x01 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            0x02 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            0x04 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            0x05 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, u32::from(XBUTTON1)),
            _ => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, u32::from(XBUTTON2)),
        };
        return [mouse(down, data), mouse(up, data)];
    }

    let vk = u16::from(input.vk());
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let flags = if input.is_extended_key() {
        KEYEVENTF_EXTENDEDKEY
    } else {
        0
    };
    [
        keyboard(vk, scan, flags),
        keyboard(vk, scan, flags | KEYEVENTF_KEYUP),
    ]
}

fn mouse(flags: u32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_TAG,
            },
        },
    }
}

fn keyboard(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_TAG,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(token: &str) -> Input {
        Input::from_token(token).unwrap()
    }

    fn mouse_fields(input: &INPUT) -> (u32, u32, usize) {
        assert_eq!(input.r#type, INPUT_MOUSE);
        let mi = unsafe { input.Anonymous.mi };
        (mi.dwFlags, mi.mouseData, mi.dwExtraInfo)
    }

    fn key_fields(input: &INPUT) -> (u16, u32, usize) {
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        let ki = unsafe { input.Anonymous.ki };
        (ki.wVk, ki.dwFlags, ki.dwExtraInfo)
    }

    #[test]
    fn mouse_pairs_use_matching_flags_and_xbutton_data() {
        let cases = [
            ("mouse.left", MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            ("mouse.right", MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            (
                "mouse.middle",
                MOUSEEVENTF_MIDDLEDOWN,
                MOUSEEVENTF_MIDDLEUP,
                0,
            ),
            ("mouse.x1", MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
            ("mouse.x2", MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        ];
        for (token, down, up, data) in cases {
            let [d, u] = pair(key(token));
            assert_eq!(mouse_fields(&d), (down, data, INPUT_TAG), "{token}");
            assert_eq!(mouse_fields(&u), (up, data, INPUT_TAG), "{token}");
        }
    }

    #[test]
    fn keyboard_pairs_keep_identity_and_extended_flag() {
        for input in crate::input::catalog()
            .filter(|i| !i.is_mouse() && i.allowed_for(crate::input::Role::Action))
        {
            let [d, u] = pair(input);
            let ext = if input.is_extended_key() {
                KEYEVENTF_EXTENDEDKEY
            } else {
                0
            };
            assert_eq!(key_fields(&d), (u16::from(input.vk()), ext, INPUT_TAG));
            assert_eq!(
                key_fields(&u),
                (u16::from(input.vk()), ext | KEYEVENTF_KEYUP, INPUT_TAG)
            );
        }
        let [d, _] = pair(key("keyboard.left"));
        assert_eq!(key_fields(&d).1, KEYEVENTF_EXTENDEDKEY);
        let [d, _] = pair(key("keyboard.enter"));
        assert_eq!(key_fields(&d).1, 0);
    }

    #[test]
    fn full_acceptance_is_one_call() {
        let mut calls = Vec::new();
        let outcome = pulse_with(key("keyboard.space"), |inputs| {
            calls.push(inputs.len());
            (inputs.len() as u32, 0)
        });
        assert_eq!(outcome, PulseOutcome::Sent);
        assert_eq!(calls, vec![2]);
    }

    #[test]
    fn rejected_pair_needs_no_compensation() {
        let mut calls = 0;
        let outcome = pulse_with(key("keyboard.space"), |_| {
            calls += 1;
            (0, 5)
        });
        assert_eq!(
            outcome,
            PulseOutcome::Failed {
                accepted: 0,
                error: 5,
                stuck_possible: false
            }
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn partial_send_releases_only_the_accepted_input() {
        for (compensation, stuck) in [(1, false), (0, true)] {
            let mut calls: Vec<Vec<(u16, u32)>> = Vec::new();
            let outcome = pulse_with(key("keyboard.a"), |inputs| {
                calls.push(
                    inputs
                        .iter()
                        .map(key_fields)
                        .map(|(v, f, _)| (v, f))
                        .collect(),
                );
                if calls.len() == 1 {
                    (1, 1450)
                } else {
                    (compensation, 0)
                }
            });
            assert_eq!(
                outcome,
                PulseOutcome::Failed {
                    accepted: 1,
                    error: 1450,
                    stuck_possible: stuck
                }
            );
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[1], vec![(0x41, KEYEVENTF_KEYUP)]);
        }
    }
}
