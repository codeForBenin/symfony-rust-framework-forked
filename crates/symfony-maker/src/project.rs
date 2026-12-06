//! What the project has, read from its sources: the entities a relation can
//! target, and the services and parameters a new service can have
//! injected. The sources are read line by line, as the skeleton and the
//! generators write them: a `#[service]` followed by `pub struct Name`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::MakeError;
use crate::naming::to_snake;

/// The entities of `src/Entity/`, by type.
pub(crate) fn entities(project: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(&project.join("src/Entity"), &mut files);
    files.sort();
    files
        .iter()
        .filter(|file| file.file_name().is_some_and(|name| name != "mod.rs"))
        .filter_map(|file| fs::read_to_string(file).ok())
        .flat_map(|source| {
            source
                .lines()
                .filter_map(|line| line.trim().strip_prefix("pub struct "))
                .map(identifier)
                .collect::<Vec<_>>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// What a service can have injected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dependency {
    /// Another `#[service]`, by the path of its type:
    /// `crate::service::greeter::Greeter`.
    Service { path: String },
    /// A field of the `#[parameters]` struct of `config/services.rs`.
    Parameter { name: String, ty: String },
}

impl Dependency {
    /// The field it becomes: `greeter` for `Greeter`, the parameter's name.
    pub fn field(&self) -> String {
        match self {
            Self::Service { path } => to_snake(type_name(path)),
            Self::Parameter { name, .. } => name.clone(),
        }
    }

    /// `greeter: Arc<Greeter>` or `app_name: String (parameter)`.
    pub fn describe(&self) -> String {
        match self {
            Self::Service { path } => format!("{}: Arc<{}>", self.field(), type_name(path)),
            Self::Parameter { name, ty } => format!("{name}: {ty} (parameter)"),
        }
    }
}

/// `Greeter` for `crate::service::greeter::Greeter`.
pub(crate) fn type_name(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// The services and parameters of the project.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Injectable {
    /// The `#[service]` structs under `src/`, but the console commands of
    /// `src/Command/`, by path.
    pub services: Vec<String>,
    /// The fields of the `#[parameters]` struct of `config/services.rs`.
    pub parameters: Vec<(String, String)>,
}

impl Injectable {
    pub fn find(project: &Path) -> Self {
        let src = project.join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        files.sort();
        let mut found = Self::default();
        for file in files {
            let Ok(relative) = file.strip_prefix(&src) else {
                continue;
            };
            if relative.starts_with("Command") {
                continue;
            }
            let (Some(module), Ok(source)) = (module_path(relative), fs::read_to_string(&file))
            else {
                continue;
            };
            for name in attributed_structs(&source, "#[service]") {
                found.services.push(format!("{module}::{name}"));
            }
        }
        if let Ok(source) = fs::read_to_string(project.join("config/services.rs")) {
            found.parameters = struct_fields(&source, "#[parameters]");
        }
        found
    }

    /// The dependency `input` names: a parameter, a service by its type
    /// (`Greeter` or `greeter`), or by its path when two share a name.
    /// `own` is the service being made, which cannot depend on itself.
    pub fn resolve(&self, input: &str, own: &str) -> Result<Dependency, MakeError> {
        let input = input.trim();
        if let Some((name, ty)) = self.parameters.iter().find(|(name, _)| name == input) {
            return Ok(Dependency::Parameter {
                name: name.clone(),
                ty: ty.clone(),
            });
        }
        if to_snake(input) == to_snake(own) {
            return Err(MakeError::SelfDependency(own.to_owned()));
        }
        let matching: Vec<&String> = self
            .services
            .iter()
            .filter(|path| path.as_str() == input || to_snake(type_name(path)) == to_snake(input))
            .collect();
        match matching.as_slice() {
            [] => Err(MakeError::UnknownDependency(input.to_owned())),
            [path] => Ok(Dependency::Service {
                path: (*path).clone(),
            }),
            many => Err(MakeError::AmbiguousDependency {
                name: input.to_owned(),
                paths: many
                    .iter()
                    .map(|path| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            }),
        }
    }

    /// The list `?` shows.
    pub(crate) fn list(&self) -> String {
        let mut list = String::from("\n Services (injected as Arc<T>)\n");
        if self.services.is_empty() {
            list.push_str("   none\n");
        }
        for path in &self.services {
            list.push_str(&format!("   {:<20} {path}\n", type_name(path)));
        }
        list.push_str("\n Parameters of config/services.rs\n");
        if self.parameters.is_empty() {
            list.push_str("   none\n");
        }
        for (name, ty) in &self.parameters {
            list.push_str(&format!("   {name:<20} {ty}\n"));
        }
        list
    }
}

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// `Service/greeter.rs` to `crate::service::greeter`: a directory is
/// PascalCase, its module snake_case (`src/lib.rs` maps them).
fn module_path(relative: &Path) -> Option<String> {
    let parts: Vec<String> = relative
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    let (file, dirs) = parts.split_last()?;
    let mut path = vec!["crate".to_owned()];
    path.extend(dirs.iter().map(|dir| to_snake(dir)));
    let stem = file.strip_suffix(".rs")?;
    if !matches!(stem, "mod" | "lib" | "main") {
        path.push(stem.to_owned());
    }
    Some(path.join("::"))
}

fn identifier(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// The `pub struct`s right after `attribute`; doc comments, attributes and
/// blank lines may come between.
fn attributed_structs(source: &str, attribute: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let mut names = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if *line != attribute {
            continue;
        }
        let declaration = lines[i + 1..]
            .iter()
            .find(|l| !l.is_empty() && !l.starts_with("#[") && !l.starts_with("//"));
        if let Some(rest) = declaration.and_then(|l| l.strip_prefix("pub struct ")) {
            let name = identifier(rest);
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

/// The `pub name: Type` fields of the struct after `attribute`.
fn struct_fields(source: &str, attribute: &str) -> Vec<(String, String)> {
    let Some(start) = source.find(attribute) else {
        return Vec::new();
    };
    let Some(open) = source[start..].find('{') else {
        return Vec::new();
    };
    let body = &source[start + open + 1..];
    let body = &body[..body.find("\n}").unwrap_or(body.len())];
    body.lines()
        .filter_map(|line| line.trim().strip_prefix("pub "))
        .filter_map(|field| field.split_once(':'))
        .map(|(name, ty)| {
            (
                name.trim().to_owned(),
                ty.trim().trim_end_matches(',').trim().to_owned(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn injectable() -> Injectable {
        Injectable {
            services: vec![
                "crate::service::greeter::Greeter".to_owned(),
                "crate::service::mailer::Mailer".to_owned(),
                "crate::security::greeter::Greeter".to_owned(),
            ],
            parameters: vec![("app_name".to_owned(), "String".to_owned())],
        }
    }

    #[test]
    fn a_dependency_is_a_service_or_a_parameter() {
        let injectable = injectable();
        assert_eq!(
            injectable.resolve("mailer", "Notifier"),
            Ok(Dependency::Service {
                path: "crate::service::mailer::Mailer".to_owned()
            })
        );
        assert_eq!(
            injectable.resolve("crate::security::greeter::Greeter", "Notifier"),
            Ok(Dependency::Service {
                path: "crate::security::greeter::Greeter".to_owned()
            })
        );
        assert_eq!(
            injectable.resolve("app_name", "Notifier"),
            Ok(Dependency::Parameter {
                name: "app_name".to_owned(),
                ty: "String".to_owned()
            })
        );
        assert!(matches!(
            injectable.resolve("Greeter", "Notifier"),
            Err(MakeError::AmbiguousDependency { .. })
        ));
        assert_eq!(
            injectable.resolve("Clock", "Notifier"),
            Err(MakeError::UnknownDependency("Clock".to_owned()))
        );
        assert_eq!(
            injectable.resolve("mailer", "Mailer"),
            Err(MakeError::SelfDependency("Mailer".to_owned()))
        );
    }

    #[test]
    fn services_and_parameters_are_read_from_the_sources() {
        let source = "use x;\n\n/// Doc.\n#[service]\n#[derive(Debug)]\npub struct Greeter {\n}\n\n#[service]\npub struct Clock;\n";
        assert_eq!(
            attributed_structs(source, "#[service]"),
            ["Greeter", "Clock"]
        );
        let parameters = "#[parameters]\n#[derive(Config)]\npub struct Parameters {\n    #[env(\"APP_NAME\", default = \"x\")]\n    pub app_name: String,\n    pub port: u16,\n}\n";
        assert_eq!(
            struct_fields(parameters, "#[parameters]"),
            [
                ("app_name".to_owned(), "String".to_owned()),
                ("port".to_owned(), "u16".to_owned())
            ]
        );
        assert_eq!(
            module_path(Path::new("Repository/book_repository.rs")).unwrap(),
            "crate::repository::book_repository"
        );
        assert_eq!(
            module_path(Path::new("EventSubscriber/mod.rs")).unwrap(),
            "crate::event_subscriber"
        );
    }
}
