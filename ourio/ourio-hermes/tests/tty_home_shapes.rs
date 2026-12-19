//! Which directory is the Hermes home root, for every shape of a configured
//! home (`OUR-041`, review of Slice 1).
//!
//! The reference is Hermes itself, read in its source (`hermes_cli/profiles.py`,
//! `profile_root_for_env_home` and `resolve_profile_env`; `hermes_cli/main.py`,
//! `_apply_profile_override`):
//!
//! - `hermes -p <name>` goes to `<root>/profiles/<name>` and `hermes -p default`
//!   to `<root>`, where `<root>` is the directory two levels above
//!   `HERMES_HOME` when the parent directory of `HERMES_HOME` is called
//!   `profiles`, and `HERMES_HOME` itself otherwise. Only the path is looked at.
//! - Without `HERMES_HOME` the root is `<HOME>/.hermes`, whatever its path is.
//!
//! A breadcrumb must be reported under the profile name that leads Hermes
//! back to the home the breadcrumb lies in, or not at all.

use std::fs;
use std::path::{Path, PathBuf};

use ourio_hermes::{ProfileName, TtyBreadcrumbResolver};
use tempfile::tempdir;

const DEVICE: &str = "/dev/pts/9";
const KEY: &str = "tty-dev-pts-9";

/// Writes this terminal's breadcrumb into the home `home`.
fn write_crumb(home: &Path, session: &str) {
    let dir = home.join("terminal-sessions");
    fs::create_dir_all(&dir).expect("sessions dir");
    fs::write(
        dir.join(KEY),
        format!(r#"{{"session_id":"{session}","cwd":"/srv/test/w","ts":1}}"#),
    )
    .expect("breadcrumb");
}

fn names(list: &[ProfileName]) -> Vec<&str> {
    list.iter().map(ProfileName::as_str).collect()
}

fn session_of(resolver: &TtyBreadcrumbResolver, profile: &str) -> Option<String> {
    let profile = ProfileName::new(profile).expect("valid profile name");
    resolver
        .read(&profile)
        .expect("read")
        .map(|crumb| crumb.session_id.as_str().to_owned())
}

fn root_of(home: &str) -> PathBuf {
    TtyBreadcrumbResolver::new(Path::new(home), DEVICE)
        .expect("resolver")
        .root()
        .to_path_buf()
}

#[test]
fn the_root_follows_the_path_shape_hermes_uses() {
    // An ordinary root, and a profile of it.
    assert_eq!(root_of("/srv/test/hermes"), Path::new("/srv/test/hermes"));
    assert_eq!(
        root_of("/srv/test/hermes/profiles/work"),
        Path::new("/srv/test/hermes")
    );
    // The parent must be called exactly `profiles`, and be the direct parent.
    for own_root in [
        "/srv/test/Profiles/work",
        "/srv/test/my-profiles/work",
        "/srv/test/profiles.d/work",
        "/srv/test/profiles/work/hermes",
        "/srv/test/profiles",
    ] {
        assert_eq!(root_of(own_root), Path::new(own_root), "{own_root}");
    }
    // Hermes does not look at the last component: any name gives the root above.
    for under_profiles in [
        "/srv/test/profiles/Main",
        "/srv/test/profiles/default",
        "/srv/test/profiles/.hidden",
        "/srv/test/profiles/not a profile",
    ] {
        assert_eq!(
            root_of(under_profiles),
            Path::new("/srv/test"),
            "{under_profiles}"
        );
    }
    assert_eq!(root_of("/profiles/work"), Path::new("/"));
}

#[test]
fn a_home_root_placed_under_a_profiles_directory_is_reported_under_the_name_hermes_resolves()
 {
    // A full Hermes home that lies in `<base>/profiles/main`, with a profile
    // of its own, and a sibling home.
    let base = tempdir().expect("tempdir");
    let main = base.path().join("profiles").join("main");
    write_crumb(&main, "ses_main");
    write_crumb(&main.join("profiles").join("work"), "ses_nested_work");
    write_crumb(&base.path().join("profiles").join("other"), "ses_other");
    fs::write(main.join("config.yaml"), "model: x\n").expect("looks like a root");

    let mut resolver = TtyBreadcrumbResolver::new(&main, DEVICE).expect("resolver");
    // Hermes: `-p main` leads to `<base>/profiles/main`, `-p default` to `<base>`.
    assert_eq!(resolver.root(), base.path());
    assert_eq!(
        names(&resolver.profiles().expect("profiles")),
        ["default", "main", "other"]
    );
    assert_eq!(session_of(&resolver, "main").as_deref(), Some("ses_main"));
    assert_eq!(session_of(&resolver, "other").as_deref(), Some("ses_other"));
    assert_eq!(
        session_of(&resolver, "default"),
        None,
        "the breadcrumb of `main` is never reported as `default`: \
         `hermes -p default` would open another home"
    );
    // `hermes -p work` leads to `<base>/profiles/work`, which does not exist:
    // the profile below `main` cannot be named, so it is not reported.
    assert_eq!(session_of(&resolver, "work"), None);
    let snapshot = resolver.snapshot().expect("snapshot");
    assert_eq!(snapshot.len(), 2, "main and other, nothing from below main");
}

#[test]
fn a_home_whose_name_is_no_profile_name_is_not_reported_at_all() {
    for odd in ["Main", "default", ".hidden"] {
        let base = tempdir().expect("tempdir");
        let home = base.path().join("profiles").join(odd);
        write_crumb(&home, "ses_unreachable");

        let mut resolver = TtyBreadcrumbResolver::new(&home, DEVICE).expect("resolver");
        assert_eq!(resolver.root(), base.path(), "{odd}");
        assert_eq!(
            names(&resolver.profiles().expect("profiles")),
            ["default"],
            "{odd}: no name leads Hermes back to this home"
        );
        assert_eq!(session_of(&resolver, "default"), None, "{odd}");
        assert!(resolver.snapshot().expect("snapshot").is_empty(), "{odd}");
    }
}

#[test]
fn the_default_home_is_the_root_even_under_a_directory_called_profiles() {
    // HOME is `<base>/profiles`, HERMES_HOME is not set: the root is
    // `<HOME>/.hermes` and nothing else.
    let base = tempdir().expect("tempdir");
    let default_home = base.path().join("profiles").join(".hermes");
    write_crumb(&default_home, "ses_default_home");
    write_crumb(&default_home.join("profiles").join("work"), "ses_work");
    // A sibling of the default home is not one of its profiles.
    write_crumb(
        &base.path().join("profiles").join("stranger"),
        "ses_stranger",
    );

    let mut resolver =
        TtyBreadcrumbResolver::for_root(&default_home, DEVICE).expect("resolver");
    assert_eq!(resolver.root(), default_home.as_path());
    assert_eq!(
        names(&resolver.profiles().expect("profiles")),
        ["default", "work"]
    );
    assert_eq!(
        session_of(&resolver, "default").as_deref(),
        Some("ses_default_home")
    );
    assert_eq!(session_of(&resolver, "work").as_deref(), Some("ses_work"));
    assert_eq!(resolver.snapshot().expect("snapshot").len(), 2);

    // The same directory named by HERMES_HOME follows Hermes's shape rule.
    let configured = TtyBreadcrumbResolver::new(&default_home, DEVICE).expect("resolver");
    assert_eq!(configured.root(), base.path());
    assert_eq!(session_of(&configured, "default"), None);
}

#[test]
fn a_root_given_as_is_must_still_be_a_clean_absolute_path() {
    assert!(TtyBreadcrumbResolver::for_root(Path::new("relative/home"), DEVICE).is_err());
    assert!(TtyBreadcrumbResolver::for_root(Path::new("/srv/../etc"), DEVICE).is_err());
    assert!(TtyBreadcrumbResolver::for_root(Path::new("/srv/test"), "").is_err());
}
