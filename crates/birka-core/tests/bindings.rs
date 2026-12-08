//! Binding discovery and maintenance through the core API, so that
//! `cargo xtask mutants` observes them (ADR 0014). The CLI scenarios in
//! `crates/birka/tests/projects.rs` cover the same rules at the process boundary.

use std::{
    error::Error,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use birka_core::config::{Config, DirectorySource};
use birka_core::{ErrorCode, ProjectOverride, Store};
use birka_testkit::Sandbox;

type TestResult = Result<(), Box<dyn Error>>;

struct Fixture {
    sandbox: Sandbox,
    root: PathBuf,
    store: Store,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let sandbox = Sandbox::new()?;
        let root = sandbox.root().join("work");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let store = Store::open(&sandbox.root().join("data"))?;
        Ok(Self {
            sandbox,
            root,
            store,
        })
    }

    fn dir(&self, path: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir = self.root.join(path);
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn git_repo(&self, path: &str) -> Result<PathBuf, Box<dyn Error>> {
        let dir = self.dir(path)?;
        self.sandbox.git(&dir, &["init", "-q"])?;
        Ok(dir)
    }

    fn current(&self, dir: &Path) -> birka_core::Result<(String, Option<PathBuf>, PathBuf)> {
        let current = self.store.current_project(dir, None)?;
        let binding = current.binding.ok_or_else(|| {
            birka_core::Error::new(ErrorCode::Internal, "a binding selected nothing")
        })?;
        Ok((
            current.project.name,
            binding.repo_key().map(Path::to_owned),
            binding.display_path().to_owned(),
        ))
    }

    fn error(&self, dir: &Path) -> Option<ErrorCode> {
        self.store.current_project(dir, None).err().map(|e| e.code)
    }
}

/// Runs `check` while `dir` is unreadable. Root reads it anyway, and then the
/// check is meaningless, so it is skipped.
fn while_unreadable(dir: &Path, check: impl FnOnce() -> TestResult) -> TestResult {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o000))?;
    let result = if fs::read_dir(dir).is_ok() {
        Ok(())
    } else {
        check()
    };
    fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?;
    result
}

#[test]
fn a_git_directory_marks_a_repository_only_with_head_objects_and_refs() -> TestResult {
    let mut fx = Fixture::new()?;
    let outer = fx.dir("outer")?;
    fx.store.init(&outer, Some("Outer"), "actor")?;
    let fake = fx.dir("outer/fake")?;
    let git = fake.join(".git");
    fs::create_dir(&git)?;
    for (present, missing) in [
        (&[][..], "HEAD"),
        (&["objects", "refs"][..], "HEAD"),
        (&["HEAD", "refs"][..], "objects"),
        (&["HEAD", "objects"][..], "refs"),
    ] {
        for entry in ["HEAD", "objects", "refs"] {
            let path = git.join(entry);
            let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir(&path));
        }
        for &entry in present {
            if entry == "HEAD" {
                fs::write(git.join(entry), "ref: refs/heads/main\n")?;
            } else {
                fs::create_dir(git.join(entry))?;
            }
        }
        // Without {missing}, .git is just a directory inside the outer binding.
        assert_eq!(
            fx.current(&fake)?,
            ("Outer".into(), None, outer.clone()),
            "without {missing}"
        );
    }
    fs::create_dir(git.join("refs"))?;
    assert_eq!(fx.error(&fake), Some(ErrorCode::ProjectNotFound));
    Ok(())
}

#[test]
fn a_rule_wins_at_the_same_git_root_and_an_inner_git_root_keeps_its_own_bindings() -> TestResult {
    let mut fx = Fixture::new()?;
    let config_dir = fx.sandbox.root().join("config");
    fs::write(
        config_dir.join("config.toml"),
        "[[root]]\nmarker='.root'\nrepo='mono'\n",
    )?;
    let config = Config::read(&config_dir, DirectorySource::Env);
    config.validate()?;
    fx.store = Store::open_with_roots(&fx.sandbox.root().join("data"), config.root)?;
    let main = fx.git_repo("main")?;
    fs::write(main.join(".root"), "")?;
    let sibling = fx.dir("sibling/service")?;
    fx.dir("sibling/.root")?;
    let nested = fx.git_repo("sibling/service/nested")?;
    let service = fx.dir("main/service")?;
    fx.store.init(&service, Some("Tools"), "actor")?;
    assert_eq!(
        fx.current(&sibling)?,
        ("Tools".into(), Some("mono".into()), "service".into())
    );
    assert_eq!(fx.error(&nested), Some(ErrorCode::ProjectNotFound));
    fx.store.bind("Tools", &nested)?;
    assert_eq!(fx.current(&nested)?.1, Some(nested.join(".git")));
    fx.store.unbind(&nested)?;
    assert_eq!(fx.error(&nested), Some(ErrorCode::ProjectNotFound));
    // A configured repository key can be relative. Its listed address also
    // works from a directory outside the checkout, just like a Git binding.
    fx.store.unbind(Path::new("mono:service"))?;
    assert_eq!(fx.error(&sibling), Some(ErrorCode::ProjectNotFound));
    Ok(())
}

