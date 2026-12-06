//! The questions of the commands when run in a terminal with no fields,
//! actions or dependencies given, as MakerBundle asks them. They give what
//! the options would have: `--field` specs, actions, `--dependency` names;
//! the generators then check and write them as they would the options.
//!
//! An empty answer takes the default, shown in brackets, or ends a list;
//! the end of the input (Ctrl-D) ends a list too, or gives up before one.

use std::fmt::Display;
use std::io::{BufRead, Write};
use std::path::Path;

use crate::MakeError;
use crate::existing;
use crate::naming::{
    Action, FIELD_TYPE_NAMES, Field, Names, controller_names, parse_methods, path_params, to_snake,
};
use crate::project::{self, Injectable};
use crate::relation::{OtherSide, Property, Relation, RelationKind};

/// What each of [`FIELD_TYPE_NAMES`] holds, in the same order.
const FIELD_TYPE_DESCRIPTIONS: [&str; FIELD_TYPE_NAMES.len()] = [
    "text",
    "true or false",
    "signed integer, 32 bits",
    "signed integer, 64 bits",
    "unsigned integer, 32 bits",
    "unsigned integer, 64 bits",
    "floating-point number, 32 bits",
    "floating-point number, 64 bits",
    "one character",
    "list of texts",
];

/// The types `make:entity` offers, by number too: the field types the
/// command line takes, then `relation`.
fn field_types() -> impl Iterator<Item = (&'static str, &'static str)> {
    FIELD_TYPE_NAMES
        .iter()
        .copied()
        .zip(FIELD_TYPE_DESCRIPTIONS)
        .chain([(
            "relation",
            "a link to another entity (ManyToOne, OneToMany, ManyToMany, OneToOne)",
        )])
}

/// A terminal: the questions go to `output`, the answers come from `input`.
pub(crate) struct Prompt<R, W> {
    input: R,
    output: W,
}

impl<R: BufRead, W: Write> Prompt<R, W> {
    pub(crate) fn new(input: R, output: W) -> Self {
        Self { input, output }
    }

    pub(crate) fn say(&mut self, text: &str) -> Result<(), MakeError> {
        self.output
            .write_all(text.as_bytes())
            .and_then(|()| self.output.flush())
            .map_err(|source| MakeError::Io {
                path: "the terminal".to_owned(),
                source,
            })
    }

    fn error(&mut self, error: impl Display) -> Result<(), MakeError> {
        self.say(&format!(" [ERROR] {error}\n"))
    }

    /// Asks `question`, with `default` in brackets if there is one; the
    /// answer trimmed, `None` at the end of the input.
    fn ask(&mut self, question: &str, default: Option<&str>) -> Result<Option<String>, MakeError> {
        let default = default.map_or(String::new(), |d| format!(" [{d}]"));
        self.say(&format!("\n {question}{default}:\n > "))?;
        let mut line = String::new();
        let read = self
            .input
            .read_line(&mut line)
            .map_err(|source| MakeError::Io {
                path: "the terminal".to_owned(),
                source,
            })?;
        Ok((read > 0).then(|| line.trim().to_owned()))
    }

    /// Asks until `parse` takes the answer; an empty one is `default`.
    fn ask_until<T>(
        &mut self,
        question: &str,
        default: Option<&str>,
        mut parse: impl FnMut(&str) -> Result<T, MakeError>,
    ) -> Result<T, MakeError> {
        loop {
            let answer = self.ask(question, default)?.ok_or(MakeError::Aborted)?;
            let answer = match (answer.is_empty(), default) {
                (true, Some(default)) => default.to_owned(),
                (true, None) => continue,
                (false, _) => answer,
            };
            match parse(&answer) {
                Ok(value) => return Ok(value),
                Err(error) => self.error(error)?,
            }
        }
    }

    fn confirm(&mut self, question: &str, default: bool) -> Result<bool, MakeError> {
        let shown = if default { "yes" } else { "no" };
        self.ask_until(
            &format!("{question} (yes/no)"),
            Some(shown),
            |answer| match answer.to_ascii_lowercase().as_str() {
                "y" | "yes" | "o" | "oui" => Ok(true),
                "n" | "no" | "non" => Ok(false),
                _ => Err(MakeError::Answer("answer yes or no".to_owned())),
            },
        )
    }

