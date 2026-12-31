//! What is not seen of an emoji that has several characters, and is right there.

/// Says that the one before is drawn in colours, and joins two to one.
const IN_COLOURS: char = '\u{fe0f}';
const JOINER: char = '\u{200d}';
/// The frame of a key, as that of a digit.
const KEY: char = '\u{20e3}';

/// The characters of `text`, each with whether it is a part of an emoji that is not seen by itself,
/// and is where it belongs. Whoever goes through them takes such a one as it is, and looks at any
/// other as [`is_unseen`](crate::is_unseen) says.
pub(crate) fn with_emoji(text: &str) -> impl Iterator<Item = (char, bool)> {
    let mut letters = text.chars().peekable();
    // The one before, and before that the emoji that it is a part of.
    let (mut before, mut base) = (None, None);
    std::iter::from_fn(move || {
        let it = letters.next()?;
        let next = letters.peek().copied();
        let is_part = match (it, before) {
            (IN_COLOURS, Some('0'..='9' | '#' | '*')) => next == Some(KEY),
            (IN_COLOURS, Some(before)) => is_emoji(before),
            (JOINER, Some(_)) => {
                let both = base.zip(next);
                both.is_some_and(|(one, other)| are_joined(one, other))
            }
            _ => false,
        };
        let goes_on = is_part || matches!(it, '\u{1f3fb}'..='\u{1f3ff}');
        if !goes_on || it == JOINER {
            base = Some(it);
        }
        before = Some(it);
        Some((it, is_part))
    })
}

/// Whether `it` can be drawn as an emoji. Not those of ASCII, nor the letters that make a flag.
fn is_emoji(it: char) -> bool {
    let at = EMOJI.partition_point(|(_, end)| *end < it);
    EMOJI.get(at).is_some_and(|(start, _)| *start <= it)
}

/// Whether a sequence of Unicode has a joiner between these two, whatever the colour of their skin.
fn are_joined(one: char, other: char) -> bool {
    let is_so = |(ones, others): &(&str, &str)| ones.contains(one) && others.contains(other);
    JOINED.iter().any(is_so)
}

/// A person, and what they do, hold or have on their head.
const PERSON: &str = "\u{1f468}\u{1f469}\u{1f9d1}";

/// Each of the first with each of the second.
#[rustfmt::skip]
const JOINED: [(&str, &str); 26] = [
    (PERSON, "\u{2695}\u{2696}\u{2708}\u{1f33e}\u{1f373}\u{1f37c}\u{1f393}\u{1f3a4}\u{1f3a8}\u{1f3eb}\
              \u{1f3ed}\u{1f4bb}\u{1f4bc}\u{1f527}\u{1f52c}\u{1f680}\u{1f692}\u{1f9af}\u{1f9b0}\
              \u{1f9b1}\u{1f9b2}\u{1f9b3}\u{1f9bc}\u{1f9bd}"),
    ("\u{1f9d1}", "\u{1f384}\u{1fa70}\u{1f9d2}"),
    // Couples, families, and two that dance, wrestle or hold hands.
    (PERSON, PERSON),
    (PERSON, "\u{2764}\u{1f91d}\u{1f430}\u{1faef}"),
    ("\u{2764}\u{1f48b}\u{1f91d}\u{1f430}\u{1faef}", PERSON),
    ("\u{2764}", "\u{1f48b}\u{1f525}\u{1fa79}"),
    ("\u{1f468}\u{1f469}\u{1f466}\u{1f467}", "\u{1f466}"),
    ("\u{1f468}\u{1f469}\u{1f467}", "\u{1f467}"),
    ("\u{1f9d2}", "\u{1f9d2}"),
    ("\u{1faf1}", "\u{1faf2}"),
    // A woman or a man, and those that go to the right.
    ("\u{26f9}\u{1f3c3}\u{1f3c4}\u{1f3ca}\u{1f3cb}\u{1f3cc}\u{1f46e}\u{1f46f}\u{1f470}\u{1f471}\
      \u{1f473}\u{1f477}\u{1f481}\u{1f482}\u{1f486}\u{1f487}\u{1f575}\u{1f645}\u{1f646}\u{1f647}\
      \u{1f64b}\u{1f64d}\u{1f64e}\u{1f6a3}\u{1f6b4}\u{1f6b5}\u{1f6b6}\u{1f926}\u{1f935}\u{1f937}\
      \u{1f938}\u{1f939}\u{1f93c}\u{1f93d}\u{1f93e}\u{1f9b8}\u{1f9b9}\u{1f9cd}\u{1f9ce}\u{1f9cf}\
      \u{1f9d4}\u{1f9d6}\u{1f9d7}\u{1f9d8}\u{1f9d9}\u{1f9da}\u{1f9db}\u{1f9dc}\u{1f9dd}\u{1f9de}\
      \u{1f9df}", "\u{2640}\u{2642}"),
    ("\u{1f3c3}\u{1f6b6}\u{1f9ce}\u{1f9af}\u{1f9bc}\u{1f9bd}\u{2640}\u{2642}", "\u{27a1}"),
    // Flags, animals, faces and things.
    ("\u{1f3f3}", "\u{1f308}\u{26a7}"),
    ("\u{1f3f4}", "\u{2620}"),
    ("\u{1f408}\u{1f426}", "\u{2b1b}"),
    ("\u{1f426}", "\u{1f525}"),
    ("\u{1f415}", "\u{1f9ba}"),
    ("\u{1f43b}", "\u{2744}"),
    ("\u{1f441}", "\u{1f5e8}"),
    ("\u{1f62e}", "\u{1f4a8}"),
    ("\u{1f635}", "\u{1f4ab}"),
    ("\u{26d3}", "\u{1f4a5}"),
    ("\u{1f636}", "\u{1f32b}"),
    ("\u{1f642}", "\u{2194}\u{2195}"),
    ("\u{1f34b}", "\u{1f7e9}"),
    ("\u{1f344}", "\u{1f7eb}"),
];

