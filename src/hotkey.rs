//! Solo-Option gesture recognition. Pure logic: time comes in with every call, and the event tap
//! lives in `platform::macos::hotkey`.
use crate::config::{HotkeyConfig, HotkeyKey, HotkeyMode};
use std::time::{Duration, Instant};

const KEY_LEFT_OPTION: i64 = 58;
const KEY_RIGHT_OPTION: i64 = 61;
const KEY_CAPS_LOCK: i64 = 57;
const KEY_ESCAPE: i64 = 53;

const FLAG_SHIFT: u64 = 0x2_0000;
const FLAG_CONTROL: u64 = 0x4_0000;
const FLAG_COMMAND: u64 = 0x10_0000;
const FLAG_FN: u64 = 0x80_0000;
const FLAG_LEFT_OPTION: u64 = 0x20;
const FLAG_RIGHT_OPTION: u64 = 0x40;

/// An event as the tap sees it.
#[derive(Clone, Copy, Debug)]
pub enum RawEvent {
    FlagsChanged {
        keycode: i64,
        flags: u64,
    },
    KeyDown {
        keycode: i64,
    },
    MouseDown,
    /// The tap was switched off for a while, so events may be missing.
    Interrupted,
}

/// A request that does not come from the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum External {
    Toggle,
    Start,
    Stop,
    Cancel,
}

/// An event as the gesture machine needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    TargetDown,
    TargetUp,
    Escape,
    /// Anything that makes the current Option press part of a shortcut.
    Other,
}

