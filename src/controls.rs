//! What a key or a gamepad button does, and the optional `controls.txt` that
//! extends it, for handhelds whose built-in pad SDL doesn't know.
//!
//!   # an SDL controller mapping, without the GUID and name at its front
//!   pad a:b1,b:b2,x:b0,y:b3,back:b8,start:b9
//!   # a key that does something else, by the character it types
//!   key j advance

/// What the app can be told to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// Get on with it, or confirm the fold being chosen.
    Advance,
    /// Hold the diagram view.
    Diagram,
    Pause,
    /// Held down, and let go: hold it to start a new sheet.
    NewDown,
    NewUp,
    /// Save the crease drawing as it is now.
    SaveDrawing,
    /// Save the frame on screen.
    SaveFrame,
    /// The power button: save and get out of the way so the device can sleep.
    Power,
    Quit,
    /// Choose among offered folds.
    Left,
    Right,
    Up,
    Down,
    /// Any other key or button: counts as someone being there.
    Other,
}

/// Names for `key` lines.
const ACTIONS: [(&str, Input); 11] = [
    ("advance", Input::Advance),
    ("diagram", Input::Diagram),
    ("pause", Input::Pause),
    ("new", Input::NewDown),
    ("drawing", Input::SaveDrawing),
    ("frame", Input::SaveFrame),
    ("quit", Input::Quit),
    ("left", Input::Left),
    ("right", Input::Right),
    ("up", Input::Up),
    ("down", Input::Down),
];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Controls {
    /// SDL mapping for the pads on this machine, without GUID and name.
    pub pad: Option<String>,
    /// (SDL keycode, what it does), ahead of the built-in keys.
    keys: Vec<(i32, Input)>,
}

impl Controls {
    /// Reads `controls.txt`; also returns what it couldn't make sense of.
    pub fn parse(text: &str) -> (Controls, Vec<String>) {
        let (mut c, mut bad) = (Controls::default(), Vec::new());
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                ["pad", map] if map.contains(':') => c.pad = Some(map.trim_end_matches(',').to_string()),
                ["key", k, action] if k.len() == 1 && k.as_bytes()[0].is_ascii_graphic() => {
                    match ACTIONS.iter().find(|(name, _)| *name == action) {
                        Some(&(_, i)) => c.keys.push((k.as_bytes()[0].to_ascii_lowercase() as i32, i)),
                        None => bad.push(format!("line {}: unknown action {action}", n + 1)),
                    }
                }
                _ => bad.push(format!("line {}: {line}", n + 1)),
            }
        }
        (c, bad)
    }

    /// A key going down or up, by SDL keycode.
    pub fn key(&self, sym: i32, down: bool) -> Option<Input> {
        let i = self.keys.iter().find(|(k, _)| *k == sym).map(|&(_, i)| i).unwrap_or(match sym {
            0x1b | 0x71 => Input::Quit,    // Esc, q
            0x20 => Input::Advance,        // space
            0x64 => Input::Diagram,        // d
            0x70 | 0x0d => Input::Pause,   // p, Return
            0x6e => Input::NewDown,        // n
            0x73 => Input::SaveDrawing,    // s
            0x66 => Input::SaveFrame,      // f
            0x4000_0050 => Input::Left,
            0x4000_004F => Input::Right,
            0x4000_0052 => Input::Up,
            0x4000_0051 => Input::Down,
            _ => Input::Other,
        });
        press(i, down)
    }
}

/// A button on a gamepad SDL knows, by SDL_GameControllerButton.
pub fn button(n: u8, down: bool) -> Option<Input> {
    let i = match n {
        0 => Input::Advance,      // A
        1 | 5 => Input::Quit,     // B, guide
        2 => Input::Diagram,      // X
        3 => Input::NewDown,      // Y
        4 | 9 => Input::SaveDrawing, // back, left shoulder
        6 => Input::Pause,        // start
        10 => Input::SaveFrame,   // right shoulder
        11 => Input::Up,
        12 => Input::Down,
        13 => Input::Left,
        14 => Input::Right,
        _ => Input::Other,
    };
    press(i, down)
}