    /// Asks for the next item of a list; `None` for an empty answer or the
    /// end of the input, which end it.
    fn next(&mut self, question: &str) -> Result<Option<String>, MakeError> {
        Ok(self
            .ask(question, None)?
            .filter(|answer| !answer.is_empty()))
    }
}

/// `make:entity`: the name if not given, then each property: a name, a
/// type, and for a relation its target, kind and other side. For an
/// existing entity, a property it has may be replaced or removed. Gives the
/// name, the `--field` specs and the `--remove` names.
pub(crate) fn entity(
    project: &Path,
    name: Option<String>,
    prompt: &mut Prompt<impl BufRead, impl Write>,
) -> Result<(String, Vec<String>, Vec<String>), MakeError> {
    let names = match name {
        Some(name) => Names::parse(&name)?,
        None => prompt.ask_until(
            "Class name of the entity to create or update (e.g. Product)",
            None,
            Names::parse,
        )?,
    };
    let entity_file = project.join(format!("src/Entity/{}.rs", names.snake));
    let exists = entity_file.exists();
    let mut existing = Vec::new();
    if exists {
        let read = |path: &Path| std::fs::read_to_string(path).ok();
        let entity = read(&entity_file).unwrap_or_default();
        let repository =
            read(&project.join(format!("src/Repository/{}_repository.rs", names.snake)));
        existing = existing::properties(&entity, repository.as_deref(), &names);
        let mut text = format!(
            "\n Your entity {} already exists! So let's add some new properties, or change one by entering its name.\n",
            names.pascal
        );
        for property in &existing {
            text.push_str(&format!("  - {}\n", property.describe()));
        }
        prompt.say(&text)?;
    } else {
        let repository = format!("src/Repository/{}_repository.rs", names.snake);
        if project.join(&repository).exists() {
            return Err(MakeError::Exists(repository));
        }
        prompt.say(&format!(
            "\n Entity {}: every entity has `id: u64`. Add its other properties.\n",
            names.pascal
        ))?;
    }
    let mut entities = project::entities(project);
    if !entities.contains(&names.pascal) {
        entities.push(names.pascal.clone());
    }

    let mut properties: Vec<Property> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    loop {
        let question = if properties.is_empty() {
            "New property name (press <return> to stop adding fields)"
        } else {
            "Add another property? Enter the property name (or press <return> to stop adding fields)"
        };
        let Some(answer) = prompt.next(question)? else {
            break;
        };
        let name = to_snake(&answer);
        if let Err(error) = Field::parse(&name) {
            prompt.error(error)?;
            continue;
        }
        if properties.iter().any(|property| property.name() == name) {
            prompt.error(format!("the property `{name}` already exists"))?;
            continue;
        }
        if let Some(index) = existing.iter().position(|property| property.matches(&name)) {
            let property = &existing[index];
            let choice = prompt.ask_until(
                &format!(
                    "The property `{}` already exists ({}). Replace it, remove it, or keep it? (replace/remove/keep)",
                    property.name(),
                    property.describe()
                ),
                Some("keep"),
                |answer| match answer.to_ascii_lowercase().as_str() {
                    "replace" | "r" => Ok(Some(true)),
                    "remove" | "delete" | "d" => Ok(Some(false)),
                    "keep" | "k" => Ok(None),
                    _ => Err(MakeError::Answer(
                        "answer replace, remove or keep".to_owned(),
                    )),
                },
            )?;
            let Some(replace) = choice else {
                continue;
            };
            let property = existing.remove(index);
            removed.push(property.name().to_owned());
            if !replace {
                prompt.say(&format!(" removed: {}\n", property.name()))?;
                continue;
            }
            let name = property.name().to_owned();
            let added = new_property(prompt, &names, &entities, name)?;
            properties.push(added);
            continue;
        }
        let added = new_property(prompt, &names, &entities, name)?;
        properties.push(added);
    }
    prompt.say("\n")?;
    let specs = properties
        .iter()
        .map(|property| match property {
            Property::Field(Field { name, ty }) => format!("{name}:{ty}"),
            Property::Relation(relation) => relation.spec(),
        })
        .collect();
    if exists && properties.is_empty() && removed.is_empty() {
        return Err(MakeError::Answer(format!(
            "nothing changed: {} stays as it was",
            names.pascal
        )));
    }
    Ok((names.pascal, specs, removed))
}

