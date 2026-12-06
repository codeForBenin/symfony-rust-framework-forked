//! What each command writes: the templates and the lines registering them.
//! The generated code names the framework through the `symfony` facade, as
//! an application depends on it alone.

use std::path::Path;

use crate::existing::{self, Existing};
use crate::naming::{Action, Field, Names, controller_names, path_params};
use crate::project::{self, Dependency, Injectable, type_name};
use crate::relation::{Property, Relation, RelationKind};
use crate::source::{
    Changes, add_arc, add_impl_method, add_struct_field, add_use, field_type, has_method,
    impl_methods, struct_fields,
};
use crate::{MakeError, Report};

/// `make:controller`: `src/Controller/<name>.rs` with a handler per action,
/// its module declared in `src/Controller/mod.rs` and its handlers listed
/// in `config/routes.rs`. With no action, it has `index`, `GET /<name>`. A
/// `Controller` suffix is dropped, as the module names say what they hold:
/// `ProductController` gives `product`.
pub fn make_controller(
    project: &Path,
    name: &str,
    actions: &[Action],
) -> Result<Report, MakeError> {
    let names = controller_names(name)?;
    let snake = &names.snake;
    let actions = if actions.is_empty() {
        vec![Action::index(&names)]
    } else {
        actions.to_vec()
    };
    for (i, action) in actions.iter().enumerate() {
        if actions[..i].iter().any(|other| other.name == action.name) {
            return Err(MakeError::ActionTaken(action.name.clone()));
        }
    }
    let handlers = actions
        .iter()
        .map(|action| handler(&names, action))
        .collect::<Result<Vec<_>, _>>()?
        .join("\n");
    let extract = if actions.iter().any(|action| action.path.contains('{')) {
        "use symfony::axum::extract::{Path, State};"
    } else {
        "use symfony::axum::extract::State;"
    };

    let mut changes = Changes::new(project);
    changes.create(
        &format!("src/Controller/{snake}.rs"),
        format!(
            r#"use std::sync::Arc;

{extract}
use symfony::routing::route;

use crate::kernel::Container;

{handlers}"#
        ),
    )?;
    changes.declare("src/Controller/mod.rs", &[format!("pub mod {snake};")])?;
    let mut served = Vec::new();
    for action in &actions {
        let handler = format!("controller::{snake}::{}", action.name);
        changes.route("config/routes.rs", &handler)?;
        served.push(format!(
            "{} {} is served by {handler}.",
            action.methods.join("|"),
            action.path
        ));
    }
    changes.write(served.join("\n "))
}

