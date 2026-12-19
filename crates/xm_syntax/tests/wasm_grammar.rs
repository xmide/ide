//! A grammar that is a tree-sitter WebAssembly file highlights as one compiled in does.
//! The file is the Rust grammar, built as `fixtures/rust-grammar/build.sh` says.

use std::sync::Arc;

use xm_syntax::{GrammarError, Language, LanguageRegistry, SyntaxTree, highlight};

const GRAMMAR: &[u8] = include_bytes!("fixtures/rust-grammar/rust.wasm");
const QUERY: &str = tree_sitter_rust::HIGHLIGHTS_QUERY;
const CODE: &str = r##"
/// A point.
pub struct Point { x: f32, y: f32 }

impl Point {
    pub fn length(&self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt() // not r"raw"
    }
}

fn main() {
    let text = r#"raw "text""#;
    println!("{text} {}", 0x2a);
}
"##;

fn from_file() -> Arc<Language> {
    Arc::new(Language::from_wasm("rust", "Rust", "rust", GRAMMAR, QUERY).unwrap())
}

#[test]
fn a_grammar_from_a_file_highlights_as_the_one_compiled_in() {
    let native = LanguageRegistry::with_builtin_languages();
    let native = native.for_name("rust").unwrap();
    let loaded = from_file();
    assert_eq!((loaded.id(), loaded.name()), ("rust", "Rust"));

    let expected = highlight(&native, CODE);
    assert!(expected.len() > 30, "{}", expected.len());
    assert_eq!(highlight(&loaded, CODE), expected);
    // The raw text, which the grammar's own scanner finds, is one piece.
    let raw = CODE.find("r#\"raw").unwrap();
    assert!(expected.iter().any(|span| span.range.start == raw));

    // Text that changes: the same after each edit, and as parsing again.
    let mut tree = SyntaxTree::new(loaded.clone(), CODE).unwrap();
    let mut text = CODE.to_owned();
    for (from, to) in [
        ("pub struct", "pub enum"),
        ("0x2a", "\"forty\""),
        ("fn main", "fn "),
    ] {
        text = text.replacen(from, to, 1);
        tree.update(&text);
        assert_eq!(tree.spans(), highlight(&native, &text), "{from}");
    }

    // Several texts at once, each with a parser of its own, also on other threads.
    let threads: Vec<_> = (0..4)
        .map(|index| {
            let (loaded, native) = (loaded.clone(), native.clone());
            std::thread::spawn(move || {
                let code = format!("fn f{index}() -> u8 {{ {index} }}\n{CODE}");
                assert_eq!(highlight(&loaded, &code), highlight(&native, &code));
            })
        })
        .collect();
    threads
        .into_iter()
        .for_each(|thread| thread.join().unwrap());
}

#[test]
fn what_is_not_a_grammar_is_refused_with_the_reason() {
    let refusal = |name: &str, grammar: &[u8], query: &str| match Language::from_wasm(
        "rust", "Rust", name, grammar, query,
    ) {
        Ok(_) => panic!("taken"),
        Err(error) => error,
    };
    // Not WebAssembly; WebAssembly that is no grammar; cut short.
    for bytes in [
        &b"not a grammar"[..],
        &b"\0asm\x01\0\0\0"[..],
        &GRAMMAR[..GRAMMAR.len() / 2],
    ] {
        let error = refusal("rust", bytes, QUERY);
        assert!(matches!(error, GrammarError::Grammar(_)), "{error}");
        assert!(
            error
                .to_string()
                .starts_with("the grammar cannot be used: "),
            "{error}"
        );
    }
    // A grammar that calls itself something else.
    let error = refusal("python", GRAMMAR, QUERY);
    assert!(matches!(error, GrammarError::Grammar(_)), "{error}");
    assert!(matches!(
        refusal("ru\0st", GRAMMAR, QUERY),
        GrammarError::Grammar(_)
    ));
    // A query for another grammar, and one that is not a query.
    for query in ["(no_such_node) @keyword", "(identifier"] {
        let error = refusal("rust", GRAMMAR, query);
        assert!(matches!(error, GrammarError::Query(_)), "{error}");
        assert!(
            error
                .to_string()
                .starts_with("the highlight query does not fit it: ")
        );
    }
    // No query at all is a language without colours.
    let plain = Language::from_wasm("rust", "Rust", "rust", GRAMMAR, "").unwrap();
    assert_eq!(highlight(&Arc::new(plain), CODE), []);
}