/// The first and the last of each range that has the property `Emoji`.
#[rustfmt::skip]
const EMOJI: [(char, char); 146] = [
    ('\u{a9}', '\u{a9}'), ('\u{ae}', '\u{ae}'), ('\u{203c}', '\u{203c}'), ('\u{2049}', '\u{2049}'),
    ('\u{2122}', '\u{2122}'), ('\u{2139}', '\u{2139}'), ('\u{2194}', '\u{2199}'),
    ('\u{21a9}', '\u{21aa}'), ('\u{231a}', '\u{231b}'), ('\u{2328}', '\u{2328}'),
    ('\u{23cf}', '\u{23cf}'), ('\u{23e9}', '\u{23f3}'), ('\u{23f8}', '\u{23fa}'),
    ('\u{24c2}', '\u{24c2}'), ('\u{25aa}', '\u{25ab}'), ('\u{25b6}', '\u{25b6}'),
    ('\u{25c0}', '\u{25c0}'), ('\u{25fb}', '\u{25fe}'), ('\u{2600}', '\u{2604}'),
    ('\u{260e}', '\u{260e}'), ('\u{2611}', '\u{2611}'), ('\u{2614}', '\u{2615}'),
    ('\u{2618}', '\u{2618}'), ('\u{261d}', '\u{261d}'), ('\u{2620}', '\u{2620}'),
    ('\u{2622}', '\u{2623}'), ('\u{2626}', '\u{2626}'), ('\u{262a}', '\u{262a}'),
    ('\u{262e}', '\u{262f}'), ('\u{2638}', '\u{263a}'), ('\u{2640}', '\u{2640}'),
    ('\u{2642}', '\u{2642}'), ('\u{2648}', '\u{2653}'), ('\u{265f}', '\u{2660}'),
    ('\u{2663}', '\u{2663}'), ('\u{2665}', '\u{2666}'), ('\u{2668}', '\u{2668}'),
    ('\u{267b}', '\u{267b}'), ('\u{267e}', '\u{267f}'), ('\u{2692}', '\u{2697}'),
    ('\u{2699}', '\u{2699}'), ('\u{269b}', '\u{269c}'), ('\u{26a0}', '\u{26a1}'),
    ('\u{26a7}', '\u{26a7}'), ('\u{26aa}', '\u{26ab}'), ('\u{26b0}', '\u{26b1}'),
    ('\u{26bd}', '\u{26be}'), ('\u{26c4}', '\u{26c5}'), ('\u{26c8}', '\u{26c8}'),
    ('\u{26ce}', '\u{26cf}'), ('\u{26d1}', '\u{26d1}'), ('\u{26d3}', '\u{26d4}'),
    ('\u{26e9}', '\u{26ea}'), ('\u{26f0}', '\u{26f5}'), ('\u{26f7}', '\u{26fa}'),
    ('\u{26fd}', '\u{26fd}'), ('\u{2702}', '\u{2702}'), ('\u{2705}', '\u{2705}'),
    ('\u{2708}', '\u{270d}'), ('\u{270f}', '\u{270f}'), ('\u{2712}', '\u{2712}'),
    ('\u{2714}', '\u{2714}'), ('\u{2716}', '\u{2716}'), ('\u{271d}', '\u{271d}'),
    ('\u{2721}', '\u{2721}'), ('\u{2728}', '\u{2728}'), ('\u{2733}', '\u{2734}'),
    ('\u{2744}', '\u{2744}'), ('\u{2747}', '\u{2747}'), ('\u{274c}', '\u{274c}'),
    ('\u{274e}', '\u{274e}'), ('\u{2753}', '\u{2755}'), ('\u{2757}', '\u{2757}'),
    ('\u{2763}', '\u{2764}'), ('\u{2795}', '\u{2797}'), ('\u{27a1}', '\u{27a1}'),
    ('\u{27b0}', '\u{27b0}'), ('\u{27bf}', '\u{27bf}'), ('\u{2934}', '\u{2935}'),
    ('\u{2b05}', '\u{2b07}'), ('\u{2b1b}', '\u{2b1c}'), ('\u{2b50}', '\u{2b50}'),
    ('\u{2b55}', '\u{2b55}'), ('\u{3030}', '\u{3030}'), ('\u{303d}', '\u{303d}'),
    ('\u{3297}', '\u{3297}'), ('\u{3299}', '\u{3299}'), ('\u{1f004}', '\u{1f004}'),
    ('\u{1f0cf}', '\u{1f0cf}'), ('\u{1f170}', '\u{1f171}'), ('\u{1f17e}', '\u{1f17f}'),
    ('\u{1f18e}', '\u{1f18e}'), ('\u{1f191}', '\u{1f19a}'), ('\u{1f201}', '\u{1f202}'),
    ('\u{1f21a}', '\u{1f21a}'), ('\u{1f22f}', '\u{1f22f}'), ('\u{1f232}', '\u{1f23a}'),
    ('\u{1f250}', '\u{1f251}'), ('\u{1f300}', '\u{1f321}'), ('\u{1f324}', '\u{1f393}'),
    ('\u{1f396}', '\u{1f397}'), ('\u{1f399}', '\u{1f39b}'), ('\u{1f39e}', '\u{1f3f0}'),
    ('\u{1f3f3}', '\u{1f3f5}'), ('\u{1f3f7}', '\u{1f4fd}'), ('\u{1f4ff}', '\u{1f53d}'),
    ('\u{1f549}', '\u{1f54e}'), ('\u{1f550}', '\u{1f567}'), ('\u{1f56f}', '\u{1f570}'),
    ('\u{1f573}', '\u{1f57a}'), ('\u{1f587}', '\u{1f587}'), ('\u{1f58a}', '\u{1f58d}'),
    ('\u{1f590}', '\u{1f590}'), ('\u{1f595}', '\u{1f596}'), ('\u{1f5a4}', '\u{1f5a5}'),
    ('\u{1f5a8}', '\u{1f5a8}'), ('\u{1f5b1}', '\u{1f5b2}'), ('\u{1f5bc}', '\u{1f5bc}'),
    ('\u{1f5c2}', '\u{1f5c4}'), ('\u{1f5d1}', '\u{1f5d3}'), ('\u{1f5dc}', '\u{1f5de}'),
    ('\u{1f5e1}', '\u{1f5e1}'), ('\u{1f5e3}', '\u{1f5e3}'), ('\u{1f5e8}', '\u{1f5e8}'),
    ('\u{1f5ef}', '\u{1f5ef}'), ('\u{1f5f3}', '\u{1f5f3}'), ('\u{1f5fa}', '\u{1f64f}'),
    ('\u{1f680}', '\u{1f6c5}'), ('\u{1f6cb}', '\u{1f6d2}'), ('\u{1f6d5}', '\u{1f6d9}'),
    ('\u{1f6dc}', '\u{1f6e5}'), ('\u{1f6e9}', '\u{1f6e9}'), ('\u{1f6eb}', '\u{1f6ec}'),
    ('\u{1f6f0}', '\u{1f6f0}'), ('\u{1f6f3}', '\u{1f6fc}'), ('\u{1f7e0}', '\u{1f7eb}'),
    ('\u{1f7f0}', '\u{1f7f0}'), ('\u{1f90c}', '\u{1f93a}'), ('\u{1f93c}', '\u{1f945}'),
    ('\u{1f947}', '\u{1f9ff}'), ('\u{1fa70}', '\u{1fa7c}'), ('\u{1fa80}', '\u{1fac6}'),
    ('\u{1fac8}', '\u{1fac8}'), ('\u{1facc}', '\u{1fadd}'), ('\u{1fadf}', '\u{1faeb}'),
    ('\u{1faef}', '\u{1fafa}'),
];

