use std::fs;

use super::*;
use crate::kept_files::LARGEST;

/// A folder of the test, taken away at its end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> (Self, KeptProviders) {
        let name = format!("xm-providers-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let kept = KeptProviders::new(&folder);
        (Self(folder), kept)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn provider(name: &str, key: Option<KeySent>, ways: &[(ApiKind, &str)]) -> ModelProvider {
    let ways = ways.iter().map(|(kind, url)| (*kind, (*url).to_owned()));
    ModelProvider {
        name: name.into(),
        key,
        half_saved: false,
        key_saved: None,
        model: None,
        ways: ways.collect(),
    }
}

fn work() -> ModelProvider {
    let way = (ApiKind::Anthropic, "https://api.anthropic.com");
    provider("Work", Some(KeySent::XApiKey), &[way])
}

fn gateway() -> ModelProvider {
    let ways = [
        (ApiKind::OpenaiChat, "https://a.example/v1"),
        (ApiKind::OpenaiResponses, "https://a.example:8443/v1/"),
        (ApiKind::Anthropic, "https://a.example/anthropic"),
    ];
    provider("Caf\u{e9} \"1\"", Some(KeySent::Bearer), &ways)
}

#[test]
fn each_is_a_file_that_keeps_its_id_and_says_how_its_key_is_sent() {
    let (_temp, kept) = Temp::new("kept");
    assert_eq!(kept.all(), []);
    let local = provider(
        "Mine",
        None,
        &[(ApiKind::Anthropic, "http://localhost:11434")],
    );
    let ids: Vec<_> = [work(), gateway(), local.clone()]
        .iter()
        .map(|it| kept.add(it).unwrap())
        .collect();
    let all = |first: ModelProvider| {
        let all = [first, gateway(), local.clone()].map(Ok);
        ids.iter().cloned().zip(all).collect::<Vec<_>>()
    };
    assert_eq!(kept.all(), all(work()));
    let text = |id: &String| fs::read_to_string(kept.file(id)).unwrap();
    assert_eq!(
        text(&ids[0]),
        "name = \"Work\"\nkey = \"x-api-key\"\n\n[ways]\nanthropic = \"https://api.anthropic.com\"\n"
    );
    assert_eq!(
        text(&ids[1]),
        "name = 'Caf\u{e9} \"1\"'\nkey = \"bearer\"\n\n[ways]\n\
         anthropic = \"https://a.example/anthropic\"\n\
         openai-responses = \"https://a.example:8443/v1/\"\n\
         openai-chat = \"https://a.example/v1\"\n"
    );
    assert_eq!(
        text(&ids[2]),
        "name = \"Mine\"\n\n[ways]\nanthropic = \"http://localhost:11434\"\n"
    );

    let mut renamed = work();
    renamed.name = "WORK".into();
    kept.write(&ids[0], &work(), &renamed).unwrap();
    assert_eq!(kept.all(), all(renamed.clone()));
    assert_eq!(kept.read(&ids[0]), Ok(renamed.clone()));

    // Of two with one name nobody could say which is paid.
    for name in ["Work", "caf\u{c9} \"1\""] {
        let mut other = work();
        other.name = name.into();
        assert!(kept.add(&other).unwrap_err().contains("another one"));
    }
    let mut same = local.clone();
    same.name = "work".into();
    let why = kept.write(&ids[2], &local, &same).unwrap_err();
    assert!(why.contains("called WORK"), "{why}");
    assert_eq!(kept.all(), all(renamed.clone()));

    for _ in 0..2 {
        kept.remove(&ids[0], &Ok(renamed.clone())).unwrap();
    }
    assert_eq!(kept.all(), all(renamed)[1..]);
}

#[test]
fn an_address_that_has_a_secret_or_would_show_the_key_is_refused() {
    let of = |url: &str, key| provider("One", key, &[(ApiKind::OpenaiChat, url)]).check();
    let key = Some(KeySent::Bearer);
    for (url, why) in [
        ("https://me:hush@a.example", "a user or a password"),
        ("https://hush@a.example", "a user or a password"),
        ("https://a.example?key=hush", "a ? or a #"),
        ("https://a.example/v1?", "a ? or a #"),
        ("https://a.example/#hush", "a ? or a #"),
        (r"http://localhost\@hush.example", "a \\ in it"),
        ("hush.example", "starts with https://"),
        ("ftp://hush.example", "starts with https://"),
        (" https://hush.example", "starts with https://"),
        ("https://hush.ex\nample", "starts with https://"),
        ("", "starts with https://"),
        ("https://\u{430}.hush.example", "taken for others"),
        ("https://hu\u{ad}sh.example", "taken for others"),
        ("https://hush.example/v\u{200b}1", "taken for others"),
        ("https://hush%2eexample", "taken for others"),
        ("https:/hush.example", "taken for others"),
        ("https:///hush.example", "taken for others"),
        ("http://0x7f.1/hush", "taken for others"),
        ("http://2130706433/hush", "taken for others"),
        ("https://a.example/SK-hush/v1", "a key in it"),
    ] {
        for key in [key, None] {
            let told = of(url, key).unwrap_err();
            assert!(told.contains(why) && !told.contains("hush"), "{told}");
        }
    }
    // What is on no network, or has nothing to hide.
    for (url, is_right) in [
        ("https://a.example", true),
        ("HTTPS://A.example/ask-me/v1", true),
        ("https://xn--80ak6aa92e.example", true),
        ("http://localhost:4000/v1", true),
        ("http://127.0.0.1", true),
        ("http://[::1]:1/", true),
        ("http://a.example", false),
        ("http://192.168.1.2:11434", false),
        ("http://localhost.a.example", false),
        ("http://0.0.0.0", false),
    ] {
        assert_eq!(of(url, key).is_ok(), is_right, "{url}");
        assert_eq!(of(url, None), Ok(()), "{url}");
    }
    // Each of its ways counts.
    let mut two = gateway();
    let bad = "http://a.example/v1".to_owned();
    two.ways.insert(ApiKind::OpenaiResponses, bad);
    assert!(two.check().unwrap_err().contains("a key is only sent"));
}

#[test]
fn one_without_a_name_or_an_address_is_refused() {
    let named = |name: &str| {
        let mut one = work();
        one.name = name.into();
        one.check()
    };
    for name in ["", " ", " a", "a ", "a\nb", "a\u{7}", &"a".repeat(41)] {
        assert!(named(name).unwrap_err().contains("name"), "{name:?}");
    }
    assert_eq!(named(&"\u{e9}".repeat(40)), Ok(()));
    let nowhere = provider("One", None, &[]);
    assert_eq!(nowhere.check(), Err("it has no address".into()));
    let (_temp, kept) = Temp::new("refused");
    assert!(kept.add(&nowhere).is_err());
    assert_eq!(kept.all(), []);
}

#[test]
fn a_file_that_is_wrong_says_where_and_no_value_and_is_not_written_over() {
    let (_temp, kept) = Temp::new("wrong");
    let id = kept.add(&work()).unwrap();
    let other = kept.add(&gateway()).unwrap();
    let file = kept.file(&id);
    let text = fs::read_to_string(&file).unwrap();
    for (wrong, why) in [
        (text.replace("x-api-key", "hush-1"), "line 2 is not right"),
        (text.replace("key =", "api_key ="), "line 2: unknown field"),
        (
            text.replace(
                "anthropic = \"https://api.anthropic.com\"",
                "hush-1 = \"hush-2\"",
            ),
            "is not right",
        ),
        (text.replace("//api", "//hush@api"), "a user or a password"),
        (text.replace("https", "http"), "a key is only sent"),
        (
            text.replace("name = \"Work\"\n", ""),
            "missing field `name`",
        ),
        (text.clone() + "anthropic = \"hush\"\n", "is not right"),
        (text.clone() + &"#".repeat(LARGEST), "too large"),
        ("name = \"hush\nkey".into(), "is not right"),
    ] {
        assert_ne!(wrong, text);
        fs::write(&file, &wrong).unwrap();
        let told = kept.read(&id).unwrap_err();
        assert!(told.contains(why) && !told.contains("hush"), "{told}");
        assert!(told.contains(&file.display().to_string()), "{told}");
        // It hides no other, and stays as it is.
        let all = [Err(told), Ok(gateway())];
        let all: Vec<_> = [id.clone(), other.clone()].into_iter().zip(all).collect();
        assert_eq!(kept.all(), all);
        assert!(kept.write(&id, &work(), &work()).is_err());
        assert!(kept.remove(&id, &Ok(work())).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), wrong);
    }
    // One that the user sees to be wrong can be taken away.
    let why = kept.all().remove(0).1;
    kept.remove(&id, &why).unwrap();
    assert_eq!(kept.all().len(), 1);
}

