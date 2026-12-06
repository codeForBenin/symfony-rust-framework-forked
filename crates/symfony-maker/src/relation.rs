//! Relations between entities, as `make:entity` reads them:
//! `author:ManyToOne<Author>`. Until the persistence component, an entity
//! keeps the ids of those it relates to, and the repositories have the
//! queries that follow a relation, both ways.
//!
//! - `ManyToOne<Author>`: `author_id: u64` (`Option<u64>` with a final `?`),
//!   `find_by_author` in this entity's repository, and `find_<entities>`
//!   in `AuthorRepository` (the other side);
//! - `OneToOne<Profile>`: the same with one entity each way,
//!   `find_one_by_profile` and `find_<entity>`;
//! - `ManyToMany<Tag>` (as `tags`): `tag_ids: Vec<u64>`, `find_by_tag`, and
//!   `find_<entities>` in `TagRepository`;
//! - `OneToMany<Book>` (as `books`): the id is kept on the other side,
//!   `Book.<entity>_id: Option<u64>` with `BookRepository::find_by_<entity>`,
//!   and this entity's repository has `find_books`.
//!
//! After the target, `.name` names the other side: the method of the
//! target's repository (`ManyToOne<Author.novels>` gives `find_novels`), or
//! for a `OneToMany` the field of the target (`OneToMany<Book.writer>` gives
//! `Book.writer_id`); `.-` leaves the other side out. A relation of an
//! entity to itself has no other-side method: a repository cannot hold
//! itself, and its queries are on it already.

use crate::MakeError;
use crate::naming::{self, Field, Names, check_identifier, plural, singular, to_snake};

/// How many entities each side relates to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    ManyToOne,
    OneToMany,
    ManyToMany,
    OneToOne,
}

impl RelationKind {
    pub const ALL: [Self; 4] = [
        Self::ManyToOne,
        Self::OneToMany,
        Self::ManyToMany,
        Self::OneToOne,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ManyToOne => "ManyToOne",
            Self::OneToMany => "OneToMany",
            Self::ManyToMany => "ManyToMany",
            Self::OneToOne => "OneToOne",
        }
    }

    /// Case ignored: `manytoone` is a `ManyToOne`.
    pub fn parse(input: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(input.trim()))
    }

    /// What it means, in the words of Doctrine's `make:entity`.
    pub fn explain(self, own: &str, target: &str) -> String {
        match self {
            Self::ManyToOne => format!(
                "Each {own} relates to (has) one {target}. Each {target} can relate to (have) many {own}."
            ),
            Self::OneToMany => format!(
                "Each {own} can relate to (have) many {target}. Each {target} relates to (has) one {own}."
            ),
            Self::ManyToMany => format!(
                "Each {own} can relate to (have) many {target}. Each {target} can also relate to many {own}."
            ),
            Self::OneToOne => format!(
                "Each {own} relates to (has) exactly one {target}. Each {target} also relates to one {own}."
            ),
        }
    }
}

/// The other side of a relation: what follows the `.` of `Target.side`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherSide {
    /// No `.`: named after the entity.
    Default,
    /// `.name`.
    Named(String),
    /// `.-`: none.
    Disabled,
}

/// A relation of `make:entity`: `name:Kind<Target.side>?`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    /// The property, without an `_id` or `_ids` suffix.
    pub name: String,
    pub kind: RelationKind,
    /// The related entity's type.
    pub target: String,
    /// A `ManyToOne` or `OneToOne` that may relate to none (`?`).
    pub nullable: bool,
    pub other_side: OtherSide,
}

impl Relation {
    /// The relation `ty` describes for the property `name`, or `None` if
    /// `ty` is not a relation (`Vec<String>`).
    pub fn parse(name: &str, ty: &str) -> Result<Option<Self>, MakeError> {
        let Some((kind, rest)) = ty.split_once('<') else {
            return Ok(None);
        };
        let Some(kind) = RelationKind::parse(kind) else {
            return Ok(None);
        };
        let invalid = |reason: String| MakeError::InvalidRelation {
            field: name.to_owned(),
            reason,
        };
        let (rest, nullable) = match rest.trim_end().strip_suffix('?') {
            Some(rest) => (rest, true),
            None => (rest.trim_end(), false),
        };
        let inner = rest
            .strip_suffix('>')
            .ok_or_else(|| invalid(format!("`{ty}` is not closed by `>`")))?;
        let (target, side) = match inner.split_once('.') {
            Some((target, side)) => (target, Some(side.trim())),
            None => (inner, None),
        };
        let target = Names::parse(target)?.pascal;
        let other_side = match side {
            None => OtherSide::Default,
            Some("-") => OtherSide::Disabled,
            Some(side) => {
                let side = to_snake(side);
                let side = side.strip_suffix("_id").unwrap_or(&side).to_owned();
                check_identifier(&side, &side)?;
                OtherSide::Named(side)
            }
        };
        if nullable && !matches!(kind, RelationKind::ManyToOne | RelationKind::OneToOne) {
            return Err(invalid(format!(
                "a {} cannot be nullable: only a ManyToOne or a OneToOne can",
                kind.name()
            )));
        }
        if kind == RelationKind::OneToMany && other_side == OtherSide::Disabled {
            return Err(invalid(
                "a OneToMany is kept by the other side: it cannot leave it out".to_owned(),
            ));
        }
        let name = name
            .strip_suffix("_ids")
            .or_else(|| name.strip_suffix("_id"))
            .unwrap_or(name);
        check_identifier(name, name)?;
        Ok(Some(Self {
            name: name.to_owned(),
            kind,
            target,
            nullable,
            other_side,
        }))
    }

