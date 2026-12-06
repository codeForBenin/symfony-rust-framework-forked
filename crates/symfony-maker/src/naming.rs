//! What the commands are given: names, as a module (`product_category`) and
//! a type (`ProductCategory`), the fields of `make:entity` and the actions
//! of `make:controller`.

use crate::MakeError;

/// Strict and reserved keywords, which cannot name a module or a field.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// The types a field of `make:entity` may have, besides an `Option` of
/// one of them; the prompt offers the same list.
pub(crate) const FIELD_TYPE_NAMES: &[&str] = &[
    "String",
    "bool",
    "i32",
    "i64",
    "u32",
    "u64",
    "f32",
    "f64",
    "char",
    "Vec<String>",
];

/// Allows one of [`FIELD_TYPE_NAMES`], or a single `Option` of one: the
/// type is pasted into the entity's struct, so nothing else may get in.
pub(crate) fn check_field_type(field: &str, ty: &str) -> Result<(), MakeError> {
    let inner = ty
        .strip_prefix("Option<")
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or(ty);
    if FIELD_TYPE_NAMES.contains(&inner) {
        Ok(())
    } else {
        Err(MakeError::InvalidType {
            field: field.to_owned(),
            ty: ty.to_owned(),
        })
    }
}

/// A name given on the command line, as a module and as a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// `product_category`: the module, the file and the route name.
    pub snake: String,
    /// `ProductCategory`: the type.
    pub pascal: String,
}

impl Names {
    /// Reads `ProductCategory`, `productCategory`, `product_category` or
    /// `product-category`.
    pub fn parse(input: &str) -> Result<Self, MakeError> {
        let snake = to_snake(input.trim());
        check_identifier(&snake, input)?;
        let pascal = to_pascal(&snake);
        Ok(Self { snake, pascal })
    }
}

/// A field of `make:entity`: `price:f64`, or `title` for a `String`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
}

impl Field {
    pub fn parse(input: &str) -> Result<Self, MakeError> {
        let (name, ty) = input.split_once(':').unwrap_or((input, "String"));
        let (name, ty) = (name.trim(), ty.trim());
        check_identifier(name, name)?;
        if name == "id" {
            return Err(MakeError::IdField);
        }
        if ty.is_empty() {
            return Err(MakeError::MissingType(name.to_owned()));
        }
        Ok(Self {
            name: name.to_owned(),
            ty: ty.to_owned(),
        })
    }
}

pub(crate) fn check_identifier(snake: &str, input: &str) -> Result<(), MakeError> {
    let valid = snake.starts_with(|c: char| c.is_ascii_lowercase())
        && snake
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !snake.contains("__")
        && !snake.ends_with('_');
    if !valid {
        return Err(MakeError::InvalidName(input.to_owned()));
    }
    if KEYWORDS.contains(&snake) {
        return Err(MakeError::Keyword(input.to_owned()));
    }
    Ok(())
}

/// A word starts at an uppercase letter that follows a lowercase letter or
/// a digit, or that begins a word after an acronym (`APIClient`: `api`,
/// `client`); `-` and spaces separate words too.
pub(crate) fn to_snake(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut snake = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '-' || c == ' ' {
            snake.push('_');
        } else if c.is_ascii_uppercase() {
            let previous = i.checked_sub(1).map(|p| chars[p]);
            let next = chars.get(i + 1);
            let starts_word = previous.is_some_and(|p| {
                p.is_ascii_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_ascii_uppercase() && next.is_some_and(char::is_ascii_lowercase))
            });
            if starts_word && !snake.ends_with('_') {
                snake.push('_');
            }
            snake.push(c.to_ascii_lowercase());
        } else {
            snake.push(c);
        }
    }
    snake
}

pub(crate) fn to_pascal(snake: &str) -> String {
    snake
        .split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect()
}

/// `ProductController`, `product_controller` or `Product` to `product`: a
/// `Controller` suffix is dropped, as the module names say what they hold.
pub(crate) fn controller_names(input: &str) -> Result<Names, MakeError> {
    let input = input.trim();
    let trimmed = input
        .strip_suffix("Controller")
        .or_else(|| input.strip_suffix("_controller"))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(input);
    Names::parse(trimmed)
}