#[cfg(test)]
mod tests {
    use icu_properties::CodePointSetData;
    use icu_properties::props::Emoji;

    use super::*;

    /// `text` as whoever draws it does, with a sign for what is not a part.
    fn drawn(text: &str) -> String {
        let all = with_emoji(text).map(|(it, is_part)| match crate::is_unseen(it) && !is_part {
            true => '!',
            false => it,
        });
        all.collect()
    }

    #[test]
    fn the_emoji_are_those_of_unicode() {
        let all = CodePointSetData::new::<Emoji>();
        for it in '\u{80}'..=char::MAX {
            let is_one = all.contains(it) && !matches!(it, '\u{1f1e6}'..='\u{1f1ff}');
            assert_eq!(is_emoji(it), is_one, "U+{:04X}", u32::from(it));
        }
        let joined = JOINED.iter().flat_map(|(ones, others)| [ones, others]);
        assert!(joined.flat_map(|it| it.chars()).all(is_emoji));
    }

    #[test]
    fn common_emoji_have_nothing_hidden() {
        for text in [
            "I \u{2764}\u{fe0f} it",
            "\u{26a0}\u{fe0f}\u{2b50}\u{fe0f}\u{26a1}\u{fe0f}\u{2705}",
            "1\u{fe0f}\u{20e3}#\u{fe0f}\u{20e3}",
            "\u{1f1ea}\u{1f1f8}\u{1f44d}\u{1f3fd}",
            // A family, couples, somebody at work, and the same with the colour of their skin.
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
            "\u{1f9d1}\u{200d}\u{1f9d1}\u{200d}\u{1f9d2}\u{200d}\u{1f9d2}",
            "\u{1f469}\u{200d}\u{2764}\u{fe0f}\u{200d}\u{1f48b}\u{200d}\u{1f468}",
            "\u{1f9d1}\u{1f3fb}\u{200d}\u{1f91d}\u{200d}\u{1f9d1}\u{1f3ff}",
            "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}\u{1f469}\u{200d}\u{2695}\u{fe0f}",
            "\u{1f575}\u{fe0f}\u{200d}\u{2640}\u{fe0f}",
            "\u{1f6b6}\u{1f3fd}\u{200d}\u{2642}\u{fe0f}\u{200d}\u{27a1}\u{fe0f}",
            "\u{1f468}\u{200d}\u{1f9af}\u{200d}\u{27a1}\u{fe0f}",
            "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}\u{2764}\u{fe0f}\u{200d}\u{1f525}",
        ] {
            assert_eq!(drawn(text), text);
        }
    }