/// Everything acts on press; only holding for a new sheet cares about release.
fn press(i: Input, down: bool) -> Option<Input> {
    match (i, down) {
        (i, true) => Some(i),
        (Input::NewDown, false) => Some(Input::NewUp),
        _ => None,
    }
}

/// The left stick as four directions. A push counts once, until it comes most
/// of the way back, so a stick resting near the threshold doesn't chatter.
#[derive(Default)]
pub struct Stick {
    dir: [i8; 2],
}

impl Stick {
    /// Axis 0 is x, 1 is y (down positive); others are not the left stick.
    pub fn axis(&mut self, axis: u8, v: i16) -> Option<Input> {
        let at = self.dir.get_mut(axis as usize)?;
        let v = v as i32;
        let dir = if v.abs() > 16000 { v.signum() as i8 } else if v.abs() < 8000 { 0 } else { *at };
        if dir == *at {
            return None;
        }
        *at = dir;
        match (axis, dir) {
            (0, -1) => Some(Input::Left),
            (0, 1) => Some(Input::Right),
            (1, -1) => Some(Input::Up),
            (1, 1) => Some(Input::Down),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_keys() {
        let c = Controls::default();
        assert_eq!(c.key(0x20, true), Some(Input::Advance));
        assert_eq!(c.key(0x71, true), Some(Input::Quit));
        assert_eq!(c.key(0x6e, true), Some(Input::NewDown));
        assert_eq!(c.key(0x6e, false), Some(Input::NewUp));
        assert_eq!(c.key(0x20, false), None, "only new-sheet cares about release");
        assert_eq!(c.key(0x4000_0050, true), Some(Input::Left));
        assert_eq!(c.key(0x6a, true), Some(Input::Other), "an unmapped key still counts");
        assert_eq!(c.key(0x6a, false), None);
    }

    #[test]
    fn controls_file_adds_keys_and_a_pad() {
        let text = "# a comment\n\npad a:b1,b:b2,dpleft:-a0,\nkey j advance\nkey I new\nkey q frame\n";
        let (c, bad) = Controls::parse(text);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(c.pad.as_deref(), Some("a:b1,b:b2,dpleft:-a0"));
        assert_eq!(c.key(0x6a, true), Some(Input::Advance));
        assert_eq!((c.key(0x69, true), c.key(0x69, false)), (Some(Input::NewDown), Some(Input::NewUp)));
        assert_eq!(c.key(0x71, true), Some(Input::SaveFrame), "the file wins over a built-in key");
        assert_eq!(c.key(0x1b, true), Some(Input::Quit), "the rest stay");
    }

    #[test]
    fn bad_lines_are_reported_and_skipped() {
        let (c, bad) = Controls::parse("key j fly\nkey jj advance\npad nonsense\nwhat\nkey k quit\n");
        assert_eq!(bad.len(), 4, "{bad:?}");
        assert_eq!(c.pad, None);
        assert_eq!(c.key(0x6b, true), Some(Input::Quit), "good lines still work");
        assert_eq!(c.key(0x6a, true), Some(Input::Other));
    }

    #[test]
    fn gamepad_buttons() {
        assert_eq!(button(0, true), Some(Input::Advance));
        assert_eq!(button(1, true), Some(Input::Quit));
        assert_eq!((button(3, true), button(3, false)), (Some(Input::NewDown), Some(Input::NewUp)));
        assert_eq!(button(13, true), Some(Input::Left));
        assert_eq!(button(7, true), Some(Input::Other), "a stick click is just activity");
        assert_eq!(button(0, false), None);
    }

    #[test]
    fn stick_pushes_count_once() {
        let mut s = Stick::default();
        assert_eq!(s.axis(0, -32768), Some(Input::Left));
        assert_eq!(s.axis(0, -20000), None, "held");
        assert_eq!(s.axis(0, -15000), None, "just under the threshold is still held");
        assert_eq!(s.axis(0, -17000), None, "so it doesn't chatter");
        assert_eq!(s.axis(0, 0), None, "back to centre is not a push");
        assert_eq!(s.axis(0, 32767), Some(Input::Right));
        assert_eq!(s.axis(1, 32767), Some(Input::Down));
        assert_eq!(s.axis(2, 32767), None, "the right stick does nothing");
        assert_eq!(s.axis(5, 32767), None, "nor do the triggers");
    }
}