/// The type of the property `name`, asked for, and said back.
fn new_property(
    prompt: &mut Prompt<impl BufRead, impl Write>,
    names: &Names,
    entities: &[String],
    name: String,
) -> Result<Property, MakeError> {
    let property = match field_type(prompt)? {
        TypeChoice::Plain(ty) => {
            let nullable = prompt.confirm("Can this field be null (Option<T>)?", false)?;
            let ty = if nullable {
                format!("Option<{ty}>")
            } else {
                ty
            };
            Property::Field(Field { name, ty })
        }
        TypeChoice::Relation(kind) => {
            Property::Relation(relation(prompt, names, entities, &name, kind)?)
        }
    };
    let described = match &property {
        Property::Field(Field { name, ty }) => format!("{name}: {ty}"),
        Property::Relation(relation) => relation.spec(),
    };
    prompt.say(&format!(" added: {described}\n"))?;
    Ok(property)
}

/// The answer to "Field type".
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TypeChoice {
    Plain(String),
    /// `relation`, or the kind answered directly (`ManyToOne`).
    Relation(Option<RelationKind>),
}

fn field_type(prompt: &mut Prompt<impl BufRead, impl Write>) -> Result<TypeChoice, MakeError> {
    loop {
        let answer = prompt
            .ask("Field type (enter ? to see all types)", Some("String"))?
            .ok_or(MakeError::Aborted)?;
        if answer == "?" {
            let mut list = String::from("\n Main types\n");
            for (i, (ty, description)) in field_types().enumerate() {
                list.push_str(&format!("  {:>2}. {ty:<12} {description}\n", i + 1));
            }
            prompt.say(&list)?;
            continue;
        }
        match parse_type(&answer) {
            Some(choice) => return Ok(choice),
            None => prompt.error(format!(
                "`{answer}` is not a known type: enter ? to see them"
            ))?,
        }
    }
}

/// Empty for `String`, a number of the list, a type of the list or a
/// relation kind, case ignored.
pub(crate) fn parse_type(answer: &str) -> Option<TypeChoice> {
    if let Some(kind) = RelationKind::parse(answer) {
        return Some(TypeChoice::Relation(Some(kind)));
    }
    let ty = if answer.is_empty() {
        "String"
    } else if let Ok(n) = answer.parse::<usize>() {
        n.checked_sub(1)
            .and_then(|i| field_types().nth(i))
            .map(|(ty, _)| ty)?
    } else {
        let wanted: String = answer.chars().filter(|c| !c.is_whitespace()).collect();
        field_types()
            .map(|(ty, _)| ty)
            .find(|ty| ty.eq_ignore_ascii_case(&wanted))?
    };
    Some(if ty == "relation" {
        TypeChoice::Relation(None)
    } else {
        TypeChoice::Plain(ty.to_owned())
    })
}

/// A relation's target, kind (unless answered as the type), whether it is
/// nullable, and its other side.
fn relation(
    prompt: &mut Prompt<impl BufRead, impl Write>,
    own: &Names,
    entities: &[String],
    name: &str,
    kind: Option<RelationKind>,
) -> Result<Relation, MakeError> {
    let target = prompt.ask_until(
        &format!(
            "What class should this entity be related to? ({})",
            entities.join(", ")
        ),
        None,
        |answer| {
            let wanted = Names::parse(answer)?.pascal;
            entities
                .iter()
                .find(|entity| **entity == wanted)
                .cloned()
                .ok_or(MakeError::UnknownEntity(wanted))
        },
    )?;
    let kind = match kind {
        Some(kind) => kind,
        None => {
            let mut table = String::from("\n");
            for kind in RelationKind::ALL {
                table.push_str(&format!(
                    "  {:<11} {}\n",
                    kind.name(),
                    kind.explain(&own.pascal, &target)
                ));
            }
            prompt.say(&table)?;
            prompt.ask_until(
                "Relation type? [ManyToOne, OneToMany, ManyToMany, OneToOne]",
                None,
                |answer| {
                    RelationKind::parse(answer).ok_or_else(|| {
                        MakeError::Answer(format!("`{answer}` is not a relation type"))
                    })
                },
            )?
        }
    };
    let nullable = matches!(kind, RelationKind::ManyToOne | RelationKind::OneToOne)
        && prompt.confirm(
            &format!(
                "Is the {}.{name} property allowed to be null (Option<u64>)?",
                own.pascal
            ),
            false,
        )?;
    let mut relation = Relation {
        name: name
            .strip_suffix("_ids")
            .or_else(|| name.strip_suffix("_id"))
            .unwrap_or(name)
            .to_owned(),
        kind,
        target: target.clone(),
        nullable,
        other_side: OtherSide::Default,
    };
    if kind == RelationKind::OneToMany {
        let default = own.snake.clone();
        let side = prompt.ask_until(
            &format!(
                "{target} keeps the id of its {}: name of the new field inside {target}",
                own.pascal
            ),
            Some(&default),
            |answer| {
                let side = to_snake(answer);
                let side = side.strip_suffix("_id").unwrap_or(&side).to_owned();
                Field::parse(&side).map(|_| side)
            },
        )?;
        if side != default {
            relation.other_side = OtherSide::Named(side);
        }
    } else if let Some(default) = relation.other_side_method(own) {
        let what = if kind == RelationKind::OneToOne {
            format!("the {}", own.pascal)
        } else {
            format!("the {} entities", own.pascal)
        };
        let method = prompt.ask_until(
            &format!(
                "Add to {target}Repository a method giving {what} of a {target}? Its name, or - for none"
            ),
            Some(&default),
            |answer| {
                if answer == "-" {
                    return Ok(None);
                }
                let method = to_snake(answer);
                let side = method.strip_prefix("find_").unwrap_or(&method).to_owned();
                Field::parse(&side).map(|_| Some(side))
            },
        )?;
        relation.other_side = match method {
            None => OtherSide::Disabled,
            Some(side) if format!("find_{side}") == default => OtherSide::Default,
            Some(side) => OtherSide::Named(side),
        };
    }
    Ok(relation)
}