    #[test]
    fn the_same_signs_are_told_in_any_other_place() {
        for (text, told) in [
            // Between letters, at an end, and in a word of Persian.
            ("a\u{200d}b\u{fe0f}", "a!b!"),
            ("\u{200d}\u{fe0f}", "!!"),
            ("\u{645}\u{6cc}\u{200c}\u{62e}", "\u{645}\u{6cc}!\u{62e}"),
            // With an emoji on one side only, or two that no sequence has.
            ("\u{1f468}\u{200d}", "\u{1f468}!"),
            ("\u{1f468}\u{200d}a", "\u{1f468}!a"),
            ("a\u{200d}\u{1f468}", "a!\u{1f468}"),
            ("\u{1f600}\u{200d}\u{1f600}", "\u{1f600}!\u{1f600}"),
            ("\u{1f308}\u{200d}\u{1f3f3}", "\u{1f308}!\u{1f3f3}"),
            // Twice, and with something between.
            ("\u{2764}\u{fe0f}\u{fe0f}", "\u{2764}\u{fe0f}!"),
            ("\u{1f468}\u{200d}\u{200d}\u{1f469}", "\u{1f468}!!\u{1f469}"),
            ("\u{1f468}\u{200b}\u{200d}\u{1f469}", "\u{1f468}!!\u{1f469}"),
            // A digit that is no key, a variant that is not in colours, and the tags of a flag.
            ("1\u{fe0f}2", "1!2"),
            ("\u{2764}\u{fe0e}", "\u{2764}!"),
            ("\u{1f3f4}\u{e0067}\u{e007f}", "\u{1f3f4}!!"),
        ] {
            assert_eq!(drawn(text), told);
        }
    }
}