/// `tags` to `tag`, `categories` to `category`; a name that does not end in
/// a plural `s` (`status`, `address`) stays as it is.
pub(crate) fn singular(name: &str) -> String {
    if let Some(stem) = name.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = name.strip_suffix("es").filter(|stem| {
        ["s", "x", "z", "ch", "sh"]
            .iter()
            .any(|end| stem.ends_with(end))
    }) {
        stem.to_owned()
    } else if name.ends_with("ss") || name.ends_with("us") {
        name.to_owned()
    } else {
        name.strip_suffix('s').unwrap_or(name).to_owned()
    }
}

/// `book` to `books`, `category` to `categories`, `box` to `boxes`.
pub(crate) fn plural(name: &str) -> String {
    if let Some(stem) = name.strip_suffix('y')
        && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
    {
        return format!("{stem}ies");
    }
    if ["s", "x", "z", "ch", "sh"]
        .iter()
        .any(|end| name.ends_with(end))
    {
        return format!("{name}es");
    }
    format!("{name}s")
}

/// The HTTP methods an action can answer.
pub const HTTP_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// An action of `make:controller`: a handler, its methods and its route
/// path, whose placeholders (`{id}`, `{id<\d+>}`) the handler extracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub methods: Vec<String>,
    pub path: String,
}

impl Action {
    /// `methods` separated by commas or spaces, `GET` if empty; `path`
    /// starting with `/`.
    pub fn new(name: &str, methods: &str, path: &str) -> Result<Self, MakeError> {
        let name = to_snake(name.trim());
        check_identifier(&name, &name)?;
        let methods = parse_methods(methods)?;
        let path = path.trim().to_owned();
        path_params(&path)?;
        Ok(Self {
            name,
            methods,
            path,
        })
    }

    /// The action a controller has when none is given: `index`, `GET
    /// /<name>`.
    pub(crate) fn index(controller: &Names) -> Self {
        Self {
            name: "index".to_owned(),
            methods: vec!["GET".to_owned()],
            path: Self::default_path(controller, "index"),
        }
    }

    /// `/product` for `index`, `/product/<action>` for another action.
    pub(crate) fn default_path(controller: &Names, action: &str) -> String {
        let base = format!("/{}", controller.snake.replace('_', "-"));
        if action == "index" {
            base
        } else {
            format!("{base}/{}", action.replace('_', "-"))
        }
    }
}

/// `get, post` to `["GET", "POST"]`; empty is `GET`.
pub(crate) fn parse_methods(input: &str) -> Result<Vec<String>, MakeError> {
    let mut methods: Vec<String> = Vec::new();
    for method in input
        .split([',', ' '])
        .filter(|method| !method.is_empty())
        .map(str::to_ascii_uppercase)
    {
        if !HTTP_METHODS.contains(&method.as_str()) {
            return Err(MakeError::InvalidMethod(method));
        }
        if !methods.contains(&method) {
            methods.push(method);
        }
    }
    if methods.is_empty() {
        methods.push("GET".to_owned());
    }
    Ok(methods)
}

