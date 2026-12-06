//! Changes to the project's sources, prepared in memory and written only
//! when all of them are valid: a command that fails leaves the project as
//! it was.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Process;

use crate::{MakeError, Report};

/// The files a command creates and updates, relative to the project.
pub(crate) struct Changes {
    project: PathBuf,
    files: Vec<Change>,
}

struct Change {
    path: String,
    content: String,
    created: bool,
    /// Formatted with rustfmt once written. Never a `mod.rs`: rustfmt
    /// formats the modules a file declares too.
    format: bool,
}

impl Changes {
    pub(crate) fn new(project: &Path) -> Self {
        Self {
            project: project.to_owned(),
            files: Vec::new(),
        }
    }

    pub(crate) fn create(&mut self, path: &str, content: String) -> Result<(), MakeError> {
        if self.project.join(path).exists() || self.files.iter().any(|c| c.path == path) {
            return Err(MakeError::Exists(path.to_owned()));
        }
        self.files.push(Change {
            path: path.to_owned(),
            content,
            created: true,
            format: true,
        });
        Ok(())
    }

    /// Adds `pub mod` and `pub use` lines to the module file `path`.
    pub(crate) fn declare(&mut self, path: &str, lines: &[String]) -> Result<(), MakeError> {
        self.update(path, |source| Ok(insert_declarations(source, lines)))
    }

    /// Adds `handler` to the `routes![...]` list of `path`.
    pub(crate) fn route(&mut self, path: &str, handler: &str) -> Result<(), MakeError> {
        self.update(path, |source| add_route(source, handler))
    }

    /// Changes the file `path` of the project, as an earlier change of this
    /// command left it if there is one.
    pub(crate) fn update(
        &mut self,
        path: &str,
        change: impl FnOnce(&str) -> Result<String, MakeError>,
    ) -> Result<(), MakeError> {
        if let Some(pending) = self.files.iter_mut().find(|c| c.path == path) {
            pending.content = change(&pending.content)?;
            return Ok(());
        }
        let content = change(&self.read(path)?)?;
        self.files.push(Change {
            path: path.to_owned(),
            content,
            created: false,
            format: !path.ends_with("mod.rs"),
        });
        Ok(())
    }

    /// The file `path` as this command left it so far.
    pub(crate) fn current(&self, path: &str) -> Result<String, MakeError> {
        match self.files.iter().find(|c| c.path == path) {
            Some(pending) => Ok(pending.content.clone()),
            None => self.read(path),
        }
    }

    fn read(&self, path: &str) -> Result<String, MakeError> {
        let full = self.project.join(path);
        if !full.is_file() {
            return Err(MakeError::Missing(path.to_owned()));
        }
        fs::read_to_string(&full).map_err(|source| MakeError::Io {
            path: path.to_owned(),
            source,
        })
    }

    /// Writes every file, then runs rustfmt on those it formats.
    pub(crate) fn write(self, next: String) -> Result<Report, MakeError> {
        for change in &self.files {
            fs::write(self.project.join(&change.path), &change.content).map_err(|source| {
                MakeError::Io {
                    path: change.path.clone(),
                    source,
                }
            })?;
        }
        let formatted: Vec<PathBuf> = self
            .files
            .iter()
            .filter(|change| change.format)
            .map(|change| self.project.join(&change.path))
            .collect();
        format(&formatted);
        let (created, updated) = self.files.into_iter().partition::<Vec<_>, _>(|c| c.created);
        Ok(Report {
            created: created.into_iter().map(|change| change.path).collect(),
            updated: updated.into_iter().map(|change| change.path).collect(),
            next,
        })
    }
}

/// Runs rustfmt on `files` if it is installed; without it, they keep the
/// layout of their template.
fn format(files: &[PathBuf]) {
    if files.is_empty() {
        return;
    }
    let _ = Process::new("rustfmt")
        .args(["--edition", "2024"])
        .args(files)
        .status();
}

