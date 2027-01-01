//! Solo-Option gesture recognition. Pure logic: time comes in with every call, and the event tap
//! lives in `platform::macos::hotkey`.
use crate::config::{HotkeyConfig, HotkeyKey, HotkeyMode, TranslateKey};
use std::time::{Duration, Instant};

const KEY_RIGHT_COMMAND: i64 = 54;
const KEY_LEFT_COMMAND: i64 = 55;
const KEY_LEFT_SHIFT: i64 = 56;
const KEY_LEFT_OPTION: i64 = 58;
const KEY_LEFT_CONTROL: i64 = 59;
const KEY_RIGHT_SHIFT: i64 = 60;
const KEY_RIGHT_OPTION: i64 = 61;
const KEY_RIGHT_CONTROL: i64 = 62;
const KEY_CAPS_LOCK: i64 = 57;
const KEY_ESCAPE: i64 = 53;

const FLAG_SHIFT: u64 = 0x2_0000;
const FLAG_CONTROL: u64 = 0x4_0000;
const FLAG_COMMAND: u64 = 0x10_0000;
const FLAG_FN: u64 = 0x80_0000;
// One physical key each. The flags above are set by the keys of both sides.
const FLAG_LEFT_CONTROL: u64 = 0x1;
const FLAG_LEFT_SHIFT: u64 = 0x2;
const FLAG_RIGHT_SHIFT: u64 = 0x4;
const FLAG_LEFT_COMMAND: u64 = 0x8;
const FLAG_RIGHT_COMMAND: u64 = 0x10;
const FLAG_LEFT_OPTION: u64 = 0x20;
const FLAG_RIGHT_OPTION: u64 = 0x40;
const FLAG_RIGHT_CONTROL: u64 = 0x2000;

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
    /// Switch translation of the current recording.
    Translate,
}

/// An event as the gesture machine needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    TargetDown,
    TargetUp,
    TranslateDown,
    TranslateUp,
    Escape,
    /// Anything that makes the current Option press part of a shortcut.
    Other,
}

impl Input {
    /// Without a `translate_key` there is never a `TranslateDown` or `TranslateUp`.
    pub fn from_raw(
        event: RawEvent,
        target: HotkeyKey,
        translate_key: Option<TranslateKey>,
    ) -> Option<Self> {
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
        if let Some(key) = translate_key.and_then(|key| translate_modifier(key, keycode, target)) {
            return Some(if flags & key.flag == 0 {
                Self::TranslateUp
            } else if flags & key.others(target) != 0 {
                Self::Other
            } else {
                Self::TranslateDown
            });
        }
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

struct Modifier {
    flag: u64,
    /// Set by this key and the same one on the other side.
    shared_flag: u64,
}

impl Modifier {
    /// Flags that make a press of this key part of a shortcut. The recording Option is not one of
    /// them, as it is down during push-to-talk.
    fn others(&self, target: HotkeyKey) -> u64 {
        let recording = match target {
            HotkeyKey::LeftOption => FLAG_LEFT_OPTION,
            HotkeyKey::RightOption => FLAG_RIGHT_OPTION,
            HotkeyKey::AnyOption => FLAG_LEFT_OPTION | FLAG_RIGHT_OPTION,
        };
        let either_side = FLAG_SHIFT | FLAG_CONTROL | FLAG_COMMAND | FLAG_FN;
        let one_side = FLAG_LEFT_SHIFT
            | FLAG_RIGHT_SHIFT
            | FLAG_LEFT_CONTROL
            | FLAG_RIGHT_CONTROL
            | FLAG_LEFT_COMMAND
            | FLAG_RIGHT_COMMAND
            | FLAG_LEFT_OPTION
            | FLAG_RIGHT_OPTION;
        either_side & !self.shared_flag | one_side & !self.flag & !recording
    }
}

/// The modifier behind `keycode` if it is the configured translate key.
fn translate_modifier(key: TranslateKey, keycode: i64, target: HotkeyKey) -> Option<Modifier> {
    use TranslateKey::*;
    let (flag, shared_flag) = match (key, keycode) {
        (LeftShift | AnyShift, KEY_LEFT_SHIFT) => (FLAG_LEFT_SHIFT, FLAG_SHIFT),
        (RightShift | AnyShift, KEY_RIGHT_SHIFT) => (FLAG_RIGHT_SHIFT, FLAG_SHIFT),
        (LeftCommand, KEY_LEFT_COMMAND) => (FLAG_LEFT_COMMAND, FLAG_COMMAND),
        (RightCommand, KEY_RIGHT_COMMAND) => (FLAG_RIGHT_COMMAND, FLAG_COMMAND),
        (Control, KEY_LEFT_CONTROL) => (FLAG_LEFT_CONTROL, FLAG_CONTROL),
        (Control, KEY_RIGHT_CONTROL) => (FLAG_RIGHT_CONTROL, FLAG_CONTROL),
        (OtherOption, KEY_LEFT_OPTION) if target == HotkeyKey::RightOption => (FLAG_LEFT_OPTION, 0),
        (OtherOption, KEY_RIGHT_OPTION) if target == HotkeyKey::LeftOption => {
            (FLAG_RIGHT_OPTION, 0)
        }
        _ => return None,
    };
    Some(Modifier { flag, shared_flag })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleStart,
    ToggleStop,
    HoldStart,
    HoldStop,
    Cancel,
    /// Only while recording, which goes on.
    ToggleTranslate,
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
    /// The translate key went down while recording, and nothing else happened since.
    translate_armed: bool,
}

impl Machine {
    pub fn new(config: &HotkeyConfig) -> Self {
        Self {
            mode: config.mode,
            threshold: Duration::from_millis(config.hold_threshold_ms),
            state: State::Idle,
            translate_armed: false,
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
            (External::Translate, true) => return Some(Action::ToggleTranslate),
            (External::Translate, false) => return None,
            (External::Toggle | External::Start, false) => Action::ToggleStart,
            (External::Toggle | External::Stop, true) => Action::ToggleStop,
            (External::Cancel, true) => Action::Cancel,
            (External::Start, true) | (External::Stop | External::Cancel, false) => return None,
        };
        self.translate_armed = false;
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
        self.translate_armed = false;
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
        // Any input but the release of the translate key ends its tap.
        let translate_tapped = std::mem::take(&mut self.translate_armed);
        let input = match (self.state, input) {
            (Recording | Holding | RecordingSpoiled, Input::TranslateDown) => {
                self.translate_armed = true;
                return None;
            }
            (Recording | Holding | RecordingSpoiled, Input::TranslateUp) => {
                return translate_tapped.then_some(Action::ToggleTranslate);
            }
            (_, Input::TranslateDown | Input::TranslateUp) => Input::Other,
            (_, input) => input,
        };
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
                Input::from_raw(event, target, None),
                expected,
                "{event:?} {target:?}"
            );
        }
    }