impl Input {
    pub fn from_raw(event: RawEvent, target: HotkeyKey) -> Option<Self> {
        let (keycode, flags) = match event {
            RawEvent::KeyDown {
                keycode: KEY_ESCAPE,
            } => return Some(Self::Escape),
            RawEvent::KeyDown { .. } | RawEvent::MouseDown | RawEvent::Interrupted => {
                return Some(Self::Other);
            }
            RawEvent::FlagsChanged { keycode, .. } if keycode == KEY_CAPS_LOCK => return None,
            RawEvent::FlagsChanged { keycode, flags } => (keycode, flags),
        };
        let own_flag = match (keycode, target) {
            (KEY_LEFT_OPTION, HotkeyKey::LeftOption | HotkeyKey::AnyOption) => FLAG_LEFT_OPTION,
            (KEY_RIGHT_OPTION, HotkeyKey::RightOption | HotkeyKey::AnyOption) => FLAG_RIGHT_OPTION,
            _ => return Some(Self::Other),
        };
        let others = (FLAG_SHIFT | FLAG_CONTROL | FLAG_COMMAND | FLAG_FN)
            | (FLAG_LEFT_OPTION | FLAG_RIGHT_OPTION) & !own_flag;
        Some(if flags & own_flag == 0 {
            Self::TargetUp
        } else if flags & others != 0 {
            Self::Other
        } else {
            Self::TargetDown
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleStart,
    ToggleStop,
    HoldStart,
    HoldStop,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// Option went down alone and may still become a tap or a hold.
    Armed {
        since: Instant,
    },
    /// Option is down but is part of a shortcut, or its recording was cancelled.
    Spoiled,
    Holding,
    Recording,
    RecordingArmed,
    RecordingSpoiled,
}

pub struct Machine {
    mode: HotkeyMode,
    threshold: Duration,
    state: State,
}

impl Machine {
    pub fn new(config: &HotkeyConfig) -> Self {
        Self {
            mode: config.mode,
            threshold: Duration::from_millis(config.hold_threshold_ms),
            state: State::Idle,
        }
    }

    /// For a recording that something other than the hotkey started: a tap stops it.
    pub fn already_recording(config: &HotkeyConfig) -> Self {
        Self {
            state: State::Recording,
            ..Self::new(config)
        }
    }

    pub fn is_recording(&self) -> bool {
        match self.state {
            State::Holding | State::Recording | State::RecordingArmed | State::RecordingSpoiled => {
                true
            }
            State::Idle | State::Armed { .. } | State::Spoiled => false,
        }
    }

    /// Acts on a request from outside. If Option happens to be down, its release does nothing.
    /// Starting twice or stopping while idle is not an error.
    pub fn external(&mut self, request: External) -> Option<Action> {
        let recording = self.is_recording();
        let action = match (request, recording) {
            (External::Toggle | External::Start, false) => Action::ToggleStart,
            (External::Toggle | External::Stop, true) => Action::ToggleStop,
            (External::Cancel, true) => Action::Cancel,
            (External::Start, true) | (External::Stop | External::Cancel, false) => return None,
        };
        let option_is_down = !matches!(self.state, State::Idle | State::Recording);
        self.state = match (recording, option_is_down) {
            (false, false) => State::Recording,
            (false, true) => State::RecordingSpoiled,
            (true, false) => State::Idle,
            (true, true) => State::Spoiled,
        };
        Some(action)
    }

    /// The recording this machine asked for did not start.
    pub fn abandon_recording(&mut self) {
        self.state = match self.state {
            State::Recording => State::Idle,
            State::Holding | State::RecordingArmed | State::RecordingSpoiled => State::Spoiled,
            other => other,
        };
    }

    /// When `tick` must be called if no input arrives first.
    pub fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Armed { since } if self.mode != HotkeyMode::Toggle => {
                Some(since + self.threshold)
            }
            _ => None,
        }
    }

    pub fn tick(&mut self, now: Instant) -> Option<Action> {
        if self.deadline().is_none_or(|deadline| now < deadline) {
            return None;
        }
        self.state = State::Holding;
        Some(Action::HoldStart)
    }

    pub fn input(&mut self, input: Input, at: Instant) -> Option<Action> {
        use State::*;
        let (next, action) = match (self.state, input) {
            (Idle | Spoiled | Armed { .. }, Input::TargetDown) => (Armed { since: at }, None),
            (Armed { since }, Input::TargetUp) => (Idle, self.tap(at - since)),
            (Armed { .. }, Input::Other | Input::Escape) => (Spoiled, None),
            (Spoiled, Input::TargetUp) => (Idle, None),

            (Holding, Input::TargetUp) => (Idle, Some(Action::HoldStop)),
            (Holding, Input::Escape) => (Spoiled, Some(Action::Cancel)),

            (Recording | RecordingSpoiled, Input::TargetDown) => (RecordingArmed, None),
            (RecordingArmed, Input::TargetUp) => (Idle, Some(Action::ToggleStop)),
            (RecordingArmed, Input::Other) => (RecordingSpoiled, None),
            (RecordingSpoiled, Input::TargetUp) => (Recording, None),
            (Recording, Input::Escape) => (Idle, Some(Action::Cancel)),
            (RecordingArmed | RecordingSpoiled, Input::Escape) => (Spoiled, Some(Action::Cancel)),

            (state, _) => (state, None),
        };
        self.state = match action {
            Some(Action::ToggleStart) => Recording,
            _ => next,
        };
        action
    }

    /// A solo press released after `held`. A press past the threshold was a hold that ended
    /// before it could start.
    fn tap(&self, held: Duration) -> Option<Action> {
        match self.mode {
            HotkeyMode::Toggle => Some(Action::ToggleStart),
            HotkeyMode::Hybrid if held < self.threshold => Some(Action::ToggleStart),
            HotkeyMode::Hybrid | HotkeyMode::Hold => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Input::*;

    /// Feeds `(ms, input)` steps, firing the deadline in between as the event loop does.
    fn run(mode: HotkeyMode, steps: &[(u64, Input)]) -> Vec<Action> {
        let config = HotkeyConfig {
            mode,
            ..HotkeyConfig::default()
        };
        let mut machine = Machine::new(&config);
        let start = Instant::now();
        let mut actions = Vec::new();
        for &(ms, input) in steps {
            let at = start + Duration::from_millis(ms);
            if let Some(deadline) = machine.deadline().filter(|d| *d <= at) {
                actions.extend(machine.tick(deadline));
            }
            actions.extend(machine.input(input, at));
        }
        actions
    }

    #[test]
    fn hybrid_tap_toggles() {
        let steps = [
            (0, TargetDown),
            (120, TargetUp),
            (3000, TargetDown),
            (3100, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &steps),
            [Action::ToggleStart, Action::ToggleStop]
        );
    }

    #[test]
    fn hybrid_hold_is_push_to_talk() {
        let steps = [
            (0, TargetDown),
            (2000, TargetUp),
            (3000, TargetDown),
            (3100, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &steps),
            [Action::HoldStart, Action::HoldStop, Action::ToggleStart]
        );
    }

    #[test]
    fn threshold_boundary() {
        assert_eq!(
            run(HotkeyMode::Hybrid, &[(0, TargetDown), (399, TargetUp)]),
            [Action::ToggleStart]
        );
        assert_eq!(
            run(HotkeyMode::Hybrid, &[(0, TargetDown), (400, TargetUp)]),
            [Action::HoldStart, Action::HoldStop]
        );
    }

    #[test]
    fn shortcuts_never_trigger() {
        for mode in [HotkeyMode::Hybrid, HotkeyMode::Toggle, HotkeyMode::Hold] {
            let steps = [(0, TargetDown), (50, Other), (100, TargetUp)];
            assert_eq!(run(mode, &steps), []);
            let steps = [(0, TargetDown), (50, Other), (900, Other), (1500, TargetUp)];
            assert_eq!(run(mode, &steps), []);
        }
    }

    #[test]
    fn shortcut_while_recording_does_not_stop_it() {
        let steps = [
            (0, TargetDown),
            (100, TargetUp),
            (1000, TargetDown),
            (1050, Other),
            (1100, TargetUp),
            (2000, Other),
            (3000, TargetDown),
            (4000, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &steps),
            [Action::ToggleStart, Action::ToggleStop]
        );
    }

    #[test]
    fn escape_cancels_toggle_and_hold() {
        let toggle = [
            (0, TargetDown),
            (100, TargetUp),
            (500, Escape),
            (600, Escape),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &toggle),
            [Action::ToggleStart, Action::Cancel]
        );
        let hold = [
            (0, TargetDown),
            (900, Escape),
            (1000, TargetUp),
            (1100, TargetDown),
            (1200, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &hold),
            [Action::HoldStart, Action::Cancel, Action::ToggleStart]
        );
    }

    #[test]
    fn escape_when_idle_is_ignored() {
        assert_eq!(run(HotkeyMode::Hybrid, &[(0, Escape)]), []);
        assert_eq!(
            run(
                HotkeyMode::Hybrid,
                &[(0, TargetDown), (10, Escape), (20, TargetUp)]
            ),
            []
        );
    }

    #[test]
    fn toggle_mode_ignores_press_length() {
        let steps = [
            (0, TargetDown),
            (1500, TargetUp),
            (2000, TargetDown),
            (4000, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Toggle, &steps),
            [Action::ToggleStart, Action::ToggleStop]
        );
    }

    #[test]
    fn hold_mode_ignores_taps() {
        let steps = [
            (0, TargetDown),
            (100, TargetUp),
            (500, TargetDown),
            (1500, TargetUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hold, &steps),
            [Action::HoldStart, Action::HoldStop]
        );
    }

    #[test]
    fn recovers_from_a_missed_release() {
        let steps = [
            (0, TargetDown),
            (50, Other),
            (5000, TargetDown),
            (5100, TargetUp),
        ];
        assert_eq!(run(HotkeyMode::Hybrid, &steps), [Action::ToggleStart]);
    }

    #[test]
    fn failed_start_returns_to_idle() {
        let config = HotkeyConfig::default();
        let mut m = Machine::new(&config);
        let t = Instant::now();
        m.input(TargetDown, t);
        assert_eq!(m.input(TargetUp, t), Some(Action::ToggleStart));
        m.abandon_recording();
        m.input(TargetDown, t);
        assert_eq!(m.input(TargetUp, t), Some(Action::ToggleStart));
    }

    #[test]
    fn external_recording_is_stopped_by_a_tap() {
        let mut m = Machine::already_recording(&HotkeyConfig::default());
        let t = Instant::now();
        assert_eq!(m.input(TargetDown, t), None);
        assert_eq!(m.input(TargetUp, t), Some(Action::ToggleStop));
    }

    #[test]
    fn external_requests_and_taps_control_the_same_recording() {
        let mut m = Machine::new(&HotkeyConfig::default());
        let t = Instant::now();
        assert_eq!(m.external(External::Toggle), Some(Action::ToggleStart));
        assert!(m.is_recording());
        assert_eq!(m.external(External::Start), None);
        assert_eq!(m.input(TargetDown, t), None);
        assert_eq!(m.input(TargetUp, t), Some(Action::ToggleStop));

        m.input(TargetDown, t);
        assert_eq!(m.input(TargetUp, t), Some(Action::ToggleStart));
        assert_eq!(m.external(External::Toggle), Some(Action::ToggleStop));
        assert!(!m.is_recording());
        assert_eq!(m.external(External::Stop), None);
        assert_eq!(m.external(External::Cancel), None);

        m.external(External::Start);
        assert_eq!(m.input(Escape, t), Some(Action::Cancel));
        m.external(External::Start);
        assert_eq!(m.external(External::Cancel), Some(Action::Cancel));
        assert!(!m.is_recording());
    }

    #[test]
    fn external_requests_while_option_is_down() {
        let t = Instant::now();
        let mut m = Machine::new(&HotkeyConfig::default());
        m.input(TargetDown, t);
        assert_eq!(m.external(External::Start), Some(Action::ToggleStart));
        assert_eq!(m.deadline(), None);
        assert_eq!(m.input(TargetUp, t), None);
        assert!(m.is_recording());

        let mut m = Machine::new(&HotkeyConfig::default());
        m.input(TargetDown, t);
        assert_eq!(
            m.tick(t + Duration::from_millis(400)),
            Some(Action::HoldStart)
        );
        assert_eq!(m.external(External::Stop), Some(Action::ToggleStop));
        assert_eq!(m.input(TargetUp, t), None);
        assert!(!m.is_recording());
    }

    #[test]
    fn external_start_that_fails_returns_to_idle() {
        let mut m = Machine::new(&HotkeyConfig::default());
        m.external(External::Start);
        m.abandon_recording();
        assert!(!m.is_recording());
        assert_eq!(m.external(External::Toggle), Some(Action::ToggleStart));
    }

    #[test]
    fn raw_events_are_classified() {
        const ALT: u64 = 0x8_0000;
        let flags = |keycode, flags| RawEvent::FlagsChanged { keycode, flags };
        let right = HotkeyKey::RightOption;
        let any = HotkeyKey::AnyOption;
        let cases = [
            (flags(61, ALT | 0x40), right, Some(TargetDown)),
            (flags(61, 0x100), right, Some(TargetUp)),
            (flags(61, ALT | 0x40 | FLAG_COMMAND), right, Some(Other)),
            (flags(61, ALT | 0x60), right, Some(Other)),
            (flags(58, ALT | 0x20), right, Some(Other)),
            (
                flags(58, ALT | 0x20),
                HotkeyKey::LeftOption,
                Some(TargetDown),
            ),
            (flags(58, ALT | 0x20), any, Some(TargetDown)),
            (flags(61, ALT | 0x60), any, Some(Other)),
            (flags(55, FLAG_COMMAND), right, Some(Other)),
            (flags(57, 0x1_0000), right, None),
            (flags(61, 0x1_0000 | ALT | 0x40), right, Some(TargetDown)),
            (RawEvent::KeyDown { keycode: 53 }, right, Some(Escape)),
            (RawEvent::KeyDown { keycode: 123 }, right, Some(Other)),
            (RawEvent::MouseDown, right, Some(Other)),
            (RawEvent::Interrupted, right, Some(Other)),
        ];
        for (event, target, expected) in cases {
            assert_eq!(
                Input::from_raw(event, target),
                expected,
                "{event:?} {target:?}"
            );
        }
    }
}
