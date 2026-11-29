//! Compare declared visibility at the merge base and in the working tree.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use proc_macro2::Span;
use syn::{
    ForeignItem, ImplItem, Item, Type, UseTree, Visibility,
    ext::IdentExt,
    spanned::Spanned,
    visit::{self, Visit},
};

use crate::{git, git_with_index, merge_base, packages};

type Files = BTreeMap<PathBuf, String>;
type Members = BTreeMap<PathBuf, String>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Namespace {
    Type,
    Value,
    Import,
}

type Declarations = BTreeMap<(String, Namespace), Declaration>;
type Imports = BTreeMap<String, Option<Vec<String>>>;

struct Declaration {
    file: PathBuf,
    line: usize,
    module: Vec<String>,
    scope: Vec<String>,
    spelling: String,
}

// The empty path is visible everywhere. Every module path starts with its crate.
fn wider(scope: &[String], previous: &[String]) -> bool {
    scope.len() < previous.len() && previous.starts_with(scope)
}

fn resolve(module: &[String], parts: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut result = module.to_vec();
    for part in parts {
        match part.as_str() {
            "crate" => result.truncate(1),
            "super" => {
                result.pop();
            }
            "self" => {}
            _ => result.push(part.strip_prefix("r#").unwrap_or(&part).into()),
        }
    }
    result
}

fn visibility(vis: &Visibility, module: &[String]) -> (Vec<String>, String) {
    match vis {
        Visibility::Public(_) => (Vec::new(), "pub".into()),
        Visibility::Inherited => (module.to_vec(), "private".into()),
        Visibility::Restricted(restricted) => {
            let scope = resolve(
                module,
                restricted.path.segments.iter().map(|s| s.ident.to_string()),
            );
            let path = restricted
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>()
                .join("::");
            let spelling = if restricted.in_token.is_some() {
                format!("pub(in {path})")
            } else if path == "self" {
                "private".into()
            } else {
                format!("pub({path})")
            };
            (scope, spelling)
        }
    }
}

struct Scanner<'a> {
    file: &'a Path,
    declarations: &'a mut Declarations,
    external_modules: BTreeSet<Vec<String>>,
}

