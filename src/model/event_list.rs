//! The piano roll's event list (Domino): positions as bar:beat:tick, typed
//! values as small expressions (`480*4`, `@+10` from the value there now), and
//! note names.

use crate::model::pen::{from_ticks, to_ticks, TICKS_PER_BEAT};
use crate::model::session::BEATS_PER_BAR;

/// Bar and beat counted from 1, tick within the beat.
pub fn bbt(beat: f64) -> (i64, i64, i64) {
    let ticks = to_ticks(beat.max(0.0));
    let per_beat = TICKS_PER_BEAT as i64;
    let per_bar = per_beat * BEATS_PER_BAR as i64;
    (ticks / per_bar + 1, ticks % per_bar / per_beat + 1, ticks % per_beat)
}

pub fn bbt_text(beat: f64) -> String {
    let (bar, b, t) = bbt(beat);
    format!("{bar}:{b}:{t:03}")
}

/// `bar:beat:tick` (beat and tick may be left out), or ticks from the song
/// start as an expression (`@` = the position now).
pub fn parse_position(text: &str, now: f64) -> Option<f64> {
    let t = text.trim();
    if t.contains(':') {
        let parts: Vec<&str> = t.split(':').collect();
        if parts.len() > 3 {
            return None;
        }
        let mut v = [1.0, 1.0, 0.0];
        for (k, p) in parts.iter().enumerate() {
            if !p.trim().is_empty() {
                v[k] = eval(p, 0.0)?;
            }
        }
        if v[0] < 1.0 || v[1] < 1.0 {
            return None;
        }
        let beat = (v[0] - 1.0) * BEATS_PER_BAR + (v[1] - 1.0) + v[2] / TICKS_PER_BEAT;
        return Some(beat);
    }
    let ticks = eval(t, to_ticks(now) as f64)?;
    (ticks >= 0.0).then(|| from_ticks(ticks.round() as i64))
}

/// A note name (`C3` = 60, `F#4`, `Bb2`, `C-2`), or a number or expression.
pub fn parse_pitch(text: &str, now: u8) -> Option<u8> {
    let t = text.trim();
    let mut chars = t.chars();
    let first = chars.next()?;
    let base = match first.to_ascii_uppercase() {
        'C' => Some(0),
        'D' => Some(2),
        'E' => Some(4),
        'F' => Some(5),
        'G' => Some(7),
        'A' => Some(9),
        'B' => Some(11),
        _ => None,
    };
    let value = match base {
        Some(base) => {
            let rest = chars.as_str();
            let (acc, rest) = match rest.chars().next() {
                Some('#') | Some('♯') => (1, &rest[rest.chars().next()?.len_utf8()..]),
                Some('b') | Some('♭') => (-1, &rest[rest.chars().next()?.len_utf8()..]),
                _ => (0, rest),
            };
            let octave: i64 = rest.trim().parse().ok()?;
            ((octave + 2) * 12 + base + acc) as f64
        }
        None => eval(t, f64::from(now))?,
    };
    (0.0..=127.0).contains(&value.round()).then(|| value.round() as u8)
}

/// `+ - * /`, brackets and numbers; `@` is the value there now.
pub fn eval(text: &str, now: f64) -> Option<f64> {
    let tokens: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = Parser { t: &tokens, i: 0, now };
    let v = p.sum()?;
    (p.i == tokens.len() && v.is_finite()).then_some(v)
}

struct Parser<'a> {
    t: &'a [char],
    i: usize,
    now: f64,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.t.get(self.i).copied()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.i += 1;
            let r = self.product()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Some(v)
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(op @ ('*' | '/')) = self.peek() {
            self.i += 1;
            let r = self.unary()?;
            v = if op == '*' { v * r } else { v / r };
        }
        Some(v)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            '-' => {
                self.i += 1;
                Some(-self.unary()?)
            }
            '+' => {
                self.i += 1;
                self.unary()
            }
            '(' => {
                self.i += 1;
                let v = self.sum()?;
                (self.peek()? == ')').then(|| self.i += 1)?;
                Some(v)
            }
            '@' => {
                self.i += 1;
                Some(self.now)
            }
            _ => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.i += 1;
                }
                let s: String = self.t[start..self.i].iter().collect();
                s.parse().ok()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_beat_tick() {
        assert_eq!(bbt(0.0), (1, 1, 0));
        assert_eq!(bbt(5.5), (2, 2, 240));
        assert_eq!(bbt_text(4.0 + 1.0 / 480.0), "2:1:001");
        assert_eq!(parse_position("2:2:240", 0.0), Some(5.5));
        assert_eq!(parse_position("960", 0.0), Some(2.0));
        assert_eq!(parse_position("3:", 0.0), Some(8.0));
        assert_eq!(parse_position("480*4", 0.0), Some(4.0));
        assert_eq!(parse_position("@+240", 2.0), Some(2.5));
        assert_eq!(parse_position("@-9999", 2.0), None);
        assert_eq!(parse_position("0:1:0", 0.0), None);
        for beat in [0.0, 3.25, 17.0 + 7.0 / 480.0] {
            assert_eq!(parse_position(&bbt_text(beat), 0.0), Some(beat));
        }
    }

    #[test]
    fn expressions() {
        assert_eq!(eval("480*4", 0.0), Some(1920.0));
        assert_eq!(eval("@+10", 100.0), Some(110.0));
        assert_eq!(eval("(1+2)*3-4/2", 0.0), Some(7.0));
        assert_eq!(eval("-@", 5.0), Some(-5.0));
        assert_eq!(eval("2*", 0.0), None);
        assert_eq!(eval("1/0", 0.0), None);
        assert_eq!(eval("abc", 0.0), None);
    }

    #[test]
    fn note_names() {
        assert_eq!(parse_pitch("C3", 0), Some(60));
        assert_eq!(parse_pitch("c#3", 0), Some(61));
        assert_eq!(parse_pitch("Bb2", 0), Some(58));
        assert_eq!(parse_pitch("C-2", 0), Some(0));
        assert_eq!(parse_pitch("G8", 0), Some(127));
        assert_eq!(parse_pitch("G#8", 0), None);
        assert_eq!(parse_pitch("64", 0), Some(64));
        assert_eq!(parse_pitch("@+12", 60), Some(72));
        assert_eq!(parse_pitch("H3", 0), None);
    }
}
