//! The path of a folder where the user is asked about it. Somebody else may have named the
//! folder, so that its name reads as words of xmide, or takes the place of them: it is drawn
//! apart from them, in the font of code, in three lines at most, and what is not seen in it is.

use std::path::Path;

use gpui::{App, Context, Div, SharedString, Stateful, Window, WindowId, div, prelude::*, px};
use xm_editor::EditorOptions;
use xm_theme::OneLine;

use crate::recent_folder_label;

/// The lines of a path at most, and how wide each is, in letters.
const LINES: usize = 3;
const LINE_WIDTH: usize = 52;
/// How wide a path is at most in one line of a list, or in a sentence.
const NAME_WIDTH: usize = 80;

/// Whether `it` is not seen, or changes how the characters around it are. As the check of
/// manifests has it (`is_hidden` in `xm_plugin_api`), with the controls and an empty Braille
/// sign.
fn is_hidden(it: char) -> bool {
    it.is_control()
        || matches!(
            it,
            // Joiners, fillers and the soft hyphen.
            '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
            // Zero width, and those of Mongolian and Khmer.
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200d}'
            | '\u{2060}'..='\u{2065}' | '\u{feff}'
            // The direction of the text.
            | '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}'
            // The separators of lines and paragraphs, and those of notes in a text.
            | '\u{2028}'..='\u{2029}' | '\u{fff9}'..='\u{fffb}'
            // Variants of the character before, and tags.
            | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// `path` with a sign for each character that is not seen, and one for each space that is not
/// alone, or not the usual one.
fn seen(path: &str) -> String {
    let characters: Vec<char> = path.chars().collect();
    let is_space = |at: usize| characters.get(at).is_some_and(|it| it.is_whitespace());
    let seen = characters.iter().enumerate().map(|(at, &it)| {
        let is_alone = !is_space(at + 1) && !(at > 0 && is_space(at - 1));
        match it {
            it if is_hidden(it) => '\u{fffd}',
            ' ' if is_alone => ' ',
            it if it.is_whitespace() => '\u{2423}',
            it => it,
        }
    });
    seen.collect()
}

/// How wide `it` is in the font of code, at most: those of Chinese are two letters wide.
fn width(it: char) -> usize {
    if it.is_ascii() { 1 } else { 2 }
}

/// `text` in lines of [`LINE_WIDTH`] at most.
fn in_lines(text: &str) -> Vec<String> {
    let (mut lines, mut used) = (vec![String::new()], 0);
    for it in text.chars() {
        if used + width(it) > LINE_WIDTH {
            lines.push(String::new());
            used = 0;
        }
        used += width(it);
        lines.last_mut().expect("there is one").push(it);
    }
    lines
}

/// As much of `characters` as is `room` wide.
fn fitting(characters: impl Iterator<Item = char>, mut room: usize) -> Vec<char> {
    let fits = characters.take_while(|it| {
        let left = room.checked_sub(width(*it));
        room = left.unwrap_or(0);
        left.is_some()
    });
    fits.collect()
}

/// `text`, without its middle if it is wider than `most`: its end tells the most of a path.
fn shortened(text: &str, most: usize) -> String {
    if text.chars().map(width).sum::<usize>() <= most {
        return text.to_owned();
    }
    let start = fitting(text.chars(), most / 2 - 2);
    let end = fitting(text.chars().rev(), most / 2);
    let start = start.into_iter().chain(['\u{2026}']);
    start.chain(end.into_iter().rev()).collect()
}

/// What a list or a sentence calls the folder at `path`.
pub(crate) fn folder_name(path: &Path) -> String {
    shortened(&seen(&recent_folder_label(path)), NAME_WIDTH)
}

/// The path of a folder, as a question shows it.
pub(crate) struct ShownFolder {
    /// The three lines at most that are drawn, and all there are, beside the pointer.
    lines: Vec<SharedString>,
    whole: Vec<SharedString>,
}

impl ShownFolder {
    pub fn new(path: &Path) -> Self {
        let whole = in_lines(&seen(&path.display().to_string()));
        let mut lines = whole.clone();
        if whole.len() > LINES {
            // The last line is the end of the path, and full.
            let path = whole.concat();
            let end = fitting(path.chars().rev(), LINE_WIDTH);
            lines.truncate(LINES - 1);
            if let Some(last) = lines.last_mut() {
                while last.chars().map(width).sum::<usize>() + width('\u{2026}') > LINE_WIDTH {
                    last.pop();
                }
                last.push('\u{2026}');
            }
            lines.push(end.into_iter().rev().collect());
        }
        let shared = |lines: Vec<String>| lines.into_iter().map(Into::into).collect();
        Self {
            lines: shared(lines),
            whole: shared(whole),
        }
    }

    pub fn render(&self, window: WindowId, cx: &App) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let font = EditorOptions::of_window(window, None, cx).font_family;
        // A line may be cut where a character is wider than the two letters it counts for.
        let is_ascii = self.lines.iter().all(|line| line.is_ascii());
        let is_whole = self.lines == self.whole && is_ascii;
        let whole = Whole {
            lines: self.whole.clone(),
            font: font.clone(),
        };
        let block = div().id("question-folder");
        block
            .debug_selector(|| "question-folder".into())
            .flex_none()
            .overflow_hidden()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(xm_theme::CONTROL_RADIUS)
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.editor_background)
            .text_color(colors.text)
            .child(in_code(font).children(self.lines.iter().map(|it| div().one_line(it.clone()))))
            .when(!is_whole, |it| {
                it.tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
            })
    }

    #[cfg(test)]
    pub fn lines(&self) -> &[SharedString] {
        &self.lines
    }
}