impl Scanner<'_> {
    fn record(
        &mut self,
        module: &[String],
        name: String,
        namespace: Namespace,
        span: Span,
        vis: &Visibility,
    ) {
        let key = (name, namespace);
        let (scope, spelling) = visibility(vis, module);
        if self
            .declarations
            .get(&key)
            .is_some_and(|known| !wider(&scope, &known.scope))
        {
            return;
        }
        self.declarations.insert(
            key,
            Declaration {
                file: self.file.to_owned(),
                line: span.start().line,
                module: module.to_vec(),
                scope,
                spelling,
            },
        );
    }

    fn items(&mut self, module: &[String], items: &[Item]) {
        let parent = module.join("::");
        let mut aliases = imports(module, items.iter(), |name, span, vis| {
            self.record(
                module,
                format!("{parent}::{name}"),
                Namespace::Import,
                span,
                vis,
            );
        });
        for ident in items.iter().filter_map(type_name) {
            // A same-named use can bind a value alongside this type.
            aliases.remove(&ident.unraw().to_string());
        }
        let mut inherent = InherentImpls {
            module,
            aliases: vec![aliases],
            found: Vec::new(),
            locals: Vec::new(),
        };
        for item in items {
            inherent.visit_item(item);
            let (ident, namespace, vis) = match item {
                Item::Fn(item) => (&item.sig.ident, Namespace::Value, &item.vis),
                Item::Enum(item) => (&item.ident, Namespace::Type, &item.vis),
                Item::Union(item) => (&item.ident, Namespace::Type, &item.vis),
                Item::Trait(item) => (&item.ident, Namespace::Type, &item.vis),
                Item::TraitAlias(item) => (&item.ident, Namespace::Type, &item.vis),
                Item::Type(item) => (&item.ident, Namespace::Type, &item.vis),
                Item::Const(item) if item.ident != "_" => {
                    (&item.ident, Namespace::Value, &item.vis)
                }
                Item::Static(item) => (&item.ident, Namespace::Value, &item.vis),
                Item::ForeignMod(block) => {
                    for foreign in &block.items {
                        let (name, namespace, vis) = match foreign {
                            ForeignItem::Fn(f) => (&f.sig.ident, Namespace::Value, &f.vis),
                            ForeignItem::Static(s) => (&s.ident, Namespace::Value, &s.vis),
                            ForeignItem::Type(t) => (&t.ident, Namespace::Type, &t.vis),
                            _ => continue,
                        };
                        self.record(
                            module,
                            format!("{parent}::{}", name.unraw()),
                            namespace,
                            name.span(),
                            vis,
                        );
                    }
                    continue;
                }
                Item::Mod(item) => {
                    let mut child = module.to_vec();
                    child.push(item.ident.unraw().to_string());
                    if let Some((_, items)) = &item.content {
                        self.items(&child, items);
                    } else if !item.attrs.iter().any(|attr| attr.path().is_ident("path")) {
                        self.external_modules.insert(child);
                    }
                    (&item.ident, Namespace::Type, &item.vis)
                }
                Item::Struct(item) => {
                    for (index, field) in item.fields.iter().enumerate() {
                        let (name, span) = field.ident.as_ref().map_or_else(
                            || (index.to_string(), field.ty.span()),
                            |ident| (ident.unraw().to_string(), ident.span()),
                        );
                        self.record(
                            module,
                            format!("{parent}::{}.{name}", item.ident.unraw()),
                            Namespace::Value,
                            span,
                            &field.vis,
                        );
                    }
                    (&item.ident, Namespace::Type, &item.vis)
                }
                _ => continue,
            };
            self.record(
                module,
                format!("{parent}::{}", ident.unraw()),
                namespace,
                ident.span(),
                vis,
            );
        }
        for (owner, members) in inherent.found {
            self.inherent(module, &owner, members);
        }
    }

    fn inherent(&mut self, module: &[String], owner: &str, members: &[ImplItem]) {
        for member in members {
            let (name, namespace, vis) = match member {
                ImplItem::Fn(f) => (&f.sig.ident, Namespace::Value, &f.vis),
                ImplItem::Const(c) => (&c.ident, Namespace::Value, &c.vis),
                ImplItem::Type(t) => (&t.ident, Namespace::Type, &t.vis),
                _ => continue,
            };
            self.record(
                module,
                format!("{owner}::{}", name.unraw()),
                namespace,
                name.span(),
                vis,
            );
        }
    }
}

fn imports<'ast>(
    module: &[String],
    items: impl Iterator<Item = &'ast Item>,
    mut emit: impl FnMut(String, Span, &Visibility),
) -> Imports {
    let mut aliases = Imports::new();
    for item in items {
        let Item::Use(item) = item else { continue };
        use_bindings(&item.tree, &mut Vec::new(), &mut |binding, prefix, span| {
            let absolute = item.leading_colon.is_some();
            let mut target = if absolute {
                prefix.to_vec()
            } else {
                resolve(module, prefix.iter().cloned())
            };
            let name = if let Some(binding) = binding {
                // Conditional imports may bind the same spelling to different types.
                // Only substitute an owner when that binding is unambiguous.
                aliases
                    .entry(binding.clone())
                    .and_modify(|known| {
                        if known.as_ref() != Some(&target) {
                            *known = None;
                        }
                    })
                    .or_insert(Some(target));
                binding
            } else {
                // A glob has no single binding name. Identify its source module
                // so adding self:: to the path retains the same declaration.
                let path = if absolute {
                    format!("::{}", target.join("::"))
                } else {
                    if let Some(root) = target.first_mut() {
                        "crate".clone_into(root);
                    }
                    target.join("::")
                };
                format!("{{{path}::*}}")
            };
            emit(name, span, &item.vis);
        });
    }
    aliases
}

fn use_bindings(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    emit: &mut impl FnMut(Option<String>, &[String], Span),
) {
    let mut leaf = |source: &syn::Ident, alias: &syn::Ident| {
        if alias == "_" {
            return;
        }
        let append = source != "self";
        if append {
            prefix.push(source.to_string());
        }
        let binding = if alias == "self" {
            prefix.last().cloned()
        } else {
            Some(alias.unraw().to_string())
        };
        if let Some(name) = binding {
            emit(Some(name), prefix, alias.span());
        }
        if append {
            prefix.pop();
        }
    };
    match tree {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            use_bindings(&path.tree, prefix, emit);
            prefix.pop();
        }
        UseTree::Group(group) => {
            for child in &group.items {
                use_bindings(child, prefix, emit);
            }
        }
        UseTree::Glob(glob) => emit(None, prefix, glob.star_token.span),
        UseTree::Name(name) => leaf(&name.ident, &name.ident),
        UseTree::Rename(rename) => leaf(&rename.ident, &rename.rename),
    }
}

