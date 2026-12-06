//! Code generators, the equivalent of Symfony's MakerBundle:
//! `make:controller`, `make:service` and `make:entity` write the skeleton
//! of a new file in the application and register it.
//!
//! - `make:controller <Name>`: `src/Controller/<name>.rs` with a handler
//!   per action (`index`, `GET /<name>`, by default), its `pub mod` line in
//!   `src/Controller/mod.rs` and its handlers in the `routes![...]` list of
//!   `config/routes.rs`;
//! - `make:service <Name> [--dependency Service|parameter]...`: a
//!   `#[service]` struct in `src/Service/<name>.rs` with a field per
//!   dependency, declared and re-exported by `src/Service/mod.rs`;
//! - `make:entity <Name> [--field name:Type]...`: the entity in
//!   `src/Entity/<name>.rs` and its repository, a service keeping the
//!   entities in memory until the persistence component, in
//!   `src/Repository/<name>_repository.rs`. A field may be a relation to
//!   another entity, `author:ManyToOne<Author>` (see [`relation`]), which
//!   adds its queries to both repositories. On an existing entity, the
//!   fields are added to it, and `--remove <property>` takes one out with
//!   what was generated for it (a relation's queries and other side); a
//!   property both removed and given is replaced.
//!
//! Run in a terminal with no name, field, action or dependency given, a
//! command asks for them, as MakerBundle does: the properties of an entity
//! and their types (a relation's target, kind and other side included), the
//! actions of a controller (name, HTTP methods, path), the services and
//! parameters a service needs. For an existing entity, it lists its
//! properties and asks, for one entered again, whether to replace, remove
//! or keep it. `--no-interaction` (`-n`) asks nothing.
//!
//! They follow the skeleton's layout (PascalCase directories under `src/`,
//! `crate::kernel::Container`, `config/routes.rs`) and work on the project
//! `cargo run` runs them from: `CARGO_MANIFEST_DIR`, or else the nearest
//! directory holding `Cargo.toml` and `src/lib.rs`. A name may be given in
//! any casing (`ProductCategory`, `product-category`); a file that exists
//! is never overwritten (only an entity is edited, as above), and a command
//! that fails changes no file.
//! Generated files are formatted with rustfmt when it is installed.
//!
//! The commands are `#[service]`s implementing `symfony_console::Command`, so the console
//! registers them with no line. They write into the project's sources, so
//! they exist in debug builds only: a release build has none of them. The
//! `symfony` facade re-exports this crate as `symfony::maker` with its
//! `maker` feature, off by default.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub use generate::{make_controller, make_entity, make_service};
pub use naming::{Action, Field, HTTP_METHODS, Names};
pub use project::{Dependency, Injectable};
pub use relation::{OtherSide, Property, Relation, RelationKind};

#[cfg(debug_assertions)]
pub use commands::{MakeController, MakeEntity, MakeService};

mod existing;
mod generate;
#[cfg(debug_assertions)]
mod interact;
mod naming;
mod project;
pub mod relation;
mod source;

/// Why a command wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum MakeError {
    #[error(
        "`{0}` is not a valid name: use ASCII letters, digits, `_` and `-`, starting with a letter"
    )]
    InvalidName(String),
    #[error("`{0}` is a Rust keyword")]
    Keyword(String),
    #[error("every entity already has `id: u64`")]
    IdField,
    #[error("the field `{0}` has no type")]
    MissingType(String),
    #[error(
        "`{ty}` is not a type for the field `{field}`: use {}, an Option of one of them, or a relation",
        naming::FIELD_TYPE_NAMES.join(", ")
    )]
    InvalidType { field: String, ty: String },
    #[error("{0} already exists")]
    Exists(String),
    #[error(
        "the entity {0} already exists: add a property with --field, or remove one with --remove"
    )]
    NothingToChange(String),
    #[error("{owner} has no property `{property}`")]
    NoProperty { owner: String, property: String },
    #[error("{0} not found: the command follows the skeleton's layout")]
    Missing(String),
    #[error("config/routes.rs has no `routes![...]` list")]
    NoRouteList,
    #[error("{0} is already listed in config/routes.rs")]
    AlreadyRouted(String),
    #[error(
        "no project found: run the command with `cargo run`, or from a directory holding `Cargo.toml` and `src/lib.rs`"
    )]
    NoProject,
    #[error("`{field}` is not a valid relation: {reason}")]
    InvalidRelation { field: String, reason: String },
    #[error("the entity {0} does not exist: create it first with make:entity {0}")]
    UnknownEntity(String),
    #[error("{owner} already has a field `{field}`")]
    FieldTaken { owner: String, field: String },
    #[error("{owner} already has a method `{method}`")]
    MethodTaken { owner: String, method: String },
    #[error(
        "{one} and {other} would hold each other: leave one other side out with `.-`, as in ManyToOne<Author.->"
    )]
    DependencyCycle { one: String, other: String },
    #[error("`{0}` is not an HTTP method")]
    InvalidMethod(String),
    #[error("`{path}` is not a valid path: {reason}")]
    InvalidPath { path: String, reason: String },
    #[error("the action `{0}` already exists")]
    ActionTaken(String),
    #[error(
        "`{0}` is neither a service of the project nor a parameter of config/services.rs: enter ? to see them"
    )]
    UnknownDependency(String),
    #[error("`{name}` names several services, give one's path: {paths}")]
    AmbiguousDependency { name: String, paths: String },
    #[error("{0} cannot depend on itself")]
    SelfDependency(String),
    #[error("{0}")]
    Answer(String),
    #[error("no answer: nothing was created")]
    Aborted,
    #[error("{path}: {source}")]
    Io { path: String, source: io::Error },
}

