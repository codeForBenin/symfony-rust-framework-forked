//! The properties of an entity `make:entity` made, read back from its
//! sources, so that the command can add to it and remove what it wrote:
//!
//! - a field, `title: String`;
//! - a relation the entity keeps, recognized by the doc of its field
//!   (`/// The id of its `Author`: a ManyToOne.`), with the queries of its
//!   repository reading that field and the other-side methods calling them;
//! - the other side of a relation another entity keeps (a `OneToMany`, or
//!   the `find_books` of a `ManyToOne` of `Book`): a method of the
//!   repository going through the repository it holds.

use crate::MakeError;
use crate::naming::{Names, singular};
use crate::relation::RelationKind;
use crate::source::{Changes, Item, impl_methods, release, remove_item, struct_fields};

/// The methods every generated repository has: not properties.
const BASE_METHODS: &[&str] = &["find", "find_all", "next_id", "save", "remove", "rows"];

/// A property of an existing entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Existing {
    /// A field with no relation, `title: String`.
    Field { name: String, ty: String },
    /// A relation kept in a field of the entity: `author_id` for `author`.
    Relation {
        name: String,
        field: String,
        kind: RelationKind,
        target: String,
    },
    /// A method of the repository giving the entities on the other side.
    OtherSide {
        name: String,
        method: String,
        /// The entity whose repository it goes through; `None` for the
        /// entity itself.
        through: Option<String>,
    },
}

impl Existing {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Field { name, .. }
            | Self::Relation { name, .. }
            | Self::OtherSide { name, .. } => name,
        }
    }

    /// Whether `input` names it: its name, or for a relation the name of
    /// its field (`author_id`) or the plural it may have been given
    /// (`tags` for `tag_ids`).
    pub(crate) fn matches(&self, input: &str) -> bool {
        match self {
            Self::Relation { name, field, .. } => {
                input == name || input == field || singular(input) == *name
            }
            _ => input == self.name(),
        }
    }

    /// `title: String`, `author: a ManyToOne to Author, in author_id`.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Field { name, ty } => format!("{name}: {ty}"),
            Self::Relation {
                name,
                field,
                kind,
                target,
            } => format!("{name}: a {} to {target}, in {field}", kind.name()),
            Self::OtherSide {
                name,
                method,
                through: Some(through),
            } => format!("{name}: the {through} entities, from {method}"),
            Self::OtherSide { name, method, .. } => format!("{name}: from {method}"),
        }
    }
}

/// The properties of the entity `names` in its source `entity` and the
/// source `repository` of its repository, if there is one.
pub(crate) fn properties(entity: &str, repository: Option<&str>, names: &Names) -> Vec<Existing> {
    let mut found: Vec<Existing> = struct_fields(entity, &names.pascal)
        .into_iter()
        .filter(|field| field.name != "id")
        .map(|field| match relation_doc(&field.docs) {
            Some((target, kind)) => Existing::Relation {
                name: field
                    .name
                    .strip_suffix("_ids")
                    .or_else(|| field.name.strip_suffix("_id"))
                    .unwrap_or(&field.name)
                    .to_owned(),
                field: field.name,
                kind,
                target,
            },
            None => Existing::Field {
                name: field.name,
                ty: field.ty,
            },
        })
        .collect();
    let repository_type = format!("{}Repository", names.pascal);
    for method in impl_methods(repository.unwrap_or_default(), &repository_type) {
        if BASE_METHODS.contains(&method.name.as_str()) || method.text.contains("entity.") {
            continue;
        }
        let Some(name) = method.name.strip_prefix("find_") else {
            continue;
        };
        let through = held_call(&method.text).map(|(snake, _)| snake);
        if through.is_none() && !method.text.contains("self.find_") {
            continue;
        }
        found.push(Existing::OtherSide {
            name: name.to_owned(),
            method: format!("{repository_type}::{}", method.name),
            through: through.map(|snake| Names::parse(&snake).map_or(snake, |n| n.pascal)),
        });
    }
    found
}