/// Puts each of `lines` (a `pub mod` or a `pub use`) among the module's
/// lines of the same kind, at the place `cargo fmt` sorts it to; after its
/// last declaration if it has none of that kind, or after its leading `//!`
/// documentation if it has no declaration.
pub(crate) fn insert_declarations(source: &str, lines: &[String]) -> String {
    let mut all: Vec<String> = source.lines().map(str::to_owned).collect();
    for line in lines {
        let kind = if line.starts_with("pub mod ") {
            "pub mod "
        } else {
            "pub use "
        };
        if let Some(last) = all.iter().rposition(|l| l.starts_with(kind)) {
            let first = all[..=last]
                .iter()
                .rposition(|l| !l.starts_with(kind))
                .map_or(0, |i| i + 1);
            let at = (first..=last)
                .find(|&i| all[i].as_str() > line.as_str())
                .unwrap_or(last + 1);
            all.insert(at, line.clone());
        } else if let Some(last) = all
            .iter()
            .rposition(|l| l.starts_with("pub mod ") || l.starts_with("pub use "))
        {
            all.insert(last + 1, line.clone());
        } else {
            let docs = all.iter().take_while(|l| l.starts_with("//!")).count();
            let mut block = Vec::new();
            if docs > 0 {
                block.push(String::new());
            }
            block.push(line.clone());
            if all.get(docs).is_some_and(|l| !l.is_empty()) {
                block.push(String::new());
            }
            all.splice(docs..docs, block);
        }
    }
    all.join("\n") + "\n"
}

/// Appends `handler` to the `routes![...]` list.
pub(crate) fn add_route(source: &str, handler: &str) -> Result<String, MakeError> {
    let start = source.find("routes![").ok_or(MakeError::NoRouteList)? + "routes![".len();
    let end = start + source[start..].find(']').ok_or(MakeError::NoRouteList)?;
    let list = source[start..end].trim_end().trim_end_matches(',');
    if list.split(',').any(|route| route.trim() == handler) {
        return Err(MakeError::AlreadyRouted(handler.to_owned()));
    }
    let separator = if list.trim().is_empty() { "" } else { ", " };
    Ok(format!(
        "{}{list}{separator}{handler}{}",
        &source[..start],
        &source[end..]
    ))
}

/// The span of the block opened by `header` (`pub struct Book {`), from
/// the header to its closing brace at the start of a line.
fn block(source: &str, header: &str) -> Result<(usize, usize), MakeError> {
    let start = source
        .find(header)
        .ok_or_else(|| MakeError::Missing(format!("`{}`", header.trim_end_matches(" {"))))?;
    let close = start
        + source[start..]
            .find("\n}")
            .ok_or_else(|| MakeError::Missing(format!("the end of `{header}`")))?;
    Ok((start, close))
}

/// The type of `field` in `pub struct <name> { ... }`, if it has one.
pub(crate) fn field_type(source: &str, name: &str, field: &str) -> Option<String> {
    let (start, close) = block(source, &format!("pub struct {name} {{")).ok()?;
    source[start..close].lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("pub ").unwrap_or(line);
        line.strip_prefix(field)?
            .trim_start()
            .strip_prefix(':')
            .map(|ty| ty.trim().trim_end_matches(',').trim().to_owned())
    })
}

/// Whether `source` has a `fn <name>(`.
pub(crate) fn has_method(source: &str, name: &str) -> bool {
    source.contains(&format!("fn {name}("))
}

/// Adds `field` (lines, indented) at the end of `pub struct <name> {`.
pub(crate) fn add_struct_field(source: &str, name: &str, field: &str) -> Result<String, MakeError> {
    let (_, close) = block(source, &format!("pub struct {name} {{"))?;
    Ok(format!(
        "{}\n{}{}",
        &source[..close],
        field.trim_end_matches('\n'),
        &source[close..]
    ))
}

