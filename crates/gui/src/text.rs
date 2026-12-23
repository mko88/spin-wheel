//! Fits texts into boxes and slices by wrapping and, if that is not enough,
//! shrinking them. Uses the real widths of the font.

use std::cell::RefCell;
use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;

/// Font size at which texts are measured.
pub const MEASURED: f32 = 100.0;
/// Room left at the end of each line, as kerning differs between words.
const SLACK: f32 = 0.98;
/// Words are only broken if that makes the text this much larger.
const WORTH_BREAKING: f32 = 1.15;
const SMALLEST: f32 = 0.01;
/// Below this font size a text on the wheel is only a line.
const VISIBLE: f32 = 1.0;
/// Below this font size words may be broken.
const READABLE: f32 = 10.0;
/// Radius of the disc that texts may use.
const DISC: f32 = 0.95;
/// Width of a slice that texts may use.
const WEDGE: f32 = 0.92;
const MOST_CACHED: usize = 50_000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    /// Empty for the app font.
    pub family: String,
    pub weight: u16,
    pub italic: bool,
}

/// Width and height of a text on one line at [`MEASURED`].
pub type Measure = Box<dyn Fn(&str, &Face) -> (f32, f32)>;
type Sizes = HashMap<String, (f32, f32)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    /// With line breaks.
    pub text: String,
    /// Font size.
    pub size: f32,
    /// Height of the lines.
    pub height: f32,
}

/// A text for a slice. It ends at `right`, seen from the centre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SliceFit {
    pub fit: Fit,
    pub right: f32,
}

pub struct Fitter {
    measure: Measure,
    known: RefCell<HashMap<Face, Sizes>>,
}

struct Word<'a> {
    text: &'a str,
    width: f32,
    /// Each character with its width, once words may be broken.
    parts: Vec<(&'a str, f32)>,
}

struct Words<'a> {
    words: Vec<Word<'a>>,
    space: f32,
    line: f32,
}

impl Fitter {
    pub fn new(measure: Measure) -> Self {
        Self {
            measure,
            known: RefCell::default(),
        }
    }

    fn size(&self, text: &str, face: &Face) -> (f32, f32) {
        if let Some(known) = self.known.borrow().get(face).and_then(|k| k.get(text)) {
            return *known;
        }
        let size = (self.measure)(text, face);
        let mut known = self.known.borrow_mut();
        if known.values().map(HashMap::len).sum::<usize>() >= MOST_CACHED {
            known.clear();
        }
        let of_face = known.entry(face.clone()).or_default();
        of_face.insert(text.into(), size);
        size
    }

    fn words<'a>(&self, text: &'a str, face: &Face) -> Words<'a> {
        let mut line = 1.0_f32;
        let words = text
            .split_whitespace()
            .map(|text| {
                let (width, height) = self.size(text, face);
                line = line.max(height);
                Word {
                    text,
                    width,
                    parts: Vec::new(),
                }
            })
            .collect();
        let space = self.size("n n", face).0 - self.size("nn", face).0;
        Words { words, space, line }
    }

    fn split(&self, words: &mut Words, face: &Face) {
        for word in &mut words.words {
            let parts = word.text.graphemes(true);
            word.parts = parts.map(|p| (p, self.size(p, face).0)).collect();
        }
    }

    /// The largest that fits, up to the font size `most`.
    pub fn fit_box(
        &self,
        text: &str,
        face: &Face,
        room: (f32, f32),
        most: f32,
        readable: f32,
    ) -> Fit {
        let mut words = self.words(text, face);
        let mut size = words.largest(room, most, SMALLEST);
        if size < readable.min(most) {
            self.split(&mut words, face);
            let broken = words.largest(room, most, SMALLEST);
            if broken > size * WORTH_BREAKING {
                size = broken;
            } else {
                words.unsplit();
            }
        }
        words.fit(room.0, size)
    }

    /// `sweep` in degrees, `size` scales the largest font size. Nothing may be nearer to the centre than `hub`.
    pub fn fit_slice(
        &self,
        text: &str,
        face: &Face,
        size: f32,
        sweep: f32,
        radius: f32,
        hub: f32,
    ) -> SliceFit {
        if sweep <= 0.0 || radius <= hub {
            return SliceFit::default();
        }
        let most = (radius * 0.075).clamp(14.0, 40.0) * size;
        let mut words = self.words(text, face);
        let mut best = words.largest_in_slice(sweep, radius, hub, most);
        if best.1 < READABLE.min(most) {
            self.split(&mut words, face);
            let broken = words.largest_in_slice(sweep, radius, hub, most);
            if broken.1 > best.1 * WORTH_BREAKING {
                best = broken;
            } else {
                words.unsplit();
            }
        }
        let (width, size) = best;
        if size < VISIBLE {
            return SliceFit::default();
        }
        let fit = words.fit(width, size);
        let right = outer(radius, fit.height);
        SliceFit { fit, right }
    }
}