    #[test]
    fn solo_taps_of_the_translate_key_toggle_it_while_recording() {
        let steps = [
            (0, TargetDown),
            (100, TargetUp),
            (1000, TranslateDown),
            (1100, TranslateUp),
            (2000, TranslateDown),
            (2100, TranslateUp),
            (3000, TargetDown),
            (3100, TargetUp),
            (4000, TranslateDown),
            (4100, TranslateUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &steps),
            [
                Action::ToggleStart,
                Action::ToggleTranslate,
                Action::ToggleTranslate,
                Action::ToggleStop
            ]
        );
    }

    #[test]
    fn the_translate_key_as_part_of_a_shortcut_does_nothing() {
        let steps = [
            (0, TargetDown),
            (100, TargetUp),
            (1000, TranslateDown),
            (1050, Other),
            (1100, TranslateUp),
            // Typed with Option down to stop: neither stops nor translates.
            (2000, TargetDown),
            (2050, TranslateDown),
            (2100, TranslateUp),
            (2150, TargetUp),
            (3000, TranslateDown),
            (3050, Escape),
            (3100, TranslateUp),
        ];
        assert_eq!(
            run(HotkeyMode::Hybrid, &steps),
            [Action::ToggleStart, Action::Cancel]
        );
    }

    #[test]
    fn push_to_talk_goes_on_while_translation_is_toggled() {
        for mode in [HotkeyMode::Hybrid, HotkeyMode::Hold] {
            let steps = [
                (0, TargetDown),
                (1000, TranslateDown),
                (1100, TranslateUp),
                (2000, TargetUp),
            ];
            assert_eq!(
                run(mode, &steps),
                [Action::HoldStart, Action::ToggleTranslate, Action::HoldStop]
            );
            // Released after the recording has ended.
            let steps = [
                (0, TargetDown),
                (1000, TranslateDown),
                (2000, TargetUp),
                (2100, TranslateUp),
            ];
            assert_eq!(run(mode, &steps), [Action::HoldStart, Action::HoldStop]);
        }
    }

    #[test]
    fn the_translate_key_is_an_ordinary_modifier_when_idle() {
        for mode in [HotkeyMode::Hybrid, HotkeyMode::Toggle, HotkeyMode::Hold] {
            let steps = [
                (0, TranslateDown),
                (50, TranslateUp),
                (100, TargetDown),
                (150, TranslateDown),
                (200, TranslateUp),
                (1500, TargetUp),
            ];
            assert_eq!(run(mode, &steps), []);
        }
    }

    #[test]
    fn external_translate_needs_a_recording_and_keeps_it() {
        let mut m = Machine::new(&HotkeyConfig::default());
        assert_eq!(m.external(External::Translate), None);
        assert!(!m.is_recording());
        m.external(External::Start);
        for _ in 0..2 {
            let action = m.external(External::Translate);
            assert_eq!(action, Some(Action::ToggleTranslate));
            assert!(m.is_recording());
        }
        let t = Instant::now();
        m.input(TranslateDown, t);
        assert_eq!(m.external(External::Stop), Some(Action::ToggleStop));
        m.external(External::Start);
        assert_eq!(m.input(TranslateUp, t), None, "pressed for the last one");
    }