/// The target and kind a field's doc gives: `/// The ids of its `Tag`: a
/// ManyToMany.`, `/// The id of its `Post`, of which it is one of the
/// `comments`.` (a `ManyToOne` kept for a `OneToMany`) or `/// The id of its
/// parent `Post`.`.
fn relation_doc(docs: &[String]) -> Option<(String, RelationKind)> {
    docs.iter().find_map(|doc| {
        let rest = doc
            .strip_prefix("/// The ids of its ")
            .or_else(|| doc.strip_prefix("/// The id of its "))?;
        let rest = rest.strip_prefix("parent ").unwrap_or(rest);
        let rest = rest.strip_prefix('`')?;
        let (target, rest) = rest.split_once('`')?;
        let kind = rest
            .strip_prefix(": a ")
            .and_then(|kind| RelationKind::parse(kind.trim_end_matches('.')))
            .unwrap_or(RelationKind::ManyToOne);
        Some((target.to_owned(), kind))
    })
}

/// The repository a method calls (`self.book_repository.find_by_author(`):
/// its field without `_repository`, and the method.
fn held_call(text: &str) -> Option<(String, String)> {
    let at = text.find("self.")? + "self.".len();
    let rest = &text[at..];
    let (field, rest) = rest.split_once('.')?;
    let held = field.strip_suffix("_repository")?;
    let method = rest.split('(').next()?;
    Some((held.to_owned(), method.to_owned()))
}

/// Removes `property` from the entity `names` and what was generated for
/// it; a line for the report.
pub(crate) fn remove(
    changes: &mut Changes,
    names: &Names,
    property: &Existing,
) -> Result<String, MakeError> {
    let (snake, pascal) = (&names.snake, &names.pascal);
    let entity_file = format!("src/Entity/{snake}.rs");
    let repository_file = format!("src/Repository/{snake}_repository.rs");
    let repository = format!("{pascal}Repository");
    match property {
        Existing::Field { name, .. } => {
            remove_field(changes, &entity_file, pascal, name)?;
            Ok(format!(
                "removed: {pascal}.{name}; take it out where a {pascal} is built or read."
            ))
        }
        Existing::Relation {
            name,
            field,
            target,
            kind,
        } => {
            remove_field(changes, &entity_file, pascal, field)?;
            let mut removed = Vec::new();
            if exists(changes, &repository_file) {
                changes.update(&repository_file, |source| {
                    let (source, gone) = remove_methods(source, &repository, |method| {
                        method.text.contains(&format!("entity.{field}"))
                    });
                    removed = gone;
                    // A OneToMany of the entity to itself goes through
                    // those queries.
                    let (source, gone) = remove_methods(&source, &repository, |method| {
                        removed
                            .iter()
                            .any(|query| method.text.contains(&format!("self.{query}(")))
                    });
                    removed.extend(gone);
                    Ok(source)
                })?;
            }
            let target = Names::parse(target)?;
            let target_file = format!("src/Repository/{}_repository.rs", target.snake);
            if target.pascal != *pascal && exists(changes, &target_file) {
                let target_repository = format!("{}Repository", target.pascal);
                let held = format!("self.{snake}_repository.");
                changes.update(&target_file, |source| {
                    let (source, gone) = remove_methods(source, &target_repository, |method| {
                        removed
                            .iter()
                            .any(|query| method.text.contains(&format!("{held}{query}(")))
                    });
                    removed.extend(gone.iter().map(|m| format!("{target_repository}::{m}")));
                    Ok(release(&source, &target_repository, pascal, snake))
                })?;
            }
            let mut line = format!(
                "removed: {pascal}.{name}, a {} to {}, kept in {pascal}.{field}",
                kind.name(),
                target.pascal
            );
            if !removed.is_empty() {
                line.push_str(&format!(", with {}", removed.join(", ")));
            }
            line.push_str(&format!("; take it out where a {pascal} is built or read."));
            Ok(line)
        }
        Existing::OtherSide {
            name,
            method,
            through,
        } => {
            let short = method.rsplit("::").next().unwrap_or(method).to_owned();
            let mut called = None;
            changes.update(&repository_file, |source| {
                let (source, _) = remove_methods(source, &repository, |m| {
                    let found = m.name == short;
                    if found {
                        called = held_call(&m.text);
                    }
                    found
                });
                Ok(match &called {
                    Some((held_snake, _)) => {
                        let held = Names::parse(held_snake)?;
                        release(&source, &repository, &held.pascal, &held.snake)
                    }
                    None => source,
                })
            })?;
            let mut line = format!("removed: {pascal}.{name} ({method})");
            if let (Some(through), Some((_, query))) = (through, called) {
                line.push_str(&format!(
                    "; {through}Repository::{query} and the field it reads stay: make:entity {through} --remove removes them"
                ));
            }
            Ok(line)
        }
    }
}

