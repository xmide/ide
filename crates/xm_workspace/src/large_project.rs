//! How long a large folder takes, to be run by hand: nothing here is checked.
//!
//! ```text
//! XMIDE_MEASURE=/absolute/path/to/folder cargo test --release -p xm_workspace \
//!     large_project -- --ignored --nocapture
//! ```
//!
//! The times are the best of some, so with what the disk has already given in memory.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use xm_project::{
    FileIndex, FileNames, ProjectKind, SearchQuery, SearchScope, TextSearch, find_roots,
};

use crate::go_to_file::best_files;

/// The memory this process has, in MB.
fn memory() -> u64 {
    let id = std::process::id().to_string();
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &id])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim().parse::<u64>().unwrap_or_default() / 1024
}

/// What `work` gives, once told how long it took: the best of some times.
fn timed<R>(what: &str, times: usize, mut work: impl FnMut() -> R) -> R {
    let mut best = Duration::MAX;
    let mut result = None;
    for _ in 0..times {
        let start = Instant::now();
        result = Some(work());
        best = best.min(start.elapsed());
    }
    let best = best.as_secs_f64() * 1000.0;
    println!("{what}: {best:.1} ms, the best of {times}");
    result.unwrap()
}

#[test]
#[ignore = "it measures the folder that XMIDE_MEASURE names, and says nothing in a debug build"]
fn a_large_folder_is_measured() {
    let folder = PathBuf::from(std::env::var_os("XMIDE_MEASURE").expect("XMIDE_MEASURE"));
    assert!(folder.is_dir(), "{} is not a folder", folder.display());
    println!("memory before: {} MB", memory());
    let list = || {
        let index = FileIndex::new(&folder, false);
        while index.version() == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        index
    };
    let index = timed("list every file, the first time", 1, list);
    println!("memory with the list: {} MB", memory());
    let (files, entries) = (index.files(), index.entries());
    println!("{} files, {} entries", files.len(), entries.len());
    drop(timed("list every file, again", 3, list));

    let kind = ProjectKind {
        owner: "a".into(),
        id: "b".into(),
        marks: Arc::new(|name| name == "Cargo.lock"),
        outer_marks: Some(Arc::new(|name| name == "Cargo.toml")),
    };
    let roots = timed("find the projects", 5, || {
        find_roots(std::slice::from_ref(&kind), &entries)
    });
    println!("{} projects", roots.len());

    let names = FileNames::default();
    for query in ["", "m", "main", "srclib", "windowsmodrs", "zzqqzz"] {
        let what = format!("Go to File \"{query}\"");
        timed(&what, 5, || best_files(query, &files, &[], &names, 100));
    }

    let search = |text: &str, regex: bool| SearchQuery {
        text: text.into(),
        regex,
        match_case: false,
        whole_word: false,
    };
    for (query, most) in [
        (search("a text that nobody wrote", false), usize::MAX),
        (search("deprecated", false), usize::MAX),
        (search(r"fn \w+_unchecked\(", true), usize::MAX),
        (search("self", false), usize::MAX),
        (search("self", false), 100),
    ] {
        let until = match most {
            usize::MAX => "all".to_owned(),
            most => format!("the first {most} files"),
        };
        let what = format!("Find in Files \"{}\", {until}", query.text);
        let mut first = Duration::MAX;
        // As the panel does, all is kept.
        let found = timed(&what, 2, || {
            let start = Instant::now();
            let scope = SearchScope::default();
            let search = TextSearch::start(&folder, &query, &scope, HashMap::new()).unwrap();
            let mut found = Vec::new();
            for file in search.take(most) {
                if found.is_empty() {
                    first = first.min(start.elapsed());
                }
                found.push(file);
            }
            found
        });
        let lines: usize = found.iter().map(|file| file.lines.len()).sum();
        print!("  {} files, {lines} lines, {} MB", found.len(), memory());
        match found.is_empty() {
            true => println!(),
            false => println!(", the first after {:.1} ms", first.as_secs_f64() * 1000.0),
        }
    }
}
