//! The lyrics track: words or lines placed on the song timeline.

use crate::model::session::{Session, BEATS_PER_BAR};
use serde::{Deserialize, Serialize};

/// Positions closer than this are the same place.
const SAME: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lyric {
    pub id: u32,
    pub beat: f64,
    pub text: String,
}

impl Session {
    fn push_lyric(&mut self, beat: f64, text: &str) -> u32 {
        self.next_lyric_id += 1;
        let id = self.next_lyric_id;
        self.lyrics.push(Lyric {
            id,
            beat: beat.max(0.0),
            text: text.to_string(),
        });
        id
    }

    /// Lyrics are kept in song order.
    pub fn sort_lyrics(&mut self) {
        self.lyrics.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    }

    /// Typed words: one lyric each, a beat apart from `beat` on.
    pub fn add_words(&mut self, beat: f64, text: &str) -> Vec<u32> {
        let ids = text
            .split_whitespace()
            .enumerate()
            .map(|(i, word)| self.push_lyric(beat + i as f64, word))
            .collect();
        self.sort_lyrics();
        ids
    }

    /// Pasted text: one lyric per line, a bar apart from `beat` on, to be put in
    /// place afterwards with Align Lyrics.
    pub fn add_lines(&mut self, beat: f64, text: &str) -> Vec<u32> {
        let ids = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .enumerate()
            .map(|(i, line)| self.push_lyric(beat + i as f64 * BEATS_PER_BAR, line))
            .collect();
        self.sort_lyrics();
        ids
    }

    /// Align Lyrics: the lyric moves to `beat` and the one after it is returned,
    /// to be aligned next. Later lyrics it passed are pushed along, so the order
    /// of the text stays.
    pub fn align_lyric(&mut self, id: u32, beat: f64) -> Option<u32> {
        let i = self.lyrics.iter().position(|l| l.id == id)?;
        let next = self.lyrics.get(i + 1).map(|l| l.id);
        self.lyrics[i].beat = beat.max(0.0);
        for j in i + 1..self.lyrics.len() {
            let before = self.lyrics[j - 1].beat;
            if self.lyrics[j].beat > before + SAME {
                break;
            }
            self.lyrics[j].beat = before + 1.0;
        }
        self.sort_lyrics();
        next
    }

    /// The lyric being sung at `beat`.
    pub fn lyric_at(&self, beat: f64) -> Option<u32> {
        self.lyrics
            .iter()
            .take_while(|l| l.beat <= beat + SAME)
            .last()
            .map(|l| l.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lyrics(s: &Session) -> Vec<(&str, f64)> {
        s.lyrics.iter().map(|l| (l.text.as_str(), l.beat)).collect()
    }

    #[test]
    fn lines_and_words_are_laid_out_in_order() {
        let mut s = Session::new_song();
        s.add_lines(4.0, "one\n\n two \n");
        s.add_words(0.0, "a b");
        assert_eq!(lyrics(&s), vec![("a", 0.0), ("b", 1.0), ("one", 4.0), ("two", 8.0)]);
        assert_eq!(s.lyric_at(5.0), Some(s.lyrics[2].id));
        assert_eq!(s.lyric_at(-1.0), None);
    }

    #[test]
    fn aligning_keeps_the_order_of_the_text() {
        let mut s = Session::new_song();
        let ids = s.add_lines(0.0, "one\ntwo\nthree");
        // Sung later than where it was pasted: the next line moves out of the way
        assert_eq!(s.align_lyric(ids[0], 5.0), Some(ids[1]));
        assert_eq!(lyrics(&s), vec![("one", 5.0), ("two", 6.0), ("three", 8.0)]);
        assert_eq!(s.align_lyric(ids[1], 7.0), Some(ids[2]));
        assert_eq!(s.align_lyric(ids[2], 11.0), None);
        assert_eq!(lyrics(&s), vec![("one", 5.0), ("two", 7.0), ("three", 11.0)]);
    }
}