/// Where a block of this height reaches the edge of the disc.
fn outer(radius: f32, height: f32) -> f32 {
    let reach = radius * DISC;
    (reach * reach - height * height / 4.0).max(0.0).sqrt()
}

/// Width of a slice for each unit of distance from the centre.
fn opening(sweep: f32) -> f32 {
    2.0 * (sweep.clamp(0.0, 179.0) / 2.0).to_radians().tan()
}

/// Scale for a text fitted for the sweep `fitted` while the slice has another.
pub fn scale_for(sweep: f32, fitted: f32) -> f32 {
    if fitted <= 0.0 {
        return 0.0;
    }
    (opening(sweep) / opening(fitted)).min(1.0)
}

impl Words<'_> {
    fn unsplit(&mut self) {
        for word in &mut self.words {
            word.parts.clear();
        }
    }

    /// Number of lines, `None` if a word is too wide. Writes them to `out`.
    fn wrap(&self, room: f32, mut out: Option<&mut String>) -> Option<usize> {
        let mut put = |text: &str| {
            if let Some(out) = out.as_deref_mut() {
                out.push_str(text);
            }
        };
        let mut lines = 1;
        let mut at = 0.0;
        for (i, word) in self.words.iter().enumerate() {
            if i > 0 {
                if at + self.space + word.width <= room {
                    put(" ");
                    at += self.space;
                } else {
                    put("\n");
                    lines += 1;
                    at = 0.0;
                }
            }
            if at + word.width <= room {
                put(word.text);
                at += word.width;
                continue;
            }
            if word.parts.is_empty() {
                return None;
            }
            for (part, width) in &word.parts {
                if at > 0.0 && at + width > room {
                    put("\n");
                    lines += 1;
                    at = 0.0;
                }
                if *width > room {
                    return None;
                }
                put(part);
                at += width;
            }
        }
        Some(lines)
    }

    fn fits(&self, (width, height): (f32, f32), size: f32) -> bool {
        let scale = size / MEASURED;
        let lines = self.wrap(width * SLACK / scale, None);
        lines.is_some_and(|n| n as f32 * self.line * scale <= height)
    }

    /// Largest font size that fits, or `least`.
    fn largest(&self, room: (f32, f32), most: f32, least: f32) -> f32 {
        if self.fits(room, most) {
            return most;
        }
        let (mut low, mut high) = (least, most);
        while high > low * 1.01 {
            let middle = (low * high).sqrt();
            if self.fits(room, middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Width of the box and font size.
    fn largest_in_slice(&self, sweep: f32, radius: f32, hub: f32, most: f32) -> (f32, f32) {
        let (start, end) = (hub + 8.0, radius * DISC);
        let mut best = (0.0, SMALLEST);
        for step in 0..12 {
            let inner = start + (end - start) * step as f32 / 12.0;
            let widest = (inner * opening(sweep) * WEDGE).min(radius * 1.6);
            for share in [1.0, 0.5, 0.25] {
                let room = (outer(radius, widest * share) - inner, widest * share);
                if room.0 <= 0.0 || !self.fits(room, best.1 * 1.02) {
                    continue;
                }
                best = (room.0, self.largest(room, most, best.1));
                if best.1 >= most {
                    return best;
                }
            }
        }
        best
    }

    fn fit(&self, width: f32, size: f32) -> Fit {
        let scale = size / MEASURED;
        let mut text = String::new();
        let lines = self.wrap(width * SLACK / scale, Some(&mut text));
        Fit {
            text,
            size,
            height: lines.unwrap_or(1) as f32 * self.line * scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACE: Face = Face {
        family: String::new(),
        weight: 400,
        italic: false,
    };

    /// Every character is 50 wide at [`MEASURED`], lines are 120 high.
    fn fitter() -> Fitter {
        Fitter::new(Box::new(|text, _| {
            (text.graphemes(true).count() as f32 * 50.0, 120.0)
        }))
    }

    fn fit(text: &str, room: (f32, f32), most: f32) -> Fit {
        fitter().fit_box(text, &FACE, room, most, 10.0)
    }

    #[test]
    fn wraps_before_it_shrinks() {
        assert_eq!(fit("one two", (200.0, 100.0), 20.0).text, "one two");
        let wrapped = fit("one two", (50.0, 100.0), 20.0);
        assert_eq!((wrapped.text.as_str(), wrapped.size), ("one\ntwo", 20.0));
        assert!((wrapped.height - 48.0).abs() < 0.01);
        // Two lines of 24 do not fit, one would be smaller.
        let shrunk = fit("one two", (50.0, 40.0), 20.0);
        assert!((16.4..=16.7).contains(&shrunk.size), "{shrunk:?}");
        assert_eq!(shrunk.text, "one\ntwo");
    }

    #[test]
    fn words_stay_whole_while_readable() {
        assert_eq!(fit("wonderful", (60.0, 200.0), 20.0).text, "wonderful");
        let long = "x".repeat(256);
        let broken = fit(&long, (60.0, 200.0), 20.0);
        assert!(
            broken.size > 5.0 && broken.text.contains('\n'),
            "{broken:?}"
        );
        assert_eq!(broken.text.replace('\n', ""), long);
        // Characters of several code points stay whole.
        let flags = "🇷🇴👨‍👩‍👧".repeat(60);
        let broken = fit(&flags, (60.0, 200.0), 20.0).text;
        for line in broken.lines() {
            assert!(
                line.graphemes(true)
                    .all(|g| "🇷🇴👨‍👩‍👧".contains(g) && g.chars().count() > 1)
            );
        }
    }

    #[test]
    fn everything_fits_into_any_box() {
        let long = "a bc def ghij klmnopqrstuvwxyz ".repeat(20);
        for text in ["", "a", "some words", long.trim(), &"W".repeat(1000)] {
            for room in [(300.0, 200.0), (30.0, 300.0), (300.0, 8.0), (3.0, 3.0)] {
                let fit = fit(text, room, 40.0);
                assert!(
                    fit.height <= room.1 * 1.001 && fit.size > 0.0,
                    "{room:?} {fit:?}"
                );
                for line in fit.text.lines() {
                    let width = line.chars().count() as f32 * 0.5 * fit.size;
                    assert!(width <= room.0, "{room:?} {line}");
                }
                let letters = |t: &str| t.split_whitespace().collect::<String>();
                assert_eq!(letters(&fit.text), letters(text));
            }
        }
    }

    #[test]
    fn slices_hold_their_text() {
        let long = "word ".repeat(51) + "x";
        assert_eq!(long.len(), 256);
        let mut before = f32::MAX;
        for sweep in [360.0, 180.0, 90.0, 45.0, 20.0, 9.0, 3.6] {
            for text in ["Pizza", &long, &"W".repeat(256)] {
                let slice = fitter().fit_slice(text, &FACE, 1.0, sweep, 250.0, 45.0);
                let Fit { text, size, height } = &slice.fit;
                assert!(*size >= 1.0, "{sweep} {slice:?}");
                let widest = text.lines().map(|l| l.len()).max().unwrap() as f32 * 0.5 * size;
                let inner = slice.right - widest;
                assert!(inner >= 45.0, "{sweep} {slice:?}");
                assert!(slice.right.hypot(height / 2.0) <= 250.0 * 0.951);
                if sweep < 180.0 {
                    assert!(*height <= inner * opening(sweep), "{sweep} {slice:?}");
                }
            }
            let size = fitter()
                .fit_slice(&long, &FACE, 1.0, sweep, 250.0, 45.0)
                .fit
                .size;
            assert!(size <= before);
            before = size;
        }
        // Short names keep the full size in ordinary slices.
        for sweep in [360.0, 90.0, 45.0] {
            let slice = fitter().fit_slice("Pizza", &FACE, 1.0, sweep, 250.0, 45.0);
            assert_eq!(slice.fit.size, 18.75);
            assert!(slice.right > 230.0);
        }
        // Too thin for any text.
        let thin = fitter().fit_slice("Pizza", &FACE, 1.0, 0.01, 250.0, 45.0);
        assert_eq!(thin, SliceFit::default());
    }

    #[test]
    fn a_text_size_applies_where_there_is_room() {
        let size = |text: &str, factor, sweep| {
            let slice = fitter().fit_slice(text, &FACE, factor, sweep, 250.0, 45.0);
            let widest = slice.fit.text.lines().map(str::len).max().unwrap();
            let inner = slice.right - widest as f32 * 0.5 * slice.fit.size;
            assert!(inner >= 45.0 && slice.fit.height <= inner * opening(sweep));
            slice.fit.size
        };
        for (factor, expected) in [(0.5, 9.375), (1.0, 18.75), (2.0, 37.5)] {
            assert_eq!(size("Pizza", factor, 60.0), expected);
        }
        // No more room.
        let long = "word ".repeat(51) + "x";
        let (normal, large) = (size(&long, 1.0, 20.0), size(&long, 2.0, 20.0));
        assert!(
            large < 18.75 && (large / normal - 1.0).abs() < 0.03,
            "{normal} {large}"
        );
    }

    #[test]
    fn texts_shrink_with_their_slice() {
        assert_eq!(scale_for(40.0, 40.0), 1.0);
        assert_eq!(scale_for(300.0, 40.0), 1.0);
        assert_eq!(scale_for(0.0, 40.0), 0.0);
        assert!((0.4..0.6).contains(&scale_for(20.0, 40.0)));
        assert_eq!(scale_for(20.0, 0.0), 0.0);
    }

    #[test]
    fn each_word_is_measured_once() {
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = count.clone();
        let fitter = Fitter::new(Box::new(move |text, _| {
            seen.set(seen.get() + 1);
            (text.len() as f32 * 50.0, 120.0)
        }));
        for _ in 0..5 {
            fitter.fit_box("a b a b", &FACE, (100.0, 100.0), 20.0, 10.0);
        }
        assert_eq!(count.get(), 4);
    }
}