    /// As `--field` takes it: `author:ManyToOne<Author.novels>?`.
    pub fn spec(&self) -> String {
        let side = match &self.other_side {
            OtherSide::Default => String::new(),
            OtherSide::Named(side) => format!(".{side}"),
            OtherSide::Disabled => ".-".to_owned(),
        };
        format!(
            "{}:{}<{}{side}>{}",
            self.name,
            self.kind.name(),
            self.target,
            if self.nullable { "?" } else { "" }
        )
    }

    /// The field the entity keeps the ids in; a `OneToMany` has none, its
    /// target keeps them.
    pub fn field(&self) -> Option<Field> {
        let (name, ty) = match self.kind {
            RelationKind::ManyToOne | RelationKind::OneToOne => (
                format!("{}_id", self.name),
                if self.nullable { "Option<u64>" } else { "u64" },
            ),
            RelationKind::ManyToMany => (format!("{}_ids", singular(&self.name)), "Vec<u64>"),
            RelationKind::OneToMany => return None,
        };
        Some(Field {
            name,
            ty: ty.to_owned(),
        })
    }

    /// The query of the entity's repository: `find_by_author`,
    /// `find_one_by_profile`, `find_by_tag` for `tags`.
    pub(crate) fn query(&self) -> String {
        match self.kind {
            RelationKind::OneToOne => format!("find_one_by_{}", self.name),
            RelationKind::ManyToMany => format!("find_by_{}", singular(&self.name)),
            _ => format!("find_by_{}", self.name),
        }
    }

    /// For a `OneToMany`: the field of the target keeping the id, without
    /// its `_id`, `owner` the entity being made.
    pub(crate) fn mapped_by(&self, owner: &Names) -> String {
        match &self.other_side {
            OtherSide::Named(side) => side.clone(),
            _ => owner.snake.clone(),
        }
    }

    /// The method of the target's repository giving the entities of one of
    /// its own (`find_books`), `owner` the entity being made; none for a
    /// `OneToMany`, a relation to `owner` itself or `.-`.
    pub(crate) fn other_side_method(&self, owner: &Names) -> Option<String> {
        if self.kind == RelationKind::OneToMany || self.target == owner.pascal {
            return None;
        }
        match &self.other_side {
            OtherSide::Disabled => None,
            OtherSide::Named(side) => Some(format!("find_{side}")),
            OtherSide::Default if self.kind == RelationKind::OneToOne => {
                Some(format!("find_{}", owner.snake))
            }
            OtherSide::Default => Some(format!("find_{}", plural(&owner.snake))),
        }
    }
}

/// A property of `make:entity`: a field or a relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Property {
    Field(Field),
    Relation(Relation),
}

impl Property {
    /// `title`, `price:f64` or `author:ManyToOne<Author>`.
    pub fn parse(input: &str) -> Result<Self, MakeError> {
        let field = Field::parse(input)?;
        Ok(match Relation::parse(&field.name, &field.ty)? {
            Some(relation) => Self::Relation(relation),
            None => {
                naming::check_field_type(&field.name, &field.ty)?;
                Self::Field(field)
            }
        })
    }