/// Errors are equal by kind and message; I/O errors by path and
/// [`io::ErrorKind`].
impl PartialEq for MakeError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Io { path: a, source: e }, Self::Io { path: b, source: f }) => {
                a == b && e.kind() == f.kind()
            }
            (Self::Io { .. }, _) | (_, Self::Io { .. }) => false,
            _ => {
                std::mem::discriminant(self) == std::mem::discriminant(other)
                    && self.to_string() == other.to_string()
            }
        }
    }
}

/// What a command did, relative to the project, and what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub next: String,
}

/// Printed as MakerBundle prints it: a line per file, then the next step.
impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for path in &self.created {
            writeln!(f, " created: {path}")?;
        }
        for path in &self.updated {
            writeln!(f, " updated: {path}")?;
        }
        write!(f, "\n {}", self.next)
    }
}

/// The project the commands write into: `CARGO_MANIFEST_DIR`, which `cargo
/// run` sets, or else the nearest directory from the current one holding
/// `Cargo.toml` and `src/lib.rs`.
pub fn project_dir() -> Result<PathBuf, MakeError> {
    let is_project =
        |dir: &Path| dir.join("Cargo.toml").is_file() && dir.join("src/lib.rs").is_file();
    if let Some(dir) = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from)
        && is_project(&dir)
    {
        return Ok(dir);
    }
    let current = std::env::current_dir().map_err(|_| MakeError::NoProject)?;
    current
        .ancestors()
        .find(|dir| is_project(dir))
        .map(Path::to_owned)
        .ok_or(MakeError::NoProject)
}

#[cfg(debug_assertions)]
/// The console commands; the container names them by this path.
pub mod commands {
    use std::io::{self, IsTerminal};

    use clap::{Arg, ArgAction, ArgMatches};
    use symfony_console::{Command, CommandError, CommandFuture};
    use symfony_container::service;

    use super::interact::{self, Prompt};
    use super::{MakeError, Report, project_dir};

    /// `make:controller [<Name>]`, asking for its actions in a terminal.
    #[service]
    pub struct MakeController;

    /// `make:service [<Name>] [--dependency D]...`, asking for its
    /// dependencies in a terminal.
    #[service]
    pub struct MakeService;

    /// `make:entity [<Name>] [--field name:Type]... [--remove property]...`,
    /// asking for its properties in a terminal; an existing entity is added
    /// to.
    #[service]
    pub struct MakeEntity;

    impl Command for MakeController {
        fn definition(&self) -> clap::Command {
            clap::Command::new("make:controller")
                .about("Creates a controller and its routes, listed in config/routes.rs")
                .arg(name_arg(
                    "The controller's name, for example Product or ProductController",
                ))
                .arg(no_interaction_arg(
                    "Asks nothing: the controller has one action, GET /<name>",
                ))
        }