    #[test]
    fn translate_keys_are_classified() {
        use HotkeyKey::{AnyOption, LeftOption, RightOption};
        use TranslateKey::*;
        const SHIFT_L: u64 = FLAG_SHIFT | 0x2;
        const SHIFT_R: u64 = FLAG_SHIFT | 0x4;
        const COMMAND_L: u64 = FLAG_COMMAND | 0x8;
        const COMMAND_R: u64 = FLAG_COMMAND | 0x10;
        const CONTROL_L: u64 = FLAG_CONTROL | 0x1;
        const CONTROL_R: u64 = FLAG_CONTROL | 0x2000;
        const OPTION_L: u64 = 0x8_0020;
        const OPTION_R: u64 = 0x8_0040;
        const CAPS: u64 = 0x1_0000;
        let cases = [
            (RightShift, RightOption, 60, SHIFT_R, TranslateDown),
            (RightShift, RightOption, 60, 0x100, TranslateUp),
            (RightShift, RightOption, 60, SHIFT_R | CAPS, TranslateDown),
            (RightShift, RightOption, 56, SHIFT_L, Other),
            (RightShift, RightOption, 60, SHIFT_R | SHIFT_L, Other),
            (RightShift, RightOption, 60, SHIFT_L, TranslateUp),
            // Push-to-talk, and its release.
            (
                RightShift,
                RightOption,
                60,
                SHIFT_R | OPTION_R,
                TranslateDown,
            ),
            (RightShift, RightOption, 60, OPTION_R, TranslateUp),
            (RightShift, RightOption, 61, SHIFT_R, TargetUp),
            (RightShift, AnyOption, 60, SHIFT_R | OPTION_L, TranslateDown),
            (RightShift, RightOption, 60, SHIFT_R | OPTION_L, Other),
            (RightShift, RightOption, 60, SHIFT_R | COMMAND_L, Other),
            (RightShift, RightOption, 60, SHIFT_R | CONTROL_L, Other),
            (RightShift, RightOption, 60, SHIFT_R | FLAG_FN, Other),
            (RightShift, RightOption, 55, COMMAND_L | SHIFT_R, Other),
            (LeftShift, RightOption, 56, SHIFT_L, TranslateDown),
            (LeftShift, RightOption, 60, SHIFT_R, Other),
            (AnyShift, RightOption, 56, SHIFT_L, TranslateDown),
            (AnyShift, RightOption, 60, SHIFT_R, TranslateDown),
            (AnyShift, RightOption, 60, SHIFT_R | SHIFT_L, Other),
            (RightCommand, RightOption, 54, COMMAND_R, TranslateDown),
            (RightCommand, RightOption, 54, COMMAND_R | SHIFT_L, Other),
            (RightCommand, RightOption, 55, COMMAND_L, Other),
            (LeftCommand, RightOption, 55, COMMAND_L, TranslateDown),
            (Control, RightOption, 59, CONTROL_L, TranslateDown),
            (
                Control,
                RightOption,
                62,
                CONTROL_R | OPTION_R,
                TranslateDown,
            ),
            (Control, RightOption, 62, 0, TranslateUp),
            (OtherOption, RightOption, 58, OPTION_L, TranslateDown),
            (
                OtherOption,
                RightOption,
                58,
                OPTION_L | OPTION_R,
                TranslateDown,
            ),
            (OtherOption, RightOption, 61, OPTION_R, TargetDown),
            (OtherOption, LeftOption, 61, OPTION_R, TranslateDown),
            (OtherOption, LeftOption, 58, OPTION_L, TargetDown),
            (OtherOption, AnyOption, 58, OPTION_L, TargetDown),
            (OtherOption, AnyOption, 61, 0, TargetUp),
        ];
        for (key, target, keycode, flags, expected) in cases {
            let event = RawEvent::FlagsChanged { keycode, flags };
            assert_eq!(
                Input::from_raw(event, target, Some(key)),
                Some(expected),
                "{key:?} {target:?} {event:?}"
            );
            let disabled = Input::from_raw(event, target, None);
            assert!(
                !matches!(disabled, Some(TranslateDown | TranslateUp)),
                "{event:?}"
            );
        }
    }

    #[test]
    fn without_a_translate_key_nothing_toggles_translation() {
        let mut m = Machine::new(&HotkeyConfig::default());
        m.external(External::Start);
        for flags in [FLAG_SHIFT | 0x4, 0] {
            let event = RawEvent::FlagsChanged { keycode: 60, flags };
            let input = Input::from_raw(event, HotkeyKey::RightOption, None).unwrap();
            assert_eq!(m.input(input, Instant::now()), None);
        }
        assert!(m.is_recording());
    }
}