fn in_code(font: SharedString) -> Div {
    div().flex().flex_col().font_family(font).text_xs()
}

/// All of a path, beside the pointer.
#[derive(Clone)]
struct Whole {
    lines: Vec<SharedString>,
    font: SharedString,
}

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let block = xm_theme::tooltip(cx).debug_selector(|| "question-folder-whole".into());
        let lines = self.lines.iter().map(|line| div().child(line.clone()));
        let lines = in_code(self.font.clone()).children(lines);
        block.child(lines.whitespace_nowrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_seen_in_a_path_is_shown() {
        for same in ["/work/my site", "/obra/año", "/仕事/サイト"] {
            assert_eq!(seen(same), same);
        }
        assert_eq!(seen("/a  b"), "/a\u{2423}\u{2423}b");
        assert_eq!(seen("/a\u{a0}b\u{3000}c"), "/a\u{2423}b\u{2423}c");
        for hidden in [
            "\n",
            "\t",
            "\u{202e}",
            "\u{200b}",
            "\u{2028}",
            "\u{e0041}",
            "\u{2800}",
        ] {
            assert_eq!(seen(&format!("/a{hidden}b")), "/a\u{fffd}b", "{hidden:?}");
        }
    }

    #[test]
    fn the_end_of_a_long_path_is_always_shown() {
        let shown = |path: &str| ShownFolder::new(Path::new(path));
        let wide = |line: &SharedString| line.chars().map(width).sum::<usize>() <= LINE_WIDTH;
        assert_eq!(shown("/work/site").lines(), ["/work/site"]);
        for part in ["/customer", "/仕事", "/It is safe. "] {
            let long = format!("/work{}/site", part.repeat(60));
            let shown = shown(&long);
            assert_eq!(shown.lines().len(), LINES);
            assert!(shown.lines().iter().all(wide));
            assert!(shown.lines()[0].starts_with("/work/"));
            assert!(shown.lines()[1].ends_with('\u{2026}'));
            assert!(shown.lines()[2].ends_with("/site"));
            assert_eq!(shown.whole.concat(), long);
            let name = folder_name(Path::new(&long));
            assert!(name.starts_with("/work/") && name.ends_with("/site"));
            assert!(
                name.chars().map(width).sum::<usize>() <= NAME_WIDTH,
                "{name}"
            );
        }
    }
}
