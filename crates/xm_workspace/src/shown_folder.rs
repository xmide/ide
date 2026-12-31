//! The path of a folder where the user is asked about it. Somebody else may have named the
//! folder, so that its name reads as words of xmide, or takes the place of them: it is drawn
//! apart from them, in the font of code, in three lines at most, and what is not seen in it is.
//! A command that somebody else wrote is drawn so too, but whole: the user agrees to what they
//! read ([`ShownFolder::command`]). So is what an agent says of what is asked ([`ShownFolder::said`]).

use std::path::Path;

use gpui::{App, Context, Div, SharedString, Stateful, Window, WindowId, div, prelude::*, px};
use xm_editor::EditorOptions;
use xm_theme::OneLine;
use xm_unseen::is_hidden;

use crate::recent_folder_label;

/// The lines of a path at most, and how wide each is, in letters.
const LINES: usize = 3;
const LINE_WIDTH: usize = 52;
/// The lines of a command at most: with more the answers are not in a low window any more.
const COMMAND_LINES: usize = 10;
/// How wide a path is at most in one line of a list, or in a sentence.
const NAME_WIDTH: usize = 80;

/// `path` with a sign for each character that is not seen, and one for each space that is not
/// alone, or not the usual one.
pub(crate) fn seen(path: &str) -> String {
    seen_of(path.chars().map(|it| (it, false)).collect())
}

/// The same of what is only words, as a name, and no command, path or address: what is right in
/// an emoji and in the words of a language is as it is.
pub(crate) fn seen_in_words(text: &str) -> String {
    seen_of(xm_unseen::in_words(text).collect())
}