/// An inherent impl on a module type is visible even if written in a block.
/// Types declared inside the block itself have no module-level path.
struct InherentImpls<'module, 'ast> {
    module: &'module [String],
    aliases: Vec<Imports>,
    found: Vec<(String, &'ast [ImplItem])>,
    locals: Vec<&'ast syn::Ident>,
}

fn type_name(item: &Item) -> Option<&syn::Ident> {
    match item {
        Item::Struct(item) => Some(&item.ident),
        Item::Enum(item) => Some(&item.ident),
        Item::Union(item) => Some(&item.ident),
        Item::Type(item) => Some(&item.ident),
        Item::Trait(item) => Some(&item.ident),
        Item::TraitAlias(item) => Some(&item.ident),
        Item::Mod(item) => Some(&item.ident),
        _ => None,
    }
}

impl<'ast> Visit<'ast> for InherentImpls<'_, 'ast> {
    fn visit_item_mod(&mut self, _: &'ast syn::ItemMod) {
        // Scanner visits child modules with their own paths and imports.
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let count = self.locals.len();
        let items = block.stmts.iter().filter_map(|stmt| match stmt {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        self.locals.extend(items.clone().filter_map(type_name));
        self.aliases.push(imports(self.module, items, |_, _, _| {}));
        visit::visit_block(self, block);
        self.aliases.pop();
        self.locals.truncate(count);
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if item.trait_.is_none()
            && let Some(path) = inherent_path(&item.self_ty)
            && let Some(first) = path.segments.first()
            && !self.locals.contains(&&first.ident)
        {
            let first = first.ident.unraw().to_string();
            let alias = self
                .aliases
                .iter()
                .rev()
                .find_map(|scope| scope.get(&first));
            let owner = match alias {
                Some(Some(target)) => target
                    .iter()
                    .cloned()
                    .chain(
                        path.segments
                            .iter()
                            .skip(1)
                            .map(|s| s.ident.unraw().to_string()),
                    )
                    .collect(),
                _ => resolve(
                    self.module,
                    path.segments.iter().map(|s| s.ident.to_string()),
                ),
            };
            self.found.push((owner.join("::"), &item.items));
        }
        visit::visit_item_impl(self, item);
    }
}

fn inherent_path(ty: &Type) -> Option<&syn::Path> {
    match ty {
        Type::Path(ty) => Some(&ty.path),
        Type::Paren(ty) => inherent_path(&ty.elem),
        Type::Group(ty) => inherent_path(&ty.elem),
        Type::TraitObject(ty) => ty.bounds.iter().find_map(|bound| match bound {
            syn::TypeParamBound::Trait(t) => Some(&t.path),
            _ => None,
        }),
        _ => None,
    }
}

struct ModuleFile {
    path: PathBuf,
    directory: PathBuf,
    module: Vec<String>,
}

impl ModuleFile {
    fn scan(
        &self,
        files: &Files,
        visited: &mut BTreeSet<PathBuf>,
        declarations: &mut Declarations,
    ) -> io::Result<()> {
        let Some(source) = files.get(&self.path) else {
            return Ok(());
        };
        let parsed = syn::parse_file(source).map_err(|error| {
            io::Error::other(format!(
                "{}:{}: {error}",
                one_line(&self.path.to_string_lossy()),
                error.span().start().line
            ))
        })?;
        visited.insert(self.path.clone());
        let mut scanner = Scanner {
            file: &self.path,
            declarations,
            external_modules: BTreeSet::new(),
        };
        scanner.items(&self.module, &parsed.items);
        for child in scanner.external_modules {
            let directory = self
                .directory
                .join(child.iter().skip(self.module.len()).collect::<PathBuf>());
            for path in [directory.with_extension("rs"), directory.join("mod.rs")] {
                if files.contains_key(&path) {
                    Self {
                        path,
                        directory: directory.clone(),
                        module: child.clone(),
                    }
                    .scan(files, visited, declarations)?;
                }
            }
        }
        Ok(())
    }
}

fn member<'a>(members: &'a Members, path: &'a Path) -> Option<(&'a Path, &'a str, &'a Path)> {
    let (dir, name) = path
        .ancestors()
        .find_map(|dir| Some((dir, members.get(dir)?)))?;
    let relative = path.strip_prefix(dir).ok()?;
    (!relative.starts_with("tests")).then_some((dir, name, relative))
}

fn declarations(snapshot: &Snapshot) -> io::Result<Declarations> {
    let files = &snapshot.files;
    let mut roots = Vec::new();
    let mut standalone = Vec::new();
    for path in files.keys() {
        let Some((dir, crate_name, relative)) = member(&snapshot.members, path) else {
            continue;
        };
        let parent = path.parent().unwrap_or(dir);
        if let Some(name) = snapshot.roots.get(path) {
            roots.push(ModuleFile {
                path: path.clone(),
                directory: parent.into(),
                module: vec![name.clone()],
            });
        } else {
            // Even an untracked file without a mod declaration belongs in the report.
            let relative = relative
                .strip_prefix("src")
                .unwrap_or(relative)
                .with_extension("");
            let mut module = vec![crate_name.into()];
            let (parts, directory) = if relative.file_name().is_some_and(|name| name == "mod") {
                (relative.parent().unwrap_or(&relative), parent.into())
            } else {
                (relative.as_path(), path.with_extension(""))
            };
            module.extend(parts.iter().map(|part| part.to_string_lossy().into_owned()));
            standalone.push(ModuleFile {
                path: path.clone(),
                directory,
                module,
            });
        }
    }
    let mut declarations = Declarations::new();
    let mut visited = BTreeSet::new();
    for file in roots {
        file.scan(files, &mut visited, &mut declarations)?;
    }
    for file in standalone {
        if !visited.contains(&file.path) {
            file.scan(files, &mut visited, &mut declarations)?;
        }
    }
    Ok(declarations)
}

fn one_line(s: &str) -> String {
    let mut text = String::new();
    for ch in s.chars() {
        if ch.is_control() {
            text.extend(ch.escape_default());
        } else {
            text.push(ch);
        }
    }
    text
}

/// A use declaration does not say which namespace it imports. Where either
/// snapshot declares the binding in just one namespace, match it there.
fn align_imports(base: &mut Declarations, current: &mut Declarations) {
    let imports: BTreeSet<_> = base
        .keys()
        .chain(current.keys())
        .filter(|(_, namespace)| *namespace == Namespace::Import)
        .cloned()
        .collect();
    for import in imports {
        let (with_import, other) = match (base.contains_key(&import), current.contains_key(&import))
        {
            (true, false) => (&mut *base, &*current),
            (false, true) => (&mut *current, &*base),
            _ => continue,
        };
        let mut candidates = [Namespace::Type, Namespace::Value]
            .into_iter()
            .map(|ns| (import.0.clone(), ns))
            .filter(|key| other.contains_key(key) && !with_import.contains_key(key));
        if let (Some(key), None) = (candidates.next(), candidates.next())
            && let Some(binding) = with_import.remove(&import)
        {
            with_import.insert(key, binding);
        }
    }
}

fn report(base: &Snapshot, worktree: &Snapshot) -> io::Result<String> {
    let mut current = declarations(worktree)?;
    let mut base = declarations(base)?;
    align_imports(&mut base, &mut current);
    let mut new = Vec::new();
    let mut widened = Vec::new();
    for (key, current) in current {
        let previous = base.get(&key);
        let (name, _) = key;
        if wider(
            &current.scope,
            previous.map_or(&current.module, |old| &old.scope),
        ) {
            let (group, before) = match previous {
                None => (&mut new, "—"),
                Some(old) => (&mut widened, old.spelling.as_str()),
            };
            group.push((
                current.file,
                current.line,
                format!("{name}  {before} → {}", current.spelling),
            ));
        }
    }
    let mut lines = Vec::new();
    for (heading, mut entries) in [("New items:", new), ("Widened items:", widened)] {
        if !entries.is_empty() {
            entries.sort();
            lines.push(heading.into());
            lines.extend(entries.into_iter().map(|(file, line, change)| {
                one_line(&format!("  {}:{line} {change}", file.display()))
            }));
        }
    }
    if lines.is_empty() {
        lines.push("No visibility expansions.".into());
    }
    Ok(lines.join("\n"))
}

fn read_sources(root: &Path, members: &Members, paths: &[u8]) -> io::Result<Files> {
    let mut files = Files::new();
    for bytes in paths.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        let path = Path::new(OsStr::from_bytes(bytes));
        if path.extension().is_none_or(|ext| ext != "rs") || member(members, path).is_none() {
            continue;
        }
        match fs::read_to_string(root.join(path)) {
            Ok(source) => {
                files.insert(path.into(), source);
            }
            // ls-files also lists tracked files deleted from the working tree.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::NotADirectory
                        | io::ErrorKind::IsADirectory
                ) => {}
            Err(error) => {
                return Err(io::Error::other(format!(
                    "{}: {error}",
                    one_line(&path.to_string_lossy())
                )));
            }
        }
    }
    Ok(files)
}