#[test]
fn what_was_changed_or_removed_elsewhere_is_not_written_over() {
    let (_temp, kept) = Temp::new("elsewhere");
    let id = kept.add(&work()).unwrap();
    let (mut theirs, mut mine) = (work(), work());
    theirs.name = "Theirs".into();
    mine.name = "Mine".into();
    kept.write(&id, &work(), &theirs).unwrap();
    let why = kept.write(&id, &work(), &mine).unwrap_err();
    assert!(why.contains("changed meanwhile"), "{why}");
    assert!(kept.remove(&id, &Ok(work())).is_err());
    assert_eq!(kept.read(&id), Ok(theirs.clone()));
    kept.remove(&id, &Ok(theirs.clone())).unwrap();
    assert!(kept.write(&id, &theirs, &mine).is_err());
    assert_eq!(kept.all(), []);
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed() {
    let (temp, kept) = Temp::new("link");
    let id = kept.add(&work()).unwrap();
    let elsewhere = temp.0.join("elsewhere.toml");
    fs::rename(kept.file(&id), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, kept.file(&id)).unwrap();
    assert!(kept.read(&id).unwrap_err().contains("it is a link"));
    assert!(kept.write(&id, &work(), &work()).is_err());
}

#[test]
fn one_that_is_half_saved_says_so_in_its_file() {
    let (_temp, kept) = Temp::new("half");
    let half = ModelProvider {
        half_saved: true,
        ..work()
    };
    let id = kept.add(&half).unwrap();
    let text = || fs::read_to_string(kept.file(&id)).unwrap();
    assert!(text().contains("half_saved = true\n"), "{}", text());
    assert_eq!(kept.read(&id), Ok(half.clone()));
    kept.write(&id, &half, &work()).unwrap();
    assert!(!text().contains("half_saved"));
}

#[test]
fn each_key_that_is_saved_has_a_mark_of_its_own() {
    let (_temp, kept) = Temp::new("mark");
    let one = work().with_new_key();
    let other = one.clone().with_new_key();
    assert!(one.key_saved.is_some() && one != other);
    let is_same = |it: ModelProvider| ModelProvider {
        key_saved: None,
        ..it
    };
    assert_eq!(is_same(other), work());
    let id = kept.add(&one).unwrap();
    assert_eq!(kept.read(&id), Ok(one));
}

#[test]
fn a_model_is_kept_as_it_is_called_and_is_no_key() {
    let (_temp, kept) = Temp::new("model");
    let with = |model: &str| ModelProvider {
        model: Some(model.into()),
        ..work()
    };
    for model in [
        "",
        "two words",
        "a\nb",
        "caf\u{e9}",
        "SK-hush",
        &"a".repeat(201),
    ] {
        let why = kept.add(&with(model)).unwrap_err();
        assert!(why.starts_with("its model is to be"), "{why}");
        assert!(!why.contains("hush"), "{why}");
    }
    let id = kept.add(&with("openai/gpt-oss:20b")).unwrap();
    let text = fs::read_to_string(kept.file(&id)).unwrap();
    assert!(text.contains("model = \"openai/gpt-oss:20b\"\n"), "{text}");
    assert_eq!(kept.read(&id), Ok(with("openai/gpt-oss:20b")));
    kept.write(&id, &with("openai/gpt-oss:20b"), &work())
        .unwrap();
    let text = fs::read_to_string(kept.file(&id)).unwrap();
    assert!(!text.contains("model"), "{text}");
}

#[test]
fn one_is_on_this_computer_if_all_its_addresses_are() {
    let is_here = |ways: &[(ApiKind, &str)]| {
        let one = provider("Mine", None, ways);
        assert_eq!(one.check(), Ok(()));
        one.is_on_this_computer()
    };
    let (older, own) = (ApiKind::OpenaiChat, ApiKind::Anthropic);
    for address in [
        "http://localhost:11434/v1",
        "http://127.0.0.1:1",
        "http://[::1]:1",
        "https://localhost",
    ] {
        assert!(is_here(&[(older, address)]), "{address}");
    }
    for address in [
        "https://a.example",
        "http://localhost.a.example",
        "http://192.168.1.2:11434",
        "http://0.0.0.0:11434",
    ] {
        assert!(!is_here(&[(older, address)]), "{address}");
        assert!(!is_here(&[(own, "http://localhost:1"), (older, address)]));
    }
}
