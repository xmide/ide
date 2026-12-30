use std::fs;
use std::os::unix::fs::symlink;

use gpui::TestAppContext;
use xm_agents::UserVariables;

use super::*;
use crate::agent_roles::tests::with_roles;
use crate::agents::tests::wait_for_the_look;
use crate::agents_tab::roles::tests::{MINE, REVIEWER, Room, SITE, declared};
use crate::{Agents, DeclaredAgent};

/// Another agent, with its roles in `folder` of the project and in its own of the user.
fn other(id: &str, name: &str, folder: &str) -> DeclaredAgent {
    let mut agent = with_roles(id);
    agent.name = name.to_owned().into();
    let roles = agent.roles.as_mut().unwrap();
    roles.user = Some(format!(".{id}/agents"));
    (roles.user_variables, roles.project) = (UserVariables::default(), vec![folder.into()]);
    agent
}

fn register(room: &mut Room, all: Vec<DeclaredAgent>) {
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, cx| {
        all.into_iter().for_each(|agent| it.register(agent, cx));
    });
    wait_for_the_look(&agents, room.cx);
}

/// What is said over a change of the role at `path`, and in the question before it is removed.
fn told(room: &mut Room, path: &str) -> (String, String) {
    room.open(Some(path));
    // It may be open already, and not the last one.
    let at = Some(room.folder.0.join(path));
    let form = room.workspace.read_with(room.cx, |it, cx| {
        let mut tabs = it.role_tabs.iter().filter_map(|it| it.upgrade());
        tabs.find(|it| it.read(cx).path == at).unwrap()
    });
    room.type_in("role-field-Description", "Other");
    room.click("role-LookOver");
    let said = form.read_with(room.cx, |it, _| {
        let review = it.review.as_ref().unwrap();
        let mut all = vec![review.said.clone()];
        all.extend(review.warnings.clone());
        all.join("|")
    });
    room.click("role-Back");
    room.click("role-Remove");
    let (_, detail) = room.cx.pending_prompt().unwrap();
    room.cx.simulate_prompt_answer("Cancel");
    room.cx.run_until_parked();
    (said, detail)
}

#[gpui::test]
fn who_else_reads_a_role_is_said_before_it_is_written_or_removed(cx: &mut TestAppContext) {
    let [site, mine] = [SITE, MINE].map(|it| format!("{it}/reviewer.md"));
    let files = [(&*site, REVIEWER), (&*mine, REVIEWER)];
    let mut room = Room::new("role-shared", declared(), &files, cx);
    let mut toml = other("toml", "Toml", ".one/agents");
    toml.roles.as_mut().unwrap().endings = vec![".toml".into()];
    let all = vec![
        other("two", "Two", ".one/agents"),
        other("three", "Three", ".three/agents"),
        toml,
    ];
    register(&mut room, all);
    let (said, detail) = told(&mut room, &site);
    // It is not on this machine, so it is no warning.
    let two = "Two (not installed) may read this file too, and then";
    assert!(said.ends_with(&format!("{two} has it changed.")), "{said}");
    assert!(detail.contains(&format!("back. {two} loses it. What you typed")));
    // Its folder of the user is another.
    let (said, detail) = told(&mut room, &mine);
    assert!(!said.contains("too") && !detail.contains("too"), "{said}");

    // By a link too: of the folder, or of the file alone.
    let at = |path: &str| room.folder.0.join(path);
    fs::create_dir_all(at("site/.three")).unwrap();
    symlink("../.one/agents", at("site/.three/agents")).unwrap();
    fs::create_dir_all(at("home/.two/agents")).unwrap();
    symlink(at(&mine), at("home/.two/agents/x.md")).unwrap();
    let both = "Three (not installed) and Two (not installed) may read this file too";
    assert!(told(&mut room, &site).0.contains(both));
    assert!(
        told(&mut room, &mine)
            .1
            .contains(&format!("{two} loses it"))
    );

    // With another name of its file the link to that leads nowhere.
    room.open(Some(&mine));
    room.type_in("role-field-Name", "other");
    room.click("role-LookOver");
    let path = Some(room.folder.0.join(&mine));
    let form = room.workspace.read_with(room.cx, |it, cx| {
        let mut tabs = it.role_tabs.iter().filter_map(|it| it.upgrade());
        tabs.find(|it| it.read(cx).path == path).unwrap()
    });
    let said = room.review(&form).unwrap().0;
    let lost = format!("{two} loses it, as its link leads to the old name.");
    assert!(said.ends_with(&lost), "{said}");
    room.click("role-Back");

    // A new one goes to them too.
    let form = room.open(None);
    room.type_in("role-field-Name", "new");
    room.click("role-LookOver");
    let said = room.review(&form).unwrap().0;
    assert!(
        said.ends_with(&format!("{both}, and then get it.")),
        "{said}"
    );
}

#[test]
fn not_all_are_named() {
    let all = |count: usize| {
        let all = (0..count).map(|it| (format!("A{it}"), it == 5));
        said(all.collect(), ["one", "several"])
    };
    assert_eq!(all(0), None);
    let four = "A0 (not installed), A1 (not installed), A2 (not installed) and A3 (not installed)";
    let (said, is_here) = all(4).unwrap();
    assert_eq!(
        said,
        format!("{four} may read this file too, and then several.")
    );
    assert!(!is_here);
    let (said, is_here) = all(6).unwrap();
    assert!(said.contains("A3 (not installed) and 2 more may read this file too"));
    assert!(is_here);
}
