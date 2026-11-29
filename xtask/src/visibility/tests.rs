use super::*;

fn compare(base: &[(&str, &str)], worktree: &[(&str, &str)]) -> io::Result<String> {
    let files = |sources: &[(&str, &str)]| {
        sources
            .iter()
            .map(|&(path, text)| (path.into(), text.into()))
            .collect()
    };
    let snapshot = |sources| Snapshot {
        roots: BTreeMap::from([
            ("tool/src/lib.rs".into(), "tool".into()),
            ("tool/src/main.rs".into(), "tool[bin]".into()),
        ]),
        members: Members::from([("tool".into(), "tool".into())]),
        files: files(sources),
    };
    report(&snapshot(base), &snapshot(worktree))
}

#[test]
fn new_fields_and_widened_fields_are_reported_separately() -> io::Result<()> {
    let path = "tool/src/import/github.rs";
    let result = compare(
        &[(path, "struct Issue { pub(super) id: u64 }")],
        &[(
            path,
            "struct Issue { pub(crate) id: u64 }\nstruct Comment {\n pub(super) body: String,\n}\nstruct Pair(pub(super) u64, u64);",
        )],
    )?;
    assert_eq!(
        result,
        "New items:\n  tool/src/import/github.rs:3 tool::import::github::Comment.body  — → pub(super)\n  tool/src/import/github.rs:5 tool::import::github::Pair.0  — → pub(super)\nWidened items:\n  tool/src/import/github.rs:1 tool::import::github::Issue.id  pub(super) → pub(crate)"
    );
    Ok(())
}

#[test]
fn scopes_follow_module_ancestry_across_files_and_inline_modules() -> io::Result<()> {
    let base = [(
        "tool/src/a/b.rs",
        "
        pub(super) fn reordered() {}
        pub(in crate::a) fn equal() {}
        pub(crate) fn narrower() {}
        pub(in crate::a) fn wider() {}
        pub(crate) fn same_root() {}
        pub(self) fn local() {}
        pub fn removed() {}
    ",
    )];
    let current = [(
        "tool/src/a/mod.rs",
        "mod b {
        pub(super) fn equal() {}
        pub(super) fn narrower() {}
        pub(crate) fn wider() {}
        pub(in super::super) fn same_root() {}
        pub(in self) fn local() {}
        pub(super) fn reordered() {}
    }",
    )];
    assert_eq!(
        compare(&base, &current)?,
        "Widened items:\n  tool/src/a/mod.rs:4 tool::a::b::wider  pub(in crate::a) → pub(crate)"
    );
    Ok(())
}

#[test]
fn declarations_include_inherent_items_and_the_names_bound_by_use() -> io::Result<()> {
    let path = "tool/src/lib.rs";
    let source = "mod inner {
        pub fn run() {}
        pub struct S<T>(T);
        pub enum E { Variant }
        pub union U { field: u32 }
        pub trait Tr { const MEMBER: u8; }
        pub type Alias = E;
        pub const LIMIT: u8 = 1;
        pub static FLAG: bool = true;
        pub mod nested {}
        pub use crate::origin::{self, Value as Renamed, Group::{A, B}};
        pub use crate::other::*;
        pub use crate::Trait as _;
        impl<T> S<T> {
            pub(super) fn get(&self) {}
            pub const COUNT: usize = 1;
            pub type Output = E;
        }
        impl Tr for E { const MEMBER: u8 = 0; }
        #[macro_export] macro_rules! ignored { () => {} }
        unsafe extern \"C\" { pub fn external(); pub static X: u32; pub type External; }
    }";
    assert_eq!(
        compare(&[], &[(path, source)])?.lines().collect::<Vec<_>>(),
        [
            "New items:",
            "  tool/src/lib.rs:2 tool::inner::run  — → pub",
            "  tool/src/lib.rs:3 tool::inner::S  — → pub",
            "  tool/src/lib.rs:4 tool::inner::E  — → pub",
            "  tool/src/lib.rs:5 tool::inner::U  — → pub",
            "  tool/src/lib.rs:6 tool::inner::Tr  — → pub",
            "  tool/src/lib.rs:7 tool::inner::Alias  — → pub",
            "  tool/src/lib.rs:8 tool::inner::LIMIT  — → pub",
            "  tool/src/lib.rs:9 tool::inner::FLAG  — → pub",
            "  tool/src/lib.rs:10 tool::inner::nested  — → pub",
            "  tool/src/lib.rs:11 tool::inner::A  — → pub",
            "  tool/src/lib.rs:11 tool::inner::B  — → pub",
            "  tool/src/lib.rs:11 tool::inner::Renamed  — → pub",
            "  tool/src/lib.rs:11 tool::inner::origin  — → pub",
            "  tool/src/lib.rs:12 tool::inner::{crate::other::*}  — → pub",
            "  tool/src/lib.rs:15 tool::inner::S::get  — → pub(super)",
            "  tool/src/lib.rs:16 tool::inner::S::COUNT  — → pub",
            "  tool/src/lib.rs:17 tool::inner::S::Output  — → pub",
            "  tool/src/lib.rs:21 tool::inner::External  — → pub",
            "  tool/src/lib.rs:21 tool::inner::X  — → pub",
            "  tool/src/lib.rs:21 tool::inner::external  — → pub",
        ]
    );
    Ok(())
}