#[test]
fn a_file_in_the_way_of_a_nested_marker_does_not_hide_the_outer_root() -> TestResult {
    let mut fx = Fixture::new()?;
    let config_dir = fx.sandbox.root().join("config");
    fs::write(
        config_dir.join("config.toml"),
        "[[root]]\nmarker='metadata/root'\nrepo='example'\n",
    )?;
    let config = Config::read(&config_dir, DirectorySource::Env);
    fx.store = Store::open_with_roots(&fx.sandbox.root().join("data"), config.root)?;
    let main = fx.dir("main")?;
    fs::write(fx.dir("main/metadata")?.join("root"), "")?;
    let service = fx.dir("main/service")?;
    fs::write(service.join("metadata"), "")?;
    fx.store.init(&main, Some("Example"), "actor")?;
    assert_eq!(
        fx.current(&service)?,
        ("Example".into(), Some("example".into()), ".".into())
    );
    let broken = fx.dir("main/broken")?;
    symlink("metadata", broken.join("metadata"))?;
    assert_eq!(fx.error(&broken), Some(ErrorCode::Invalid));
    // Like a dangling .git, a dangling marker must not fall back to the outer root.
    let dangling = fx.dir("main/dangling/metadata")?;
    symlink("absent", dangling.join("root"))?;
    assert_eq!(fx.error(&dangling), Some(ErrorCode::Invalid));
    Ok(())
}

#[test]
fn a_git_symlink_is_followed_and_unusable_metadata_is_refused() -> TestResult {
    let mut fx = Fixture::new()?;
    let outer = fx.dir("outer")?;
    fx.store.init(&outer, Some("Outer"), "actor")?;
    let real = fx.git_repo("real")?;
    let linked = fx.dir("outer/linked")?;
    symlink(real.join(".git"), linked.join(".git"))?;
    fx.store.init(&linked, Some("Linked"), "actor")?;
    assert_eq!(
        fx.current(&real)?,
        ("Linked".into(), Some(real.join(".git")), ".".into())
    );

    let broken = fx.dir("outer/broken")?;
    symlink("missing", broken.join(".git"))?;
    assert_eq!(fx.error(&broken), Some(ErrorCode::Invalid));

    let locked = fx.git_repo("outer/locked")?;
    while_unreadable(&locked.join(".git"), || {
        assert_eq!(fx.error(&locked), Some(ErrorCode::Invalid));
        Ok(())
    })
}

#[test]
fn worktrees_share_subtrees_and_the_closest_binding_wins() -> TestResult {
    let mut fx = Fixture::new()?;
    let main = fx.git_repo("main")?;
    fx.sandbox.git(
        &main,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "Initial",
            "--allow-empty",
        ],
    )?;
    fx.sandbox
        .git(&main, &["worktree", "add", "-q", "--detach", "../left"])?;
    let left = fx.root.join("left");
    let repo = Some(main.join(".git"));
    for dir in ["main/service/src", "left/service", "main/service-tools"] {
        fx.dir(dir)?;
    }
    fx.store.init(&main, Some("Mono"), "actor")?;
    fx.store.init(&left.join("service"), Some("API"), "actor")?;
    for (dir, project, path) in [
        (main.join("service/src"), "API", "service"),
        (left.join("service"), "API", "service"),
        (main.join("service-tools"), "Mono", "."),
        (left.clone(), "Mono", "."),
    ] {
        assert_eq!(
            fx.current(&dir)?,
            (project.into(), repo.clone(), path.into()),
            "{}",
            dir.display()
        );
    }

    // A removed worktree still names its subtree through the shared repository.
    fs::remove_dir(left.join("service"))?;
    let removed = fx.store.unbind(&left.join("service"))?;
    assert_eq!(removed.repo_key(), repo.as_deref());
    assert_eq!(fx.current(&main.join("service"))?.0, "Mono");
    Ok(())
}