    /// The property's name, as given.
    pub fn name(&self) -> &str {
        match self {
            Self::Field(field) => &field.name,
            Self::Relation(relation) => &relation.name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relation(
        name: &str,
        kind: RelationKind,
        target: &str,
        nullable: bool,
        other_side: OtherSide,
    ) -> Property {
        Property::Relation(Relation {
            name: name.to_owned(),
            kind,
            target: target.to_owned(),
            nullable,
            other_side,
        })
    }

    #[test]
    fn a_relation_is_a_kind_and_a_target() {
        use OtherSide::*;
        use RelationKind::*;
        assert_eq!(
            Property::parse("author:ManyToOne<Author>"),
            Ok(relation("author", ManyToOne, "Author", false, Default))
        );
        assert_eq!(
            Property::parse("author_id: manytoone<author>?"),
            Ok(relation("author", ManyToOne, "Author", true, Default))
        );
        assert_eq!(
            Property::parse("books:OneToMany<Book.writer_id>"),
            Ok(relation(
                "books",
                OneToMany,
                "Book",
                false,
                Named("writer".to_owned())
            ))
        );
        assert_eq!(
            Property::parse("tag_ids:ManyToMany<Tag.->"),
            Ok(relation("tag", ManyToMany, "Tag", false, Disabled))
        );
        assert_eq!(
            Property::parse("tags:Vec<String>"),
            Ok(Property::Field(Field {
                name: "tags".to_owned(),
                ty: "Vec<String>".to_owned()
            }))
        );
    }

    #[test]
    fn a_field_has_a_type_of_the_list() {
        let field = |name: &str, ty: &str| {
            Ok(Property::Field(Field {
                name: name.to_owned(),
                ty: ty.to_owned(),
            }))
        };
        assert_eq!(Property::parse("title"), field("title", "String"));
        assert_eq!(
            Property::parse("price:Option<f64>"),
            field("price", "Option<f64>")
        );
        assert_eq!(
            Property::parse("tags:Vec<String>"),
            field("tags", "Vec<String>")
        );
        let invalid = |ty: &str| {
            Err(MakeError::InvalidType {
                field: "title".to_owned(),
                ty: ty.to_owned(),
            })
        };
        for ty in [
            "String }\nfn owned() {}",
            "HashMap<String, String>",
            "Option<Option<f64>>",
            "Option<>",
            "string",
        ] {
            assert_eq!(Property::parse(&format!("title:{ty}")), invalid(ty), "{ty}");
        }
        assert!(matches!(
            Property::parse("author:ManyToOne<Author>"),
            Ok(Property::Relation(_))
        ));
    }

    #[test]
    fn a_relation_spec_reads_back() {
        for spec in [
            "author:ManyToOne<Author>",
            "author:ManyToOne<Author.novels>?",
            "books:OneToMany<Book.writer>",
            "tags:ManyToMany<Tag.->",
        ] {
            let Ok(Property::Relation(relation)) = Property::parse(spec) else {
                panic!("{spec}");
            };
            assert_eq!(relation.spec(), spec);
        }
    }

    #[test]
    fn a_relation_has_its_rules() {
        for spec in [
            "tags:ManyToMany<Tag>?",
            "books:OneToMany<Book>?",
            "books:OneToMany<Book.->",
            "author:ManyToOne<Author",
        ] {
            assert!(
                matches!(
                    Property::parse(spec),
                    Err(MakeError::InvalidRelation { .. })
                ),
                "{spec}"
            );
        }
        assert_eq!(
            Property::parse("author:ManyToOne<2fa>"),
            Err(MakeError::InvalidName("2fa".to_owned()))
        );
    }

    #[test]
    fn a_relation_names_its_field_and_queries() {
        let book = Names::parse("Book").unwrap();
        let get = |spec: &str| match Property::parse(spec) {
            Ok(Property::Relation(relation)) => relation,
            other => panic!("{other:?}"),
        };
        let author = get("author:ManyToOne<Author>");
        assert_eq!(author.field().unwrap().name, "author_id");
        assert_eq!(author.query(), "find_by_author");
        assert_eq!(author.other_side_method(&book).unwrap(), "find_books");
        assert_eq!(
            get("cover:OneToOne<Image>?").field().unwrap().ty,
            "Option<u64>"
        );
        assert_eq!(
            get("cover:OneToOne<Image>")
                .other_side_method(&book)
                .unwrap(),
            "find_book"
        );
        let tags = get("tags:ManyToMany<Tag.tagged>");
        assert_eq!(tags.field().unwrap().name, "tag_ids");
        assert_eq!(tags.query(), "find_by_tag");
        assert_eq!(tags.other_side_method(&book).unwrap(), "find_tagged");
        assert_eq!(get("parent:ManyToOne<Book>").other_side_method(&book), None);
        assert_eq!(get("tags:ManyToMany<Tag.->").other_side_method(&book), None);
        let pages = get("pages:OneToMany<Page>");
        assert_eq!(pages.field(), None);
        assert_eq!(pages.mapped_by(&book), "book");
        assert_eq!(pages.other_side_method(&book), None);
    }
}