/// Adds `method` to `impl <name> {`: before its private `fn rows`, where a
/// generated repository has it, or else at its end.
pub(crate) fn add_impl_method(source: &str, name: &str, method: &str) -> Result<String, MakeError> {
    let (start, close) = block(source, &format!("impl {name} {{"))?;
    let method = method.trim_matches('\n');
    if let Some(rows) = source[start..close].find("\n    fn rows(") {
        let at = start + rows;
        return Ok(format!("{}\n{method}\n{}", &source[..at], &source[at..]));
    }
    Ok(format!(
        "{}\n\n{method}{}",
        &source[..close],
        &source[close..]
    ))
}

/// An item of a block, with the `///` and `#[...]` lines above it: a field
/// of a struct or a method of an impl, at the block's indentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The field's or the method's name.
    pub(crate) name: String,
    /// The field's type; empty for a method.
    pub(crate) ty: String,
    /// Its `///` lines, trimmed.
    pub(crate) docs: Vec<String>,
    /// The span of its lines in the source, newlines included.
    start: usize,
    end: usize,
    /// Its lines, docs included.
    pub(crate) text: String,
}

/// The lines of `source[start..end]`, with their offsets.
fn lines_at(source: &str, start: usize, end: usize) -> Vec<(usize, &str)> {
    let mut at = start;
    source[start..end]
        .split_inclusive('\n')
        .map(|line| {
            let here = at;
            at += line.len();
            (here, line)
        })
        .collect()
}

/// The fields of `pub struct <name> { ... }`, `id` included.
pub(crate) fn struct_fields(source: &str, name: &str) -> Vec<Item> {
    items(source, &format!("pub struct {name} {{"), |line| {
        let line = line.strip_prefix("pub ").unwrap_or(line);
        let (field, ty) = line.split_once(':')?;
        let field = field.trim();
        let valid =
            !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        valid.then(|| {
            (
                field.to_owned(),
                ty.trim().trim_end_matches(',').trim().to_owned(),
                false,
            )
        })
    })
}

/// The methods of `impl <name> { ... }`.
pub(crate) fn impl_methods(source: &str, name: &str) -> Vec<Item> {
    items(source, &format!("impl {name} {{"), |line| {
        let rest = line.strip_prefix("pub ").unwrap_or(line);
        let rest = rest.strip_prefix("fn ")?;
        let end = rest.find(['(', '<'])?;
        Some((rest[..end].to_owned(), String::new(), true))
    })
}

/// The items of the block opened by `header`, an item being a line at four
/// spaces that `parse` reads as a name and a type, and for a method its
/// body up to the `}` at four spaces.
fn items(
    source: &str,
    header: &str,
    parse: impl Fn(&str) -> Option<(String, String, bool)>,
) -> Vec<Item> {
    let Ok((start, close)) = block(source, header) else {
        return Vec::new();
    };
    let lines = lines_at(source, start, close + 1);
    let mut found = Vec::new();
    let mut i = 1;
    while i < lines.len() {
        let line = lines[i].1;
        let content = line.trim_end();
        let indented = content.strip_prefix("    ").filter(|l| !l.starts_with(' '));
        let parsed = indented
            .filter(|l| !l.starts_with("///") && !l.starts_with("#[") && !l.starts_with("//"))
            .and_then(&parse);
        let Some((name, ty, body)) = parsed else {
            i += 1;
            continue;
        };
        let mut first = i;
        while first > 1 {
            let above = lines[first - 1].1.trim_end();
            if above.starts_with("    ///") || above.starts_with("    #[") {
                first -= 1;
            } else {
                break;
            }
        }
        let mut last = i;
        if body && !content.ends_with('}') {
            while last + 1 < lines.len() && lines[last].1.trim_end() != "    }" {
                last += 1;
            }
        }
        let (start, end) = (lines[first].0, lines[last].0 + lines[last].1.len());
        found.push(Item {
            name,
            ty,
            docs: lines[first..i]
                .iter()
                .map(|(_, l)| l.trim().to_owned())
                .filter(|l| l.starts_with("///"))
                .collect(),
            start,
            end,
            text: source[start..end].to_owned(),
        });
        i = last + 1;
    }
    found
}