#[test]
fn unbind_resolves_only_paths_below_an_existing_directory() -> TestResult {
    // The path itself is rejected, before any Git metadata is read below it.
    fn unresolved(store: &mut Store, path: &Path) -> Option<(ErrorCode, String)> {
        store.unbind(path).err().map(|e| (e.code, e.message))
    }
    let rejected = Some((
        ErrorCode::Invalid,
        "Cannot resolve the binding path.".into(),
    ));
    let mut fx = Fixture::new()?;
    let dir = fx.dir("dir")?;
    fs::write(dir.join("file"), "")?;
    for path in ["file", "missing/..", "missing/sub/../x"] {
        assert_eq!(
            unresolved(&mut fx.store, &dir.join(path)),
            rejected,
            "{path}"
        );
    }
    // Nothing is bound below the directory, and a retry is not an error.
    for path in ["", "missing", "missing/sub"] {
        let removed = fx.store.unbind(&dir.join(path))?;
        assert_eq!(removed.display_path(), dir.join(path).as_path());
    }
    let locked = fx.dir("dir/locked")?;
    while_unreadable(&locked, || {
        assert_eq!(unresolved(&mut fx.store, &locked.join("x")), rejected);
        Ok(())
    })
}

#[test]
fn bindings_of_a_moved_checkout_are_addressed_by_former_path_or_listing() -> TestResult {
    let mut fx = Fixture::new()?;
    let old = fx.git_repo("project")?;
    let plain = fx.dir("plain")?;
    fx.dir("project/service")?;
    fx.store.init(&old, Some("Root"), "actor")?;
    fx.store
        .init(&old.join("service"), Some("Service"), "actor")?;
    fx.store.init(&plain, Some("Plain"), "actor")?;
    let moved = fx.root.join("moved");
    fs::rename(&old, &moved)?;
    fs::rename(&plain, fx.root.join("plain-moved"))?;
    fx.store.bind("Root", &moved)?;

    let git = old.join(".git");
    for (path, repo, subtree) in [
        (old.clone(), Some(git.as_path()), Path::new(".")),
        (
            old.join(".git:service"),
            Some(git.as_path()),
            Path::new("service"),
        ),
        (plain.clone(), None, plain.as_path()),
    ] {
        let removed = fx.store.unbind(&path)?;
        assert_eq!(removed.repo_key(), repo, "{}", path.display());
        assert_eq!(removed.display_path(), subtree, "{}", path.display());
    }
    let listed: Vec<_> = fx
        .store
        .projects_with_bindings(true)?
        .into_iter()
        .map(|p| (p.project.name, p.bindings.len()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Plain".into(), 0),
            ("Root".into(), 1),
            ("Service".into(), 0)
        ]
    );
    Ok(())
}

#[test]
fn a_former_path_matching_two_bindings_needs_the_listed_form() -> TestResult {
    let mut fx = Fixture::new()?;
    let root = fx.dir("project")?;
    fx.store.init(&root, Some("Dir"), "actor")?;
    fx.sandbox.git(&root, &["init", "-q"])?;
    fx.store.init(&root, Some("Git"), "actor")?;
    fs::rename(&root, fx.root.join("moved"))?;
    let error = fx.store.unbind(&root).err().map(|e| e.code);
    assert_eq!(error, Some(ErrorCode::Invalid));
    let git = fx.store.unbind(&root.join(".git:."))?;
    assert_eq!(git.repo_key(), Some(root.join(".git").as_path()));
    assert_eq!(fx.store.unbind(&root)?.repo_key(), None);
    Ok(())
}

#[test]
fn names_are_validated_and_an_empty_environment_selects_nothing() -> TestResult {
    let mut fx = Fixture::new()?;
    let dir = fx.dir("dir")?;
    for name in ["Bad#Name", "", &"x".repeat(65)] {
        let error = fx.store.init(&dir, Some(name), "actor").err();
        assert_eq!(error.map(|e| e.code), Some(ErrorCode::Invalid), "{name:?}");
    }
    fx.store.init(&dir, Some("Good Name"), "actor")?;
    let renamed = fx.store.rename_project("good-name", "Bad#Name", "actor");
    assert_eq!(renamed.err().map(|e| e.code), Some(ErrorCode::Invalid));

    let unbound = fx.dir("unbound")?;
    let empty = fx
        .store
        .current_project(&unbound, ProjectOverride::select(None, Some("")));
    let error = empty
        .err()
        .ok_or("an empty BIRKA_PROJECT selected a Project")?;
    assert_eq!(error.message, "No Project is bound to this directory.");
    let env = fx
        .store
        .current_project(&unbound, ProjectOverride::select(None, Some("GOOD-NAME")))?;
    assert_eq!(env.project.name, "Good-Name");
    Ok(())
}