#[test]
fn a_public_binary_item_does_not_hide_a_widening_in_the_library() -> io::Result<()> {
    let lib = ("tool/src/lib.rs", "fn run() {}");
    let bin = ("tool/src/main.rs", "pub fn run() {} mod commands;");
    let commands = ("tool/src/commands.rs", "pub fn parse() {}");
    let old = [lib, bin, commands];
    let current = [
        ("tool/src/lib.rs", "pub fn run() {}"),
        (
            "tool/src/main.rs",
            "pub fn run() {} mod commands { pub fn parse() {} }",
        ),
    ];
    assert_eq!(
        compare(&old, &current)?,
        "Widened items:\n  tool/src/lib.rs:1 tool::run  private → pub"
    );
    Ok(())
}

#[test]
fn each_snapshot_uses_the_widest_cfg_variant_and_its_location() -> io::Result<()> {
    let path = "tool/src/a/b.rs";
    let base = [(
        path,
        "#[cfg(test)] pub(super) fn read() {}\n#[cfg(not(test))] fn read() {}",
    )];
    let worktree = [(
        path,
        "#[cfg(not(test))] fn read() {}\n#[cfg(test)] pub(crate) fn read() {}\n#[cfg(all())] pub(self) fn read() {}",
    )];
    assert_eq!(
        compare(&base, &worktree)?,
        "Widened items:\n  tool/src/a/b.rs:2 tool::a::b::read  pub(super) → pub(crate)"
    );
    assert_eq!(compare(&worktree, &worktree)?, "No visibility expansions.");
    Ok(())
}

#[test]
fn reopening_an_item_and_renaming_one_have_different_reports() -> io::Result<()> {
    let path = "tool/src/review.rs";
    let base = [(path, "pub fn restored() {} pub fn old() {}")];
    let worktree = [(path, "pub fn renamed() {} pub fn restored() {}")];
    assert_eq!(
        compare(&base, &worktree)?,
        "New items:\n  tool/src/review.rs:1 tool::review::renamed  — → pub"
    );
    Ok(())
}

#[test]
fn syntax_errors_name_the_source_on_either_side() {
    let invalid = [("tool/src/bad.rs", "pub fn broken(")];
    for result in [compare(&[], &invalid), compare(&invalid, &[])] {
        assert!(result.is_err_and(|error| error.to_string().contains("tool/src/bad.rs:1")));
    }
}

#[test]
fn a_type_and_a_value_can_widen_independently() -> io::Result<()> {
    let path = "tool/src/mods.rs";
    assert_eq!(
        compare(
            &[(path, "pub type Token = u8; fn Token() {}")],
            &[(path, "pub type Token = u8; pub fn Token() {}")]
        )?,
        "Widened items:\n  tool/src/mods.rs:1 tool::mods::Token  private → pub"
    );
    Ok(())
}

#[test]
fn a_named_reexport_retains_the_path_of_a_type_defined_in_place() -> io::Result<()> {
    let path = "tool/src/a.rs";
    let base = "mod inner { pub struct Entry; } pub(super) struct Entry;";
    let current = "mod inner { pub struct Entry; } pub use inner::Entry;";
    assert_eq!(
        compare(&[(path, base)], &[(path, current)])?,
        "Widened items:\n  tool/src/a.rs:1 tool::a::Entry  pub(super) → pub"
    );
    Ok(())
}

#[test]
fn a_public_type_does_not_hide_a_reexported_function_with_the_same_name() -> io::Result<()> {
    let path = "tool/src/lib.rs";
    let without_import =
        "mod source { pub fn Mark() {} } pub enum Mark {} impl Mark { pub fn id() {} }";
    let base = format!("{without_import} use source::Mark;");
    let current = format!("{without_import} pub use source::Mark;");
    assert_eq!(
        compare(&[(path, &base)], &[(path, &current)])?,
        "Widened items:\n  tool/src/lib.rs:1 tool::Mark  private → pub"
    );
    assert_eq!(
        compare(&[(path, without_import)], &[(path, &current)])?,
        "New items:\n  tool/src/lib.rs:1 tool::Mark  — → pub"
    );
    Ok(())
}

#[test]
fn equivalent_imports_and_impl_owners_keep_the_same_identity() -> io::Result<()> {
    let path = "tool/src/b.rs";
    assert_eq!(
        compare(
            &[(
                path,
                "use crate::a::Ticket; mod m {} pub use self::m::*; impl crate::a::Ticket { pub fn read() {} }"
            )],
            &[(
                path,
                "use crate::a::Ticket; mod m {} pub use m::*; impl Ticket { pub fn read() {} }"
            )]
        )?,
        "No visibility expansions."
    );
    Ok(())
}

#[test]
fn a_block_can_implement_a_module_type() -> io::Result<()> {
    let path = "tool/src/lib.rs";
    let old = "pub struct Ticket; const _: () = { impl crate::Ticket { fn read() {} } };";
    let current = "pub struct Ticket; const _: () = { use self::Ticket as Imported; impl Imported { pub fn read() {} } };";
    assert_eq!(
        compare(&[(path, old)], &[(path, current)])?,
        "Widened items:\n  tool/src/lib.rs:1 tool::Ticket::read  private → pub"
    );
    Ok(())
}

#[test]
fn control_characters_in_a_filename_stay_on_one_output_line() -> io::Result<()> {
    assert_eq!(
        compare(&[], &[("tool/src/two\nlines.rs", "pub fn run() {}")])?,
        "New items:\n  tool/src/two\\nlines.rs:1 tool::two\\nlines::run  — → pub"
    );
    Ok(())
}