fn exists(changes: &Changes, path: &str) -> bool {
    changes.current(path).is_ok()
}

fn remove_field(
    changes: &mut Changes,
    file: &str,
    pascal: &str,
    field: &str,
) -> Result<(), MakeError> {
    changes.update(file, |source| {
        let item = struct_fields(source, pascal)
            .into_iter()
            .find(|item| item.name == field)
            .ok_or_else(|| MakeError::NoProperty {
                owner: pascal.to_owned(),
                property: field.to_owned(),
            })?;
        Ok(remove_item(source, &item))
    })
}

/// Removes the methods of `impl <name>` that `gone` picks; their names.
fn remove_methods(
    source: &str,
    name: &str,
    mut gone: impl FnMut(&Item) -> bool,
) -> (String, Vec<String>) {
    let mut source = source.to_owned();
    let mut removed = Vec::new();
    // From the last, so that the spans of the others stay valid.
    let picked: Vec<Item> = impl_methods(&source, name)
        .into_iter()
        .filter(|method| gone(method))
        .collect();
    for method in picked.iter().rev() {
        source = remove_item(&source, method);
    }
    removed.extend(picked.into_iter().map(|method| method.name));
    (source, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: &str = "/// Plain data, kept by `PostRepository`.
#[derive(Debug, Clone)]
pub struct Post {
    pub id: u64,
    /// The ids of its `Category`: a ManyToMany.
    pub title_ids: Vec<u64>,
    pub description: Option<String>,
    /// The id of its parent `Post`.
    pub post_id: Option<u64>,
}
";

    const REPOSITORY: &str = "impl PostRepository {
    pub fn find(&self, id: u64) -> Option<Post> {
        self.rows().get(&id).cloned()
    }

    /// The `Post` entities related to the `Category` of id `category_id`.
    pub fn find_by_title(&self, category_id: u64) -> Vec<Post> {
        self.rows()
            .values()
            .filter(|entity| entity.title_ids.contains(&category_id))
            .cloned()
            .collect()
    }

    /// The `Comment` entities of the `Post` of id `post_id`: the other side of
    /// `CommentRepository::find_by_post`.
    pub fn find_comments(&self, post_id: u64) -> Vec<Comment> {
        self.comment_repository.find_by_post(post_id)
    }

    fn rows(&self) -> MutexGuard<'_, BTreeMap<u64, Post>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
";

    #[test]
    fn the_properties_are_read_back() {
        let names = Names::parse("Post").unwrap();
        let found = properties(POST, Some(REPOSITORY), &names);
        assert_eq!(
            found.iter().map(Existing::describe).collect::<Vec<_>>(),
            [
                "title: a ManyToMany to Category, in title_ids",
                "description: Option<String>",
                "post: a ManyToOne to Post, in post_id",
                "comments: the Comment entities, from PostRepository::find_comments",
            ]
        );
        assert!(found[0].matches("title") && found[0].matches("titles"));
        assert!(found[0].matches("title_ids") && !found[0].matches("description"));
    }
}