#[derive(Default)]
struct Snapshot {
    roots: BTreeMap<PathBuf, String>,
    members: Members,
    files: Files,
}

impl Snapshot {
    fn read(root: &Path, paths: &[u8]) -> io::Result<Self> {
        let packages = packages(root).ok_or_else(|| {
            io::Error::other(format!(
                "cargo metadata failed in {}",
                one_line(&root.to_string_lossy())
            ))
        })?;
        let mut members = Members::new();
        let mut roots = BTreeMap::new();
        for package in packages {
            let dir = package.dir.strip_prefix(root).map_err(io::Error::other)?;
            let crate_name = package.name.replace('-', "_");
            let mut default_root = None;
            for target in package.targets {
                let name = match target.kind.as_str() {
                    "test" => continue,
                    "custom-build" => format!("{crate_name}[build]"),
                    "bin" if target.name == package.name => {
                        let bin = format!("{crate_name}[bin]");
                        default_root.get_or_insert_with(|| bin.clone());
                        bin
                    }
                    "bin" | "example" | "bench" => {
                        format!("{crate_name}[{}={}]", target.kind, target.name)
                    }
                    _ => {
                        let lib = if target.name == crate_name {
                            crate_name.clone()
                        } else {
                            format!("{crate_name}[lib={}]", target.name)
                        };
                        default_root = Some(lib.clone());
                        lib
                    }
                };
                roots.insert(
                    target
                        .source
                        .strip_prefix(root)
                        .map_err(io::Error::other)?
                        .into(),
                    name,
                );
            }
            members.insert(dir.into(), default_root.unwrap_or(crate_name));
        }
        let files = read_sources(root, &members, paths)?;
        Ok(Self {
            roots,
            members,
            files,
        })
    }