/// The placeholders of a route path: `id` for `{id}`, `{id<\d+>}` or
/// `{id?1}`.
pub(crate) fn path_params(path: &str) -> Result<Vec<String>, MakeError> {
    let invalid = |reason: &str| MakeError::InvalidPath {
        path: path.to_owned(),
        reason: reason.to_owned(),
    };
    if !path.starts_with('/') {
        return Err(invalid("it must start with `/`"));
    }
    if path.contains('"') || path.contains(char::is_whitespace) {
        return Err(invalid("it must hold no quote and no space"));
    }
    let mut params: Vec<String> = Vec::new();
    let mut rest = path;
    while let Some(open) = rest.find('{') {
        let close = open
            + rest[open..]
                .find('}')
                .ok_or_else(|| invalid("a `{` is not closed"))?;
        let name = rest[open + 1..close]
            .split(['<', '?'])
            .next()
            .unwrap_or_default()
            .to_owned();
        if check_identifier(&name, &name).is_err() {
            return Err(invalid(&format!("`{{{name}}}` is not a valid placeholder")));
        }
        if params.contains(&name) {
            return Err(invalid(&format!("`{{{name}}}` is there twice")));
        }
        params.push(name);
        rest = &rest[close + 1..];
    }
    if rest.contains('}') {
        return Err(invalid("a `}` is not opened"));
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(snake: &str, pascal: &str) -> Names {
        Names {
            snake: snake.to_owned(),
            pascal: pascal.to_owned(),
        }
    }

    #[test]
    fn every_casing_gives_the_same_names() {
        for input in [
            "ProductCategory",
            "productCategory",
            "product_category",
            "product-category",
        ] {
            assert_eq!(
                Names::parse(input),
                Ok(names("product_category", "ProductCategory"))
            );
        }
    }

    #[test]
    fn an_acronym_is_one_word() {
        assert_eq!(
            Names::parse("APIClient"),
            Ok(names("api_client", "ApiClient"))
        );
        assert_eq!(
            Names::parse("Oauth2Token"),
            Ok(names("oauth2_token", "Oauth2Token"))
        );
    }

    #[test]
    fn a_name_must_make_an_identifier() {
        for input in ["", "2fa", "product!", "_product", "product__category"] {
            assert_eq!(
                Names::parse(input),
                Err(MakeError::InvalidName(input.to_owned()))
            );
        }
        assert_eq!(
            Names::parse("Type"),
            Err(MakeError::Keyword("Type".to_owned()))
        );
    }

    #[test]
    fn a_controller_suffix_is_dropped() {
        for input in ["ProductController", "product_controller", "Product"] {
            assert_eq!(controller_names(input), Ok(names("product", "Product")));
        }
        assert_eq!(
            controller_names("Controller"),
            Ok(names("controller", "Controller"))
        );
    }

    #[test]
    fn plural_and_singular() {
        for (one, many) in [
            ("book", "books"),
            ("category", "categories"),
            ("box", "boxes"),
            ("day", "days"),
        ] {
            assert_eq!(plural(one), many);
            assert_eq!(singular(many), one);
        }
        assert_eq!(singular("status"), "status");
        assert_eq!(singular("statuses"), "status");
        assert_eq!(singular("address"), "address");
    }

    #[test]
    fn an_action_checks_its_methods_and_path() {
        assert_eq!(
            Action::new("Show", "get, head get", r"/posts/{id<\d+>}"),
            Ok(Action {
                name: "show".to_owned(),
                methods: vec!["GET".to_owned(), "HEAD".to_owned()],
                path: r"/posts/{id<\d+>}".to_owned(),
            })
        );
        assert_eq!(Action::new("list", "", "/posts").unwrap().methods, ["GET"]);
        assert_eq!(
            Action::new("show", "FETCH", "/posts"),
            Err(MakeError::InvalidMethod("FETCH".to_owned()))
        );
        for path in [
            "posts",
            "/a/{id",
            "/a/id}",
            "/a/{1x}",
            "/a/{id}/{id}",
            "/a b",
        ] {
            assert!(
                matches!(
                    Action::new("show", "", path),
                    Err(MakeError::InvalidPath { .. })
                ),
                "{path}"
            );
        }
        assert_eq!(
            path_params("/posts/{year<\\d+>}/{slug}/{page?1}").unwrap(),
            ["year", "slug", "page"]
        );
    }

    #[test]
    fn a_field_is_a_string_unless_typed() {
        let field = |name: &str, ty: &str| Field {
            name: name.to_owned(),
            ty: ty.to_owned(),
        };
        assert_eq!(Field::parse("title"), Ok(field("title", "String")));
        assert_eq!(Field::parse("price: f64"), Ok(field("price", "f64")));
        assert_eq!(
            Field::parse("tags:Vec<String>"),
            Ok(field("tags", "Vec<String>"))
        );
        assert_eq!(Field::parse("id:u64"), Err(MakeError::IdField));
        assert_eq!(
            Field::parse("price:"),
            Err(MakeError::MissingType("price".to_owned()))
        );
    }
}