/// Removes `item` from `source`, with a blank line next to it: the one
/// after, or else the one before.
pub(crate) fn remove_item(source: &str, item: &Item) -> String {
    let (mut start, mut end) = (item.start, item.end);
    if source[end..].starts_with('\n') {
        end += 1;
    } else if source[..start].ends_with("\n\n") {
        start -= 1;
    }
    format!("{}{}", &source[..start], &source[end..])
}

/// Removes from the repository `repository` (`AuthorRepository`) the
/// repository of `held` it holds, if no method uses it anymore, and the
/// imports that only it used.
pub(crate) fn release(source: &str, repository: &str, held: &str, held_snake: &str) -> String {
    let field = format!("{held_snake}_repository");
    if source.contains(&format!("self.{field}.")) {
        return source.to_owned();
    }
    let mut source = source.to_owned();
    if let Some(item) = struct_fields(&source, repository)
        .into_iter()
        .find(|item| item.name == field)
    {
        source = remove_item(&source, &item);
    }
    for (line, ident) in [
        (
            format!("use crate::repository::{held}Repository;"),
            format!("{held}Repository"),
        ),
        (format!("use crate::entity::{held};"), held.to_owned()),
    ] {
        let without: String = source
            .lines()
            .filter(|l| l.trim() != line)
            .map(|l| format!("{l}\n"))
            .collect();
        if !uses_ident(&without, &ident) {
            source = without;
        }
    }
    if !uses_ident(
        &source
            .lines()
            .filter(|l| !l.starts_with("use std::sync"))
            .collect::<Vec<_>>()
            .join("\n"),
        "Arc",
    ) {
        source = source
            .lines()
            .filter(|l| l.trim() != "use std::sync::Arc;")
            .map(|l| {
                if l.starts_with("use std::sync::{") {
                    format!("{}\n", l.replace("Arc, ", "").replace(", Arc}", "}"))
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
    }
    source
}

/// Whether `source` names `ident`, as a whole word.
fn uses_ident(source: &str, ident: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    source.match_indices(ident).any(|(at, _)| {
        let before = source[..at].chars().next_back();
        let after = source[at + ident.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

/// Adds the line `use` (`use crate::entity::Book;`) unless it is there:
/// after the last `use` of the same root (`std`, `crate`, ...), or of any
/// root if none; `rustfmt` sorts it among its group.
pub(crate) fn add_use(source: &str, line: &str) -> String {
    if source.lines().any(|l| l.trim() == line) {
        return source.to_owned();
    }
    let root = line
        .trim_start_matches("use ")
        .split("::")
        .next()
        .unwrap_or_default();
    let mut lines: Vec<&str> = source.lines().collect();
    let same_root = lines
        .iter()
        .rposition(|l| l.starts_with(&format!("use {root}::")));
    let at = same_root
        .or_else(|| lines.iter().rposition(|l| l.starts_with("use ")))
        .map_or(0, |last| last + 1);
    lines.insert(at, line);
    lines.join("\n") + "\n"
}

/// Imports `Arc` unless a `use std::sync` line has it.
pub(crate) fn add_arc(source: &str) -> String {
    let has_arc = source
        .lines()
        .any(|l| l.starts_with("use std::sync") && l.contains("Arc"));
    if has_arc {
        source.to_owned()
    } else {
        add_use(source, "use std::sync::Arc;")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn a_declaration_is_sorted_among_its_kind() {
        let source = "pub mod a;\npub mod c;\n\npub use c::C;\n\nstruct S;\n";
        assert_eq!(
            insert_declarations(source, &lines(&["pub mod b;", "pub use b::B;"])),
            "pub mod a;\npub mod b;\npub mod c;\n\npub use b::B;\npub use c::C;\n\nstruct S;\n"
        );
    }

    #[test]
    fn a_first_declaration_of_its_kind_follows_the_others() {
        assert_eq!(
            insert_declarations("pub mod a;\n\nstruct S;\n", &lines(&["pub use a::A;"])),
            "pub mod a;\npub use a::A;\n\nstruct S;\n"
        );
    }

    #[test]
    fn a_first_declaration_follows_the_module_docs() {
        assert_eq!(
            insert_declarations("//! Doc.\n", &lines(&["pub mod a;"])),
            "//! Doc.\n\npub mod a;\n"
        );
        assert_eq!(
            insert_declarations("//! Doc.\n\nuse x;\n", &lines(&["pub mod a;"])),
            "//! Doc.\n\npub mod a;\n\nuse x;\n"
        );
    }

    #[test]
    fn a_route_is_appended_to_the_list() {
        assert_eq!(
            add_route("routes![a::b]", "c::d").unwrap(),
            "routes![a::b, c::d]"
        );
        assert_eq!(
            add_route("routes![\n    a::b,\n]", "c::d").unwrap(),
            "routes![\n    a::b, c::d]"
        );
        assert_eq!(add_route("routes![]", "c::d").unwrap(), "routes![c::d]");
    }

    #[test]
    fn a_struct_gets_a_field_and_an_impl_a_method() {
        let entity = "/// Doc.\npub struct Book {\n    pub id: u64,\n}\n";
        let entity = add_struct_field(entity, "Book", "    pub author_id: Option<u64>,\n").unwrap();
        assert_eq!(
            entity,
            "/// Doc.\npub struct Book {\n    pub id: u64,\n    pub author_id: Option<u64>,\n}\n"
        );
        assert_eq!(
            field_type(&entity, "Book", "author_id").as_deref(),
            Some("Option<u64>")
        );
        assert_eq!(field_type(&entity, "Book", "author"), None);
        assert_eq!(
            add_struct_field(&entity, "Author", ""),
            Err(MakeError::Missing("`pub struct Author`".to_owned()))
        );

        let repository = "impl R {\n    pub fn a(&self) {}\n\n    fn rows(&self) {}\n}\n";
        assert_eq!(
            add_impl_method(repository, "R", "\n    pub fn f(&self) {}\n").unwrap(),
            "impl R {\n    pub fn a(&self) {}\n\n    pub fn f(&self) {}\n\n    fn rows(&self) {}\n}\n"
        );
        assert_eq!(
            add_impl_method(
                "impl R {\n    pub fn a(&self) {}\n}\n",
                "R",
                "    pub fn f(&self) {}"
            )
            .unwrap(),
            "impl R {\n    pub fn a(&self) {}\n\n    pub fn f(&self) {}\n}\n"
        );
        assert!(has_method(repository, "a") && !has_method(repository, "f"));
    }

    #[test]
    fn a_use_is_added_once() {
        let source = "use std::sync::{Mutex, PoisonError};\n\nuse crate::entity::A;\n\nstruct S;\n";
        let source = add_use(&add_arc(source), "use crate::entity::B;");
        assert_eq!(
            source,
            "use std::sync::{Mutex, PoisonError};\nuse std::sync::Arc;\n\nuse crate::entity::A;\nuse crate::entity::B;\n\nstruct S;\n"
        );
        assert_eq!(add_arc(&source), source);
        assert_eq!(add_use(&source, "use crate::entity::B;"), source);
    }

    #[test]
    fn a_route_is_listed_once() {
        assert_eq!(
            add_route("routes![c::d]", "c::d"),
            Err(MakeError::AlreadyRouted("c::d".to_owned()))
        );
        assert_eq!(
            add_route("fn routes() {}", "c::d"),
            Err(MakeError::NoRouteList)
        );
    }
}