        fn run(&self, args: ArgMatches) -> CommandFuture<'_> {
            let (name, interactive) = (name(&args), interactive(&args, false));
            Box::pin(async move {
                report(project_dir().and_then(|dir| {
                    if !interactive {
                        let name = name.ok_or(MakeError::Answer(
                            "the controller's name is required".to_owned(),
                        ))?;
                        return super::make_controller(&dir, &name, &[]);
                    }
                    let (name, actions) = interact::controller(&dir, name, &mut terminal())?;
                    super::make_controller(&dir, &name, &actions)
                }))
            })
        }
    }

    impl Command for MakeService {
        fn definition(&self) -> clap::Command {
            clap::Command::new("make:service")
                .about("Creates a #[service] struct in src/Service/ and its dependencies")
                .arg(name_arg("The service's name, for example Mailer"))
                .arg(
                    Arg::new("dependency")
                        .long("dependency")
                        .short('d')
                        .value_name("DEPENDENCY")
                        .action(ArgAction::Append)
                        .help("A service to inject (Greeter, or its path crate::service::greeter::Greeter) or a parameter of config/services.rs (app_name)"),
                )
                .arg(no_interaction_arg(
                    "Asks nothing: the dependencies are the --dependency ones",
                ))
        }

        fn run(&self, args: ArgMatches) -> CommandFuture<'_> {
            let dependencies = values(&args, "dependency");
            let name = name(&args);
            let interactive = interactive(&args, !dependencies.is_empty());
            Box::pin(async move {
                report(project_dir().and_then(|dir| {
                    if !interactive {
                        let name = name.ok_or(MakeError::Answer(
                            "the service's name is required".to_owned(),
                        ))?;
                        return super::make_service(&dir, &name, &dependencies);
                    }
                    let (name, dependencies) = interact::service(&dir, name, &mut terminal())?;
                    super::make_service(&dir, &name, &dependencies)
                }))
            })
        }
    }

    impl Command for MakeEntity {
        fn definition(&self) -> clap::Command {
            clap::Command::new("make:entity")
                .about("Creates or updates an entity in src/Entity/ and its repository in src/Repository/")
                .arg(name_arg("The entity's name, for example Product"))
                .arg(
                    Arg::new("field")
                        .long("field")
                        .short('f')
                        .value_name("NAME:TYPE")
                        .action(ArgAction::Append)
                        .help("A field besides `id: u64`, for example title or price:f64 (a field is a String unless typed), or a relation: author:ManyToOne<Author>, tags:ManyToMany<Tag>, profile:OneToOne<Profile>, books:OneToMany<Book>; a final ? makes a ManyToOne or a OneToOne nullable, .name names the other side and .- leaves it out"),
                )
                .arg(
                    Arg::new("remove")
                        .long("remove")
                        .short('r')
                        .value_name("PROPERTY")
                        .action(ArgAction::Append)
                        .help("A property of the existing entity to take out, with what was generated for it (a relation's queries and other side); given with a --field of the same name, it replaces it"),
                )
                .arg(no_interaction_arg(
                    "Asks nothing: the fields are the --field ones",
                ))
        }

        fn run(&self, args: ArgMatches) -> CommandFuture<'_> {
            let fields = values(&args, "field");
            let remove = values(&args, "remove");
            let name = name(&args);
            let interactive = interactive(&args, !fields.is_empty() || !remove.is_empty());
            Box::pin(async move {
                report(project_dir().and_then(|dir| {
                    if !interactive {
                        let name = name.ok_or(MakeError::Answer(
                            "the entity's name is required".to_owned(),
                        ))?;
                        return super::make_entity(&dir, &name, &fields, &remove);
                    }
                    let (name, fields, remove) = interact::entity(&dir, name, &mut terminal())?;
                    super::make_entity(&dir, &name, &fields, &remove)
                }))
            })
        }
    }

    fn name_arg(help: &'static str) -> Arg {
        Arg::new("name")
            .value_name("NAME")
            .help(format!("{help}; asked for in a terminal if missing"))
    }

    fn no_interaction_arg(help: &'static str) -> Arg {
        Arg::new("no-interaction")
            .long("no-interaction")
            .short('n')
            .action(ArgAction::SetTrue)
            .help(help)
    }

    fn name(args: &ArgMatches) -> Option<String> {
        args.get_one::<String>("name").cloned()
    }

    fn values(args: &ArgMatches, id: &str) -> Vec<String> {
        args.get_many::<String>(id)
            .map(|values| values.cloned().collect())
            .unwrap_or_default()
    }

    /// Questions are asked in a terminal, unless `--no-interaction` or the
    /// options already say what to make.
    fn interactive(args: &ArgMatches, given: bool) -> bool {
        !given && !args.get_flag("no-interaction") && io::stdin().is_terminal()
    }

    fn terminal() -> Prompt<io::StdinLock<'static>, io::Stdout> {
        Prompt::new(io::stdin().lock(), io::stdout())
    }

    /// Prints the report, or the error: the console hides a command's error
    /// (it may hold a secret), and this one holds none.
    fn report(outcome: Result<Report, MakeError>) -> Result<(), CommandError> {
        match outcome {
            Ok(report) => {
                println!("{report}");
                Ok(())
            }
            Err(error) => {
                eprintln!("[ERROR] {error}");
                Err(error.into())
            }
        }
    }
}