/// A handler: its placeholders are `String`s, extracted with `Path`.
fn handler(controller: &Names, action: &Action) -> Result<String, MakeError> {
    let params = path_params(&action.path)?;
    let (snake, pascal, name) = (&controller.snake, &controller.pascal, &action.name);
    let methods = match action.methods.as_slice() {
        [one] => one.clone(),
        many => format!("[{}]", many.join(", ")),
    };
    let path = if action.path.contains('\\') {
        format!("r\"{}\"", action.path)
    } else {
        format!("\"{}\"", action.path)
    };
    let (extractor, body) = match params.as_slice() {
        [] => (String::new(), format!("\"{pascal}::{name}\".to_owned()")),
        [one] => (
            format!(", Path({one}): Path<String>"),
            format!("format!(\"{pascal}::{name} {{{one}}}\")"),
        ),
        many => (
            format!(
                ", Path(({})): Path<({})>",
                many.join(", "),
                vec!["String"; many.len()].join(", ")
            ),
            format!(
                "format!(\"{pascal}::{name} {}\")",
                many.iter()
                    .map(|param| format!("{{{param}}}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        ),
    };
    Ok(format!(
        r#"/// A service is `container.get::<T>()`.
#[route({methods}, {path}, name = "{snake}_{name}")]
pub async fn {name}(State(_container): State<Arc<Container>>{extractor}) -> String {{
    {body}
}}
"#
    ))
}

/// `make:service`: a `#[service]` struct in `src/Service/<name>.rs` with a
/// field per dependency (a service of the project, as `Arc<T>`, or a
/// parameter of `config/services.rs`), declared and re-exported by
/// `src/Service/mod.rs`.
pub fn make_service(
    project: &Path,
    name: &str,
    dependencies: &[String],
) -> Result<Report, MakeError> {
    let Names { snake, pascal } = Names::parse(name)?;
    let injectable = Injectable::find(project);
    let dependencies = dependencies
        .iter()
        .map(|dependency| injectable.resolve(dependency, &pascal))
        .collect::<Result<Vec<_>, _>>()?;
    for (i, dependency) in dependencies.iter().enumerate() {
        if dependencies[..i]
            .iter()
            .any(|d| d.field() == dependency.field())
        {
            return Err(MakeError::FieldTaken {
                owner: pascal,
                field: dependency.field(),
            });
        }
    }

    let services: Vec<&str> = dependencies
        .iter()
        .filter_map(|dependency| match dependency {
            Dependency::Service { path } => Some(path.as_str()),
            Dependency::Parameter { .. } => None,
        })
        .collect();
    let mut imports = String::new();
    if !services.is_empty() {
        imports.push_str("use std::sync::Arc;\n\n");
    }
    imports.push_str("use symfony::container::service;\n");
    if !services.is_empty() {
        imports.push('\n');
        for path in &services {
            imports.push_str(&format!("use {path};\n"));
        }
    }
    // Public fields: a private one the service does not read yet would be
    // a `dead_code` warning.
    let declaration = if dependencies.is_empty() {
        format!("pub struct {pascal};")
    } else {
        let fields: String = dependencies
            .iter()
            .map(|dependency| match dependency {
                Dependency::Service { path } => {
                    format!(
                        "    pub {}: Arc<{}>,\n",
                        dependency.field(),
                        type_name(path)
                    )
                }
                Dependency::Parameter { name, ty } => {
                    format!("    #[autowire(param = \"{name}\")]\n    pub {name}: {ty},\n")
                }
            })
            .collect();
        format!("pub struct {pascal} {{\n{fields}}}")
    };

    let mut changes = Changes::new(project);
    changes.create(
        &format!("src/Service/{snake}.rs"),
        format!(
            r#"{imports}
/// Built once by the container. A field is injected: `Arc<T>` for another
/// service, `#[autowire(param = "...")]` for a parameter of
/// `config/services.rs`, `#[autowire(default)]` for its own state.
#[service]
{declaration}

impl {pascal} {{}}
"#
        ),
    )?;
    changes.declare(
        "src/Service/mod.rs",
        &[
            format!("pub mod {snake};"),
            format!("pub use {snake}::{pascal};"),
        ],
    )?;
    let mut next: Vec<String> = dependencies
        .iter()
        .map(|dependency| format!("injected: {}", dependency.describe()))
        .collect();
    next.push(format!(
        "Inject it with a field `Arc<{pascal}>`, or get it with `container.get::<{pascal}>()`."
    ));
    changes.write(next.join("\n "))
}

/// What `make:entity` writes into the new entity and its repository.
#[derive(Default)]
struct Entity {
    fields: String,
    field_names: Vec<String>,
    methods: String,
    method_names: Vec<String>,
    /// The repositories the new one holds, by entity type: those a
    /// `OneToMany` reads the other side from.
    holds: Vec<String>,
    /// The entities whose repository holds the new one: those given an
    /// other-side method.
    held_by: Vec<String>,
    /// A line per relation, then what to do next.
    relations: Vec<String>,
    notes: Vec<String>,
}

impl Entity {
    fn field(&mut self, owner: &str, doc: &str, field: &Field) -> Result<(), MakeError> {
        if field.name == "id" || self.field_names.contains(&field.name) {
            return Err(MakeError::FieldTaken {
                owner: owner.to_owned(),
                field: field.name.clone(),
            });
        }
        self.fields
            .push_str(&format!("{doc}    pub {}: {},\n", field.name, field.ty));
        self.field_names.push(field.name.clone());
        Ok(())
    }

    fn method(&mut self, owner: &str, name: &str, source: String) -> Result<(), MakeError> {
        if self.method_names.iter().any(|taken| taken == name) {
            return Err(MakeError::MethodTaken {
                owner: format!("{owner}Repository"),
                method: name.to_owned(),
            });
        }
        self.methods.push('\n');
        self.methods.push_str(&source);
        self.method_names.push(name.to_owned());
        Ok(())
    }
}

/// The query of `entity`'s repository named `method`, finding the entities
/// whose `field` holds the id of a `target`.
fn query(
    entity: &str,
    method: &str,
    field: &str,
    kind: RelationKind,
    nullable: bool,
    target: &Names,
) -> String {
    let id = format!("{}_id", target.snake);
    let test = match (kind, nullable) {
        (RelationKind::ManyToMany, _) => format!("entity.{field}.contains(&{id})"),
        (_, true) => format!("entity.{field} == Some({id})"),
        (_, false) => format!("entity.{field} == {id}"),
    };
    let target = &target.pascal;
    if kind == RelationKind::OneToOne {
        format!(
            r#"    /// The `{entity}` related to the `{target}` of id `{id}`.
    pub fn {method}(&self, {id}: u64) -> Option<{entity}> {{
        self.rows().values().find(|entity| {test}).cloned()
    }}
"#
        )
    } else {
        format!(
            r#"    /// The `{entity}` entities related to the `{target}` of id `{id}`.
    pub fn {method}(&self, {id}: u64) -> Vec<{entity}> {{
        self.rows()
            .values()
            .filter(|entity| {test})
            .cloned()
            .collect()
    }}
"#
        )
    }
}

/// A method of the repository of `of` giving, for one of its entities, the
/// `entity` entities on the other side, through `held`, the repository of
/// `entity` it holds.
fn other_side(method: &str, of: &Names, entity: &Names, query: &str, one: bool) -> String {
    let id = format!("{}_id", of.snake);
    let held = format!("{}_repository", entity.snake);
    let (entity, of) = (&entity.pascal, &of.pascal);
    let (returns, what) = if one {
        (format!("Option<{entity}>"), format!("`{entity}`"))
    } else {
        (format!("Vec<{entity}>"), format!("`{entity}` entities"))
    };
    format!(
        r#"    /// The {what} of the `{of}` of id `{id}`: the other side of
    /// `{entity}Repository::{query}`.
    pub fn {method}(&self, {id}: u64) -> {returns} {{
        self.{held}.{query}({id})
    }}
"#
    )
}

/// Makes the repository source of `of` hold the repository of `entity`:
/// a field `<entity>_repository: Arc<EntityRepository>`, autowired.
fn hold(source: &str, of: &str, entity: &Names) -> Result<String, MakeError> {
    let repository = format!("{of}Repository");
    let field = format!("{}_repository", entity.snake);
    if field_type(source, &repository, &field).is_some() {
        return Ok(source.to_owned());
    }
    let pascal = &entity.pascal;
    let source = add_arc(source);
    let source = add_use(&source, &format!("use crate::entity::{pascal};"));
    let source = add_use(
        &source,
        &format!("use crate::repository::{pascal}Repository;"),
    );
    add_struct_field(
        &source,
        &repository,
        &format!("    {field}: Arc<{pascal}Repository>,\n"),
    )
}

/// `make:entity`: the entity in `src/Entity/<name>.rs`, an `id: u64` and
/// its properties, and its repository in
/// `src/Repository/<name>_repository.rs`, both declared and re-exported by
/// their `mod.rs`. A property is a field (`title`, `price:f64`) or a
/// relation to an entity of `src/Entity/` or to itself
/// (`author:ManyToOne<Author>`, see [`crate::relation`]), which may change
/// the target entity and its repository.
///
/// The repository keeps the entities in memory until the persistence
/// component brings `#[entity]` and `Repository<T>`.
///
/// If the entity exists, the properties are added to it, after `remove`
/// (property names) are taken out of it with what was generated for them:
/// a property given in both is replaced.
pub fn make_entity(
    project: &Path,
    name: &str,
    fields: &[String],
    remove: &[String],
) -> Result<Report, MakeError> {
    let names = Names::parse(name)?;
    let (snake, pascal) = (&names.snake, &names.pascal);
    let properties = fields
        .iter()
        .map(|field| Property::parse(field))
        .collect::<Result<Vec<_>, _>>()?;
    let entities = project::entities(project);
    let mut changes = Changes::new(project);
    let mut entity = Entity::default();
    let entity_file = format!("src/Entity/{snake}.rs");
    let repository_file = format!("src/Repository/{snake}_repository.rs");
    let repository = format!("{pascal}Repository");
    let exists = project.join(&entity_file).exists();
    let mut removed = Vec::new();

    if exists {
        if properties.is_empty() && remove.is_empty() {
            return Err(MakeError::NothingToChange(pascal.clone()));
        }
        for name in remove {
            let current = existing_properties(&changes, &names)?;
            let property = current
                .iter()
                .find(|property| property.matches(name))
                .ok_or_else(|| MakeError::NoProperty {
                    owner: pascal.clone(),
                    property: name.clone(),
                })?;
            removed.push(existing::remove(&mut changes, &names, property)?);
        }
        let current = existing_properties(&changes, &names)?;
        for property in &properties {
            if current.iter().any(|taken| taken.matches(property.name())) {
                return Err(MakeError::FieldTaken {
                    owner: pascal.clone(),
                    field: property.name().to_owned(),
                });
            }
        }
        // The fields and methods there are count as taken.
        entity.field_names = struct_fields(&changes.current(&entity_file)?, pascal)
            .into_iter()
            .filter(|field| field.name != "id")
            .map(|field| field.name)
            .collect();
        if let Ok(source) = changes.current(&repository_file) {
            entity.method_names = impl_methods(&source, &repository)
                .into_iter()
                .map(|method| method.name)
                .collect();
        }
    } else if let Some(name) = remove.first() {
        return Err(MakeError::NoProperty {
            owner: pascal.clone(),
            property: name.clone(),
        });
    }

    // A `OneToMany` comes last: it reuses the field of a `ManyToOne` of the
    // same entity to itself, as its other side.
    let one_to_many = |property: &&Property| {
        matches!(
            property,
            Property::Relation(Relation {
                kind: RelationKind::OneToMany,
                ..
            })
        )
    };
    let ordered = properties
        .iter()
        .filter(|property| !one_to_many(property))
        .chain(properties.iter().filter(one_to_many));
    for property in ordered {
        let relation = match property {
            Property::Field(field) => {
                entity.field(pascal, "", field)?;
                continue;
            }
            Property::Relation(relation) => relation,
        };
        if relation.target != *pascal && !entities.contains(&relation.target) {
            return Err(MakeError::UnknownEntity(relation.target.clone()));
        }
        let target = Names::parse(&relation.target)?;
        let target_repository = format!("src/Repository/{}_repository.rs", target.snake);
        let to_itself = target.pascal == *pascal;
        let mut note = format!(
            "relation: {pascal}.{} is a {} to {}",
            relation.name,
            relation.kind.name(),
            target.pascal
        );

        if let Some(field) = relation.field() {
            let doc = format!(
                "    /// The id{} of its `{}`: a {}.\n",
                if relation.kind == RelationKind::ManyToMany {
                    "s"
                } else {
                    ""
                },
                target.pascal,
                relation.kind.name()
            );
            entity.field(pascal, &doc, &field)?;
            let method = relation.query();
            entity.method(
                pascal,
                &method,
                query(
                    pascal,
                    &method,
                    &field.name,
                    relation.kind,
                    relation.nullable,
                    &target,
                ),
            )?;
            note.push_str(&format!(", kept in {pascal}.{}", field.name));
            if let Some(other) = relation.other_side_method(&names) {
                let one = relation.kind == RelationKind::OneToOne;
                let method = other_side(&other, &target, &names, &relation.query(), one);
                changes.update(&target_repository, |source| {
                    let owner = format!("{}Repository", target.pascal);
                    if has_method(source, &other) {
                        return Err(MakeError::MethodTaken {
                            owner,
                            method: other.clone(),
                        });
                    }
                    add_impl_method(&hold(source, &target.pascal, &names)?, &owner, &method)
                })?;
                entity.held_by.push(target.pascal.clone());
                note.push_str(&format!(
                    "; the other side is {}Repository::{other}",
                    target.pascal
                ));
            }
        } else {
            // A `OneToMany`: the target keeps the id.
            let mapped_by = relation.mapped_by(&names);
            let foreign = format!("{mapped_by}_id");
            let by = format!("find_by_{mapped_by}");
            if to_itself {
                if !entity.field_names.contains(&foreign) {
                    let doc = format!("    /// The id of its parent `{pascal}`.\n");
                    let field = Field {
                        name: foreign.clone(),
                        ty: "Option<u64>".to_owned(),
                    };
                    entity.field(pascal, &doc, &field)?;
                    let source =
                        query(pascal, &by, &foreign, RelationKind::ManyToOne, true, &names);
                    entity.method(pascal, &by, source)?;
                }
                let method = format!("find_{}", relation.name);
                let source = format!(
                    r#"    /// The `{pascal}` entities of the `{pascal}` of id `{snake}_id`.
    pub fn {method}(&self, {snake}_id: u64) -> Vec<{pascal}> {{
        self.{by}({snake}_id)
    }}
"#
                );
                entity.method(pascal, &method, source)?;
                note.push_str(&format!(", kept in {pascal}.{foreign}"));
            } else {
                let target_entity = format!("src/Entity/{}.rs", target.snake);
                let nullable = match field_type(
                    &changes.current(&target_entity)?,
                    &target.pascal,
                    &foreign,
                )
                .as_deref()
                {
                    None => {
                        changes.update(&target_entity, |source| {
                            add_struct_field(
                                source,
                                &target.pascal,
                                &format!(
                                    "    /// The id of its `{pascal}`, of which it is one of the `{}`.\n    pub {foreign}: Option<u64>,\n",
                                    relation.name
                                ),
                            )
                        })?;
                        entity.notes.push(format!(
                            "{} has a new field, `{foreign}`: give it where a {} is built (`None` for none).",
                            target.pascal, target.pascal
                        ));
                        true
                    }
                    Some("Option<u64>") => true,
                    Some("u64") => false,
                    Some(other) => {
                        return Err(MakeError::FieldTaken {
                            owner: target.pascal.clone(),
                            field: format!("{foreign}: {other}"),
                        });
                    }
                };
                changes.update(&target_repository, |source| {
                    if has_method(source, &by) {
                        return Ok(source.to_owned());
                    }
                    let method = query(
                        &target.pascal,
                        &by,
                        &foreign,
                        RelationKind::ManyToOne,
                        nullable,
                        &names,
                    );
                    add_impl_method(source, &format!("{}Repository", target.pascal), &method)
                })?;
                let method = format!("find_{}", relation.name);
                entity.method(
                    pascal,
                    &method,
                    other_side(&method, &names, &target, &by, false),
                )?;
                if !entity.holds.contains(&target.pascal) {
                    entity.holds.push(target.pascal.clone());
                }
                note.push_str(&format!(
                    ", kept in {}.{foreign}; {pascal}Repository::{method} gives them",
                    target.pascal
                ));
            }
        }
        entity.relations.push(note);
    }
    // A repository the new one holds must not hold it, nor be given an
    // other-side method, which would make it hold the new one.
    let mut holding = entity.holds.clone();
    if let Ok(source) = changes.current(&repository_file) {
        holding.extend(held_repositories(&source, &repository));
    }
    for held in &holding {
        let held = Names::parse(held)?;
        let holds_back = entity.held_by.contains(&held.pascal)
            || changes
                .current(&format!("src/Repository/{}_repository.rs", held.snake))
                .is_ok_and(|source| {
                    held_repositories(&source, &format!("{}Repository", held.pascal))
                        .contains(pascal)
                });
        if holds_back {
            return Err(MakeError::DependencyCycle {
                one: repository.clone(),
                other: format!("{}Repository", held.pascal),
            });
        }
    }

    if exists {
        return update_entity(changes, &names, entity, &properties, removed);
    }

    let Entity {
        fields,
        methods,
        holds,
        relations,
        notes,
        ..
    } = entity;
    let sync = if holds.is_empty() {
        "use std::sync::{Mutex, MutexGuard, PoisonError};"
    } else {
        "use std::sync::{Arc, Mutex, MutexGuard, PoisonError};"
    };
    let mut uses = format!("use crate::entity::{pascal};\n");
    let mut held = String::new();
    for other in &holds {
        let other = Names::parse(other)?;
        uses.push_str(&format!(
            "use crate::entity::{0};\nuse crate::repository::{0}Repository;\n",
            other.pascal
        ));
        held.push_str(&format!(
            "    {}_repository: Arc<{}Repository>,\n",
            other.snake, other.pascal
        ));
    }

    changes.create(
        &format!("src/Entity/{snake}.rs"),
        format!(
            r#"/// Plain data, kept by `{pascal}Repository`.
#[derive(Debug, Clone)]
pub struct {pascal} {{
    pub id: u64,
{fields}}}
"#
        ),
    )?;
    changes.create(
        &format!("src/Repository/{snake}_repository.rs"),
        format!(
            r#"use std::collections::BTreeMap;
{sync}

use symfony::container::service;

{uses}
/// The `{pascal}` entities, in memory: they last as long as the process.
#[service]
pub struct {pascal}Repository {{
    #[autowire(default)]
    rows: Mutex<BTreeMap<u64, {pascal}>>,
{held}}}

impl {pascal}Repository {{
    pub fn find(&self, id: u64) -> Option<{pascal}> {{
        self.rows().get(&id).cloned()
    }}

    pub fn find_all(&self) -> Vec<{pascal}> {{
        self.rows().values().cloned().collect()
    }}

    /// The id the next new entity can take.
    pub fn next_id(&self) -> u64 {{
        self.rows().keys().next_back().map_or(1, |id| id + 1)
    }}

    /// Inserts the entity, or replaces the one with the same id.
    pub fn save(&self, entity: {pascal}) {{
        self.rows().insert(entity.id, entity);
    }}

    pub fn remove(&self, id: u64) -> Option<{pascal}> {{
        self.rows().remove(&id)
    }}
{methods}
    fn rows(&self) -> MutexGuard<'_, BTreeMap<u64, {pascal}>> {{
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }}
}}
"#
        ),
    )?;
    changes.declare(
        "src/Entity/mod.rs",
        &[
            format!("pub mod {snake};"),
            format!("pub use {snake}::{pascal};"),
        ],
    )?;
    changes.declare(
        "src/Repository/mod.rs",
        &[
            format!("pub mod {snake}_repository;"),
            format!("pub use {snake}_repository::{pascal}Repository;"),
        ],
    )?;
    let mut next = relations;
    next.extend(notes);
    next.push(format!(
        "Inject the repository with a field `Arc<{pascal}Repository>`, or get it with `container.get::<{pascal}Repository>()`."
    ));
    changes.write(next.join("\n "))
}

/// The properties of the existing entity `names`, as this command has left
/// it so far.
fn existing_properties(changes: &Changes, names: &Names) -> Result<Vec<Existing>, MakeError> {
    let entity = changes.current(&format!("src/Entity/{}.rs", names.snake))?;
    let repository = changes
        .current(&format!("src/Repository/{}_repository.rs", names.snake))
        .ok();
    Ok(existing::properties(&entity, repository.as_deref(), names))
}

/// The entities whose repository `repository` (its source) holds.
fn held_repositories(source: &str, repository: &str) -> Vec<String> {
    struct_fields(source, repository)
        .into_iter()
        .filter_map(|field| {
            field
                .ty
                .strip_prefix("Arc<")?
                .strip_suffix("Repository>")
                .map(str::to_owned)
        })
        .collect()
}

/// Adds what `entity` gathered to the existing entity `names` and its
/// repository.
fn update_entity(
    mut changes: Changes,
    names: &Names,
    entity: Entity,
    properties: &[Property],
    removed: Vec<String>,
) -> Result<Report, MakeError> {
    let (snake, pascal) = (&names.snake, &names.pascal);
    let Entity {
        fields,
        methods,
        holds,
        relations,
        notes,
        ..
    } = entity;
    if !fields.is_empty() {
        changes.update(&format!("src/Entity/{snake}.rs"), |source| {
            add_struct_field(source, pascal, &fields)
        })?;
    }
    if !methods.is_empty() || !holds.is_empty() {
        let repository = format!("{pascal}Repository");
        changes.update(&format!("src/Repository/{snake}_repository.rs"), |source| {
            let mut source = source.to_owned();
            for held in &holds {
                source = hold(&source, pascal, &Names::parse(held)?)?;
            }
            if !methods.is_empty() {
                source = add_impl_method(&source, &repository, &methods)?;
            }
            Ok(source)
        })?;
    }
    let mut next = removed;
    for property in properties {
        if let Property::Field(field) = property {
            next.push(format!("added: {pascal}.{}: {}", field.name, field.ty));
        }
    }
    next.extend(relations);
    next.extend(notes);
    if !fields.is_empty() {
        next.push(format!(
            "{pascal} has new fields: give them where a {pascal} is built."
        ));
    }
    changes.write(next.join("\n "))
}