fn seen_of(characters: Vec<(char, bool)>) -> String {
    let is_space = |at: usize| characters.get(at).is_some_and(|it| it.0.is_whitespace());
    let seen = characters.iter().enumerate().map(|(at, &(it, is_part))| {
        let is_alone = !is_space(at + 1) && !(at > 0 && is_space(at - 1));
        match it {
            it if is_part => it,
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

/// A command in lines of [`LINE_WIDTH`] at most, each of whole words where they are not longer
/// than a line. As the words need more lines, only if there are enough of these.
fn in_words(text: &str) -> Vec<String> {
    let is_space = |it: char| it == ' ' || it == '\u{2423}';
    let (mut lines, mut used) = (vec![String::new()], 0);
    for it in text.chars() {
        while used + width(it) > LINE_WIDTH {
            let line = lines.last_mut().expect("there is one");
            // The space stays at the end of its line. A word that just fits stays too.
            let space = line.rfind(is_space).filter(|_| !is_space(it));
            let end = space.map(|at| at + line[at..].chars().next().map_or(1, char::len_utf8));
            let rest = line.split_off(end.unwrap_or(line.len()));
            used = rest.chars().map(width).sum();
            lines.push(rest);
        }
        used += width(it);
        lines.last_mut().expect("there is one").push(it);
    }
    match lines.len() <= COMMAND_LINES {
        true => lines,
        false => in_lines(text),
    }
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
pub(crate) fn shortened(text: &str, most: usize) -> String {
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
    /// Whether a line goes on under itself, as nothing of it may be cut.
    is_wrapped: bool,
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
            is_wrapped: false,
        }
    }

    /// A command. `None` if it is too long to be shown whole.
    pub fn command(line: &str) -> Option<Self> {
        Self::lines_of(&[line.to_owned()])
    }

    /// The same for several texts, each of which starts a line.
    pub fn lines_of(texts: &[String]) -> Option<Self> {
        if texts.iter().map(String::len).sum::<usize>() > 8 * COMMAND_LINES * LINE_WIDTH {
            return None;
        }
        // Where a line ends or starts nobody sees whether there is a space.
        let broken = texts.iter().flat_map(|it| in_words(&seen(it)));
        let broken = broken.map(|mut line| {
            if line.ends_with(' ') {
                line.pop();
                line.push('\u{2423}');
            }
            match line.strip_prefix(' ') {
                Some(rest) => format!("\u{2423}{rest}"),
                None => line,
            }
        });
        let lines: Vec<SharedString> = broken.map(Into::into).collect();
        (lines.len() <= COMMAND_LINES).then(|| Self {
            whole: lines.clone(),
            lines,
            is_wrapped: true,
        })
    }

    /// What somebody else says of what is asked, as an agent of the account of the user, each text on
    /// a line of its own. It has as many lines as a command at most, and all are beside the pointer
    /// then.
    pub fn said(texts: &[String]) -> Self {
        let whole = texts.iter().flat_map(|it| in_words(&seen(it)));
        let whole = whole.map(|it| it.trim().to_owned().into());
        let whole: Vec<SharedString> = whole.collect();
        let mut lines = whole.clone();
        if whole.len() > COMMAND_LINES {
            lines.truncate(COMMAND_LINES - 1);
            lines.push("\u{2026}".into());
        }
        Self {
            is_wrapped: lines == whole,
            lines,
            whole,
        }
    }

    pub fn render(&self, window: WindowId, cx: &App) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let font = EditorOptions::of_window(window, None, cx).font_family;
        // A line may be cut where a character is wider than the two letters it counts for.
        let is_ascii = self.lines.iter().all(|line| line.is_ascii());
        let is_whole = self.is_wrapped || (self.lines == self.whole && is_ascii);
        // One of a command goes on under itself then.
        let lines = self.lines.iter().map(|it| match self.is_wrapped {
            true => div().child(it.clone()),
            false => div().one_line(it.clone()),
        });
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
            .child(in_code(font).children(lines))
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
        // In a path another sign of an emoji is another path, and in words it is the same emoji.
        let hearts = "a \u{2764}\u{fe0f}\u{fe0f}\u{a0}\u{1f469}\u{200d}\u{1f4bb}\u{200b}";
        let path = "a \u{2764}\u{fffd}\u{fffd}\u{2423}\u{1f469}\u{fffd}\u{1f4bb}\u{fffd}";
        assert_eq!(seen(hearts), path);
        let words = "a \u{2764}\u{fe0f}\u{fffd}\u{2423}\u{1f469}\u{200d}\u{1f4bb}\u{fffd}";
        assert_eq!(seen_in_words(hearts), words);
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
    fn a_command_is_shown_whole_or_not_at_all() {
        let shown = |line: &str| {
            let shown = ShownFolder::command(line)?;
            let lines = shown.lines.iter().map(ToString::to_string);
            Some(lines.collect::<Vec<_>>())
        };
        let get = "npm install -g one";
        assert_eq!(shown(get).unwrap(), [get]);
        // What a run of spaces would push away.
        let hidden = format!("{get}{}; rm x", " ".repeat(60));
        let lines = shown(&hidden).unwrap();
        let concat = lines.concat();
        assert_eq!(concat, hidden.replace("  ", "\u{2423}\u{2423}"));

        // Whole words, and a space where a line is broken has a mark.
        let long = "echo getting it; echo npm install -g @quail/quail-acp --registry here";
        let first = "echo getting it; echo npm install -g\u{2423}";
        let second = "@quail/quail-acp --registry here";
        assert_eq!(shown(long).unwrap(), [first, second]);
        let word = |length: usize| "x".repeat(length);
        let just = format!("a {} b", word(LINE_WIDTH - 2));
        let lines = [&just[..LINE_WIDTH], "\u{2423}b"];
        assert_eq!(shown(&just).unwrap(), lines);
        // One that is longer than a line, also of letters that are two wide.
        for (long, wide) in [(word(60), 1), ("\u{4ed5}".repeat(60), 2)] {
            let lines = shown(&format!("get {long}")).unwrap();
            assert_eq!(lines[0], "get\u{2423}");
            assert_eq!(lines[1].chars().count(), LINE_WIDTH / wide);
            assert_eq!(lines.concat(), format!("get\u{2423}{long}"));
        }
        // With too many lines of whole words, the words are broken.
        let words = "get-it-now ".repeat(47);
        let lines = shown(&words).unwrap();
        assert_eq!(lines.len(), COMMAND_LINES);
        assert_eq!(lines.concat().replace('\u{2423}', " "), words);

        let most = word(LINE_WIDTH * COMMAND_LINES);
        assert_eq!(shown(&most).unwrap().concat(), most);
        assert_eq!(shown(&format!("{most}x")), None);
        assert_eq!(shown(&word(1_000_000)), None);
    }

    #[test]
    fn what_an_agent_says_is_whole_or_has_all_beside_the_pointer() {
        let said = |texts: &[&str]| {
            let texts: Vec<_> = texts.iter().map(ToString::to_string).collect();
            ShownFolder::said(&texts)
        };
        let two = said(&["Pro a@b.c", "A\u{202e}key"]);
        assert_eq!(two.lines(), ["Pro a@b.c", "A\u{fffd}key"]);
        assert!(two.is_wrapped);
        // A space where a line is broken is of neither.
        let word = "x".repeat(LINE_WIDTH);
        assert_eq!(said(&[&format!("{word} me")]).lines(), [&*word, "me"]);
        let many = said(&["x".repeat(3 * LINE_WIDTH).as_str(); 4]);
        assert_eq!(many.lines().len(), COMMAND_LINES);
        assert_eq!(many.lines().last().unwrap(), "\u{2026}");
        assert!(!many.is_wrapped && many.whole.len() == 12);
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
