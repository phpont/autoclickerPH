use std::fmt;

use crate::input::{Input, Role};

pub const MAX_ACTIONS: usize = 16;
pub const MIN_RATE: u32 = 1;
pub const MAX_RATE: u32 = 100;
pub const DEFAULT_RATE: u32 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Hold,
    Continuous,
}

impl Mode {
    pub fn token(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Continuous => "continuous",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "hold" => Some(Self::Hold),
            "continuous" => Some(Self::Continuous),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hold => "Hold",
            Self::Continuous => "Continuous",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Action {
    pub input: Input,
    pub mode: Mode,
    pub rate: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Config {
    pub actions: Vec<Action>,
    pub toggle: Input,
    pub emergency: Input,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    NoActions,
    TooManyActions,
    DuplicateAction(Input),
    RateOutOfRange(Input),
    InputNotAllowedForAction(Input),
    InputNotAllowedForControl(Input),
    ToggleEqualsEmergency,
    ControlUsedByAction(Input),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoActions => write!(f, "Add at least one action."),
            Self::TooManyActions => write!(f, "At most {MAX_ACTIONS} actions are supported."),
            Self::DuplicateAction(input) => {
                write!(f, "{} is used by more than one action.", input.label())
            }
            Self::RateOutOfRange(input) => write!(
                f,
                "{} rate must be between {MIN_RATE} and {MAX_RATE} per second.",
                input.label()
            ),
            Self::InputNotAllowedForAction(input) => {
                write!(f, "{} can't be repeated.", input.label())
            }
            Self::InputNotAllowedForControl(input) => {
                write!(f, "{} can't be used as a shortcut.", input.label())
            }
            Self::ToggleEqualsEmergency => {
                write!(f, "Toggle and emergency stop must be different.")
            }
            Self::ControlUsedByAction(input) => {
                write!(f, "{} is used by an action and a shortcut.", input.label())
            }
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            actions: vec![Action {
                input: Input::LEFT_MOUSE,
                mode: Mode::Hold,
                rate: DEFAULT_RATE,
            }],
            toggle: Input::KEY_V,
            emergency: Input::KEY_F12,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.actions.is_empty() {
            return Err(ConfigError::NoActions);
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(ConfigError::TooManyActions);
        }
        for (index, action) in self.actions.iter().enumerate() {
            if !action.input.allowed_for(Role::Action) {
                return Err(ConfigError::InputNotAllowedForAction(action.input));
            }
            if !(MIN_RATE..=MAX_RATE).contains(&action.rate) {
                return Err(ConfigError::RateOutOfRange(action.input));
            }
            if self.actions[..index]
                .iter()
                .any(|other| other.input == action.input)
            {
                return Err(ConfigError::DuplicateAction(action.input));
            }
        }
        for control in [self.toggle, self.emergency] {
            if !control.allowed_for(Role::Control) {
                return Err(ConfigError::InputNotAllowedForControl(control));
            }
            if self.actions.iter().any(|action| action.input == control) {
                return Err(ConfigError::ControlUsedByAction(control));
            }
        }
        if self.toggle == self.emergency {
            return Err(ConfigError::ToggleEqualsEmergency);
        }
        Ok(())
    }

    pub fn uses_swappable_mouse_button(&self) -> bool {
        self.actions
            .iter()
            .map(|action| action.input)
            .chain([self.toggle, self.emergency])
            .any(Input::is_swappable_mouse_button)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(token: &str) -> Input {
        Input::from_token(token).unwrap()
    }

    fn action(token: &str, mode: Mode, rate: u32) -> Action {
        Action {
            input: key(token),
            mode,
            rate,
        }
    }

    #[test]
    fn defaults_match_previous_release() {
        let config = Config::default();
        assert_eq!(config.validate(), Ok(()));
        assert_eq!(
            config.actions,
            vec![action("mouse.left", Mode::Hold, DEFAULT_RATE)]
        );
        assert_eq!(config.toggle, key("keyboard.v"));
        assert_eq!(config.emergency, key("keyboard.f12"));
        assert_eq!(DEFAULT_RATE, 20);
    }

    #[test]
    fn rfc_example_is_valid() {
        let config = Config {
            actions: vec![
                action("mouse.left", Mode::Hold, 20),
                action("mouse.right", Mode::Continuous, 10),
                action("keyboard.space", Mode::Continuous, 5),
            ],
            toggle: key("keyboard.f8"),
            emergency: key("keyboard.f12"),
        };
        assert_eq!(config.validate(), Ok(()));
    }

    #[test]
    fn invalid_sets_are_rejected() {
        let base = Config::default();

        let mut empty = base.clone();
        empty.actions.clear();
        assert_eq!(empty.validate(), Err(ConfigError::NoActions));

        let mut too_many = base.clone();
        too_many.actions = (0..17)
            .map(|i| Action {
                input: Input::from_vk(0x41 + i).unwrap(),
                mode: Mode::Hold,
                rate: 10,
            })
            .collect();
        assert_eq!(too_many.validate(), Err(ConfigError::TooManyActions));
        too_many.actions.truncate(16);
        assert_eq!(too_many.validate(), Ok(()));

        for rate in [0, 101] {
            let mut bad_rate = base.clone();
            bad_rate.actions[0].rate = rate;
            assert_eq!(
                bad_rate.validate(),
                Err(ConfigError::RateOutOfRange(Input::LEFT_MOUSE))
            );
        }

        let mut duplicate = base.clone();
        duplicate
            .actions
            .push(action("mouse.left", Mode::Continuous, 5));
        assert_eq!(
            duplicate.validate(),
            Err(ConfigError::DuplicateAction(Input::LEFT_MOUSE))
        );

        let mut same_controls = base.clone();
        same_controls.emergency = same_controls.toggle;
        assert_eq!(
            same_controls.validate(),
            Err(ConfigError::ToggleEqualsEmergency)
        );

        let mut conflict = base.clone();
        conflict.actions.push(action("keyboard.v", Mode::Hold, 5));
        assert_eq!(
            conflict.validate(),
            Err(ConfigError::ControlUsedByAction(Input::KEY_V))
        );

        let mut left_control = base.clone();
        left_control.toggle = Input::LEFT_MOUSE;
        assert_eq!(
            left_control.validate(),
            Err(ConfigError::InputNotAllowedForControl(Input::LEFT_MOUSE))
        );

        let mut numpad_action = base;
        numpad_action
            .actions
            .push(action("keyboard.numpad_1", Mode::Hold, 5));
        assert_eq!(
            numpad_action.validate(),
            Err(ConfigError::InputNotAllowedForAction(key(
                "keyboard.numpad_1"
            )))
        );
    }
}