    fn at(root: &Path, commit: &str) -> io::Result<Self> {
        // Export the tree in bulk through a private index. Cargo then reads this
        // revision's manifests and linked source files without touching the worktree.
        let temp = tempfile::tempdir()?;
        let index = temp.path().join("index");
        let dir = temp.path().canonicalize()?.join("workspace");
        fs::create_dir(&dir)?;
        let dest = dir
            .to_str()
            .ok_or_else(|| io::Error::other("non-UTF-8 temporary directory"))?;
        git_with_index(
            root,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "read-tree",
                "--no-sparse-checkout",
                commit,
            ],
            Some(&index),
        )?;
        git_with_index(
            root,
            &["checkout-index", "--all", &format!("--prefix={dest}/")],
            Some(&index),
        )?;
        if !dir.join("Cargo.toml").exists() {
            return Ok(Self::default());
        }
        Self::read(
            &dir,
            &git(root, &["ls-tree", "-rz", "--name-only", commit])?,
        )
    }
}

fn report_since(base: &str) -> io::Result<String> {
    let cwd = std::env::current_dir()?;
    let path = git(&cwd, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(OsStr::from_bytes(path.strip_suffix(b"\n").unwrap_or(&path)));
    let commit = merge_base(root, base)?;
    let base = Snapshot::at(root, &commit)?;
    let paths = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
            "-z",
            "--",
            "*.rs",
        ],
    )?;
    let current = Snapshot::read(root, &paths)?;
    report(&base, &current)
}

pub(super) fn run(base: &str) -> io::Result<()> {
    let text =
        report_since(base).map_err(|error| io::Error::other(one_line(&error.to_string())))?;
    writeln!(io::stdout().lock(), "{text}")
}

#[cfg(test)]
mod tests;