/// `make:controller`: the name if not given, then each action: a name,
/// HTTP methods and a path; the first is `index` by default.
pub(crate) fn controller(
    project: &Path,
    name: Option<String>,
    prompt: &mut Prompt<impl BufRead, impl Write>,
) -> Result<(String, Vec<Action>), MakeError> {
    let names = match name {
        Some(name) => controller_names(&name)?,
        None => prompt.ask_until(
            "Choose a name for your controller class (e.g. ProductController)",
            None,
            controller_names,
        )?,
    };
    let file = format!("src/Controller/{}.rs", names.snake);
    if project.join(&file).exists() {
        return Err(MakeError::Exists(file));
    }
    prompt.say(&format!(
        "\n Controller {}: add its actions.\n",
        names.pascal
    ))?;

    let mut actions: Vec<Action> = Vec::new();
    loop {
        let name = if actions.is_empty() {
            prompt.ask_until("Action name", Some("index"), |answer| {
                let name = to_snake(answer);
                Field::parse(&name).map(|_| name)
            })?
        } else {
            let Some(answer) = prompt.next(
                "Add another action? Enter its name (or press <return> to stop adding actions)",
            )?
            else {
                break;
            };
            let name = to_snake(&answer);
            if let Err(error) = Field::parse(&name) {
                prompt.error(error)?;
                continue;
            }
            name
        };
        if actions.iter().any(|action| action.name == name) {
            prompt.error(MakeError::ActionTaken(name))?;
            continue;
        }
        let methods = prompt.ask_until(
            &format!(
                "HTTP method(s), separated by commas ({})",
                crate::naming::HTTP_METHODS.join(", ")
            ),
            Some("GET"),
            parse_methods,
        )?;
        let path = prompt.ask_until(
            "Route path, {id} for a parameter",
            Some(&Action::default_path(&names, &name)),
            |answer| path_params(answer).map(|_| answer.to_owned()),
        )?;
        prompt.say(&format!(" added: {name}: {} {path}\n", methods.join("|")))?;
        actions.push(Action {
            name,
            methods,
            path,
        });
    }
    prompt.say("\n")?;
    Ok((names.pascal, actions))
}

/// `make:service`: the name if not given, then each dependency, among the
/// project's services and parameters (`?` lists them).
pub(crate) fn service(
    project: &Path,
    name: Option<String>,
    prompt: &mut Prompt<impl BufRead, impl Write>,
) -> Result<(String, Vec<String>), MakeError> {
    let names = match name {
        Some(name) => Names::parse(&name)?,
        None => prompt.ask_until(
            "Class name of the service to create (e.g. Mailer)",
            None,
            Names::parse,
        )?,
    };
    let file = format!("src/Service/{}.rs", names.snake);
    if project.join(&file).exists() {
        return Err(MakeError::Exists(file));
    }
    let injectable = Injectable::find(project);
    prompt.say(&format!(
        "\n Service {}: add the services and parameters it needs.\n",
        names.pascal
    ))?;

    let mut dependencies: Vec<String> = Vec::new();
    let mut fields: Vec<String> = Vec::new();
    loop {
        let question = if dependencies.is_empty() {
            "Dependency to inject, a service or a parameter (enter ? to see them, <return> to stop)"
        } else {
            "Add another dependency? (enter ? to see them, <return> to stop)"
        };
        let Some(answer) = prompt.next(question)? else {
            break;
        };
        if answer == "?" {
            prompt.say(&injectable.list())?;
            continue;
        }
        let dependency = match injectable.resolve(&answer, &names.pascal) {
            Ok(dependency) => dependency,
            Err(error) => {
                prompt.error(error)?;
                continue;
            }
        };
        if fields.contains(&dependency.field()) {
            prompt.error(format!("the field `{}` already exists", dependency.field()))?;
            continue;
        }
        prompt.say(&format!(" added: {}\n", dependency.describe()))?;
        fields.push(dependency.field());
        dependencies.push(match dependency {
            crate::Dependency::Service { path } => path,
            crate::Dependency::Parameter { name, .. } => name,
        });
    }
    prompt.say("\n")?;
    Ok((names.pascal, dependencies))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn prompt(input: &str) -> Prompt<Cursor<String>, Vec<u8>> {
        Prompt::new(Cursor::new(input.to_owned()), Vec::new())
    }

    fn output(prompt: Prompt<Cursor<String>, Vec<u8>>) -> String {
        String::from_utf8(prompt.output).unwrap()
    }

    /// A project with the entity `Author` alone.
    fn project(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("symfony-maker-interact-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/Entity")).unwrap();
        std::fs::write(
            dir.join("src/Entity/author.rs"),
            "pub struct Author {\n    pub id: u64,\n}\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn entity_questions_give_fields() {
        let dir = project("fields");
        let mut prompt = prompt(
            "\n2fa\nBook\ntitle\n\n\nprice\nf65\n8\nyes\nPageCount\n?\nu32\nmaybe\nno\ntitle\n\n",
        );
        let (name, specs, _) = entity(&dir, None, &mut prompt).unwrap();
        assert_eq!(name, "Book");
        assert_eq!(
            specs,
            ["title:String", "price:Option<f64>", "page_count:u32"]
        );
        let output = output(prompt);
        assert!(
            output.contains("[ERROR] `2fa` is not a valid name"),
            "{output}"
        );
        assert!(output.contains("`f65` is not a known type"));
        assert!(output.contains("Main types"));
        assert!(output.contains("answer yes or no"));
        assert!(output.contains("the property `title` already exists"));
    }

    #[test]
    fn entity_questions_give_relations() {
        let dir = project("relations");
        let mut prompt = prompt(concat!(
            // by the list's number, a wrong target, a wrong kind
            "author\n11\nWriter\nauthor\nTree\nManyToOne\nyes\n\n",
            // the kind as the type, the other side named
            "cover\nOneToOne\nAuthor\n\nfind_portrait\n",
            // to itself: no other-side question
            "parent\nManyToOne\nBook\nyes\n",
            "children\nonetomany\nbook\nparent_id\n",
            // no other side
            "fans\nManyToMany\nAuthor\n-\n",
            "\n",
        ));
        let (_, specs, _) = entity(&dir, Some("Book".to_owned()), &mut prompt).unwrap();
        assert_eq!(
            specs,
            [
                "author:ManyToOne<Author>?",
                "cover:OneToOne<Author.portrait>",
                "parent:ManyToOne<Book>?",
                "children:OneToMany<Book.parent>",
                "fans:ManyToMany<Author.->",
            ]
        );
        let output = output(prompt);
        assert!(
            output.contains("the entity Writer does not exist"),
            "{output}"
        );
        assert!(output.contains("`Tree` is not a relation type"));
        assert!(output.contains("Each Book relates to (has) one Author."));
        assert!(output.contains("Add to AuthorRepository a method giving the Book entities of a Author? Its name, or - for none [find_books]"));
    }

    #[test]
    fn an_existing_entity_is_listed_and_its_properties_replaced_or_removed() {
        let dir = project("existing");
        std::fs::write(
            dir.join("src/Entity/post.rs"),
            "pub struct Post {\n    pub id: u64,\n    /// The ids of its `Author`: a ManyToMany.\n    pub title_ids: Vec<u64>,\n    pub description: Option<String>,\n}\n",
        )
        .unwrap();
        let mut prompt = prompt(concat!(
            // replaced by a String, after a wrong answer
            "title\nwhat\nreplace\n\n\n",
            "description\nremove\n",
            // kept: nothing changes
            "\n",
        ));
        let (name, specs, removed) = entity(&dir, Some("Post".to_owned()), &mut prompt).unwrap();
        assert_eq!(name, "Post");
        assert_eq!(specs, ["title:String"]);
        assert_eq!(removed, ["title", "description"]);
        let output = output(prompt);
        assert!(
            output.contains("Your entity Post already exists!"),
            "{output}"
        );
        assert!(output.contains("  - title: a ManyToMany to Author, in title_ids"));
        assert!(output.contains("The property `title` already exists"));
        assert!(output.contains("answer replace, remove or keep"));
        assert!(output.contains(" removed: description"));

        // `description` kept, then nothing more.
        let mut keep = self::prompt("description\nkeep\n\n");
        assert_eq!(
            entity(&dir, Some("Post".to_owned()), &mut keep),
            Err(MakeError::Answer(
                "nothing changed: Post stays as it was".to_owned()
            ))
        );
    }

    #[test]
    fn type_answers() {
        let plain = |ty: &str| Some(TypeChoice::Plain(ty.to_owned()));
        assert_eq!(parse_type(""), plain("String"));
        assert_eq!(parse_type("2"), plain("bool"));
        assert_eq!(parse_type("vec<string>"), plain("Vec<String>"));
        assert_eq!(parse_type("11"), Some(TypeChoice::Relation(None)));
        assert_eq!(
            parse_type("oneToOne"),
            Some(TypeChoice::Relation(Some(RelationKind::OneToOne)))
        );
        assert_eq!(parse_type("0"), None);
        assert_eq!(parse_type("HashMap"), None);
    }

    #[test]
    fn controller_questions_give_actions() {
        let dir = project("controller");
        let mut prompt = prompt(concat!(
            "BlogPostController\n",
            "\n\n\n",
            "show\nfetch\nget\nblog\n/blog-post/{id}\n",
            "Show\n",
            "update\nput patch\n/blog-post/{id<\\d+>}/edit\n",
            "\n",
        ));
        let (name, actions) = controller(&dir, None, &mut prompt).unwrap();
        assert_eq!(name, "BlogPost");
        let action = |name: &str, methods: &[&str], path: &str| Action {
            name: name.to_owned(),
            methods: methods.iter().map(|m| (*m).to_owned()).collect(),
            path: path.to_owned(),
        };
        assert_eq!(
            actions,
            [
                action("index", &["GET"], "/blog-post"),
                action("show", &["GET"], "/blog-post/{id}"),
                action("update", &["PUT", "PATCH"], r"/blog-post/{id<\d+>}/edit"),
            ]
        );
        let output = output(prompt);
        assert!(output.contains("`FETCH` is not an HTTP method"), "{output}");
        assert!(output.contains("`blog` is not a valid path"));
        assert!(output.contains("the action `show` already exists"));
    }

    #[test]
    fn service_questions_give_dependencies() {
        let dir = project("service");
        std::fs::create_dir_all(dir.join("src/Service")).unwrap();
        std::fs::write(
            dir.join("src/Service/mod.rs"),
            "#[service]\npub struct Greeter;\n\n#[service]\npub struct Clock;\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(
            dir.join("config/services.rs"),
            "#[parameters]\npub struct Parameters {\n    pub app_name: String,\n}\n",
        )
        .unwrap();
        let mut prompt = prompt("Mailer\n?\ngreeter\nnope\nGreeter\napp_name\nmailer\n\n");
        let (name, dependencies) = service(&dir, None, &mut prompt).unwrap();
        assert_eq!(name, "Mailer");
        assert_eq!(dependencies, ["crate::service::Greeter", "app_name"]);
        let output = output(prompt);
        assert!(output.contains("Services (injected as Arc<T>)"), "{output}");
        assert!(output.contains("`nope` is neither a service of the project"));
        assert!(output.contains("the field `greeter` already exists"));
        assert!(output.contains("Mailer cannot depend on itself"));
    }

    #[test]
    fn the_end_of_the_input_gives_up_before_a_name() {
        let dir = project("aborted");
        assert_eq!(entity(&dir, None, &mut prompt("")), Err(MakeError::Aborted));
    }
}
