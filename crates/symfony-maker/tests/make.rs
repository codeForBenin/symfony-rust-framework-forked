//! End to end: the generators run on copies of `tests/fixtures/project`,
//! a project with the skeleton's layout, which is then built and run.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use symfony_maker::{Action, MakeError, make_controller, make_entity, make_service};

fn framework() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn target_dir() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("maker-target")
}

/// A fresh copy of the fixture project named `name`, its `symfony`
/// dependency pointing at this framework, with the framework's lock file
/// so Cargo resolves the same versions.
fn project(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove the previous copy");
    }
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project"),
        &dir,
    );
    let manifest = dir.join("Cargo.toml");
    let symfony = framework().join("crates/symfony");
    let content = read(&manifest).replace("{symfony}", &symfony.display().to_string());
    fs::write(&manifest, content).expect("write Cargo.toml");
    fs::copy(framework().join("Cargo.lock"), dir.join("Cargo.lock")).expect("copy Cargo.lock");
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create the copy");
    for entry in fs::read_dir(from).expect("read the fixture") {
        let entry = entry.expect("read the fixture");
        let destination = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &destination);
        } else {
            fs::copy(entry.path(), destination).expect("copy a fixture file");
        }
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn assert_success(output: &Output, what: &str) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{what} must succeed:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// The project after `make:controller ProductController`, a `PostController`
/// with three actions, `make:service Mailer` and `Notifier` (two services
/// injected), `make:entity Product --field title --field price:f64` and
/// entities related every way, built once: its directory and its
/// `bin/console`.
fn generated() -> &'static (PathBuf, PathBuf) {
    static GENERATED: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    GENERATED.get_or_init(|| {
        let dir = project("maker-generated");
        make_controller(&dir, "ProductController", &[]).expect("make:controller");
        make_controller(
            &dir,
            "Post",
            &[
                Action::new("index", "", "/posts").expect("index"),
                Action::new("show", "GET, HEAD", r"/posts/{id<\d+>}").expect("show"),
                Action::new("comment", "POST", "/posts/{id}/comments/{author}").expect("comment"),
            ],
        )
        .expect("make:controller with actions");
        make_service(&dir, "Mailer", &[]).expect("make:service");
        make_service(&dir, "Notifier", &strings(&["mailer", "Greeter"]))
            .expect("make:service with dependencies");
        make_entity(&dir, "Product", &strings(&["title", "price:f64"]), &[]).expect("make:entity");
        for (entity, fields) in RELATED {
            make_entity(&dir, entity, &strings(fields), &[])
                .unwrap_or_else(|error| panic!("make:entity {entity}: {error}"));
        }
        fs::create_dir_all(dir.join("tests")).expect("create tests/");
        fs::write(dir.join("tests/relations.rs"), RELATIONS_TEST).expect("write the test");
        let output = Command::new(std::env::var("CARGO").expect("cargo test sets CARGO"))
            .args(["build", "--quiet", "--color", "never", "--manifest-path"])
            .arg(dir.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(target_dir())
            .output()
            .expect("run cargo build");
        assert_success(&output, "building the generated project");
        let console = target_dir().join("debug/console");
        (dir, console)
    })
}

/// Entities related every way, made in this order.
const RELATED: &[(&str, &[&str])] = &[
    ("Author", &["name"]),
    ("Image", &[]),
    (
        "Book",
        &[
            "title",
            "author:ManyToOne<Author>",
            "cover:OneToOne<Image>?",
        ],
    ),
    ("Tag", &["label", "books:ManyToMany<Book>"]),
    ("Publisher", &["name", "books:OneToMany<Book>"]),
    (
        "Folder",
        &[
            "parent:ManyToOne<Folder>?",
            "children:OneToMany<Folder.parent>",
        ],
    ),
];

/// Run in the generated project: each relation is followed both ways,
/// through the repositories the container builds.
const RELATIONS_TEST: &str = r#"
use std::collections::HashMap;

use app::entity::{Author, Book, Folder, Publisher, Tag};
use app::repository::{
    AuthorRepository, BookRepository, FolderRepository, ImageRepository, PublisherRepository,
    TagRepository,
};
use symfony::config::Environment;

#[test]
fn relations_are_followed_both_ways() {
    let env = Environment::load_from(HashMap::new(), env!("CARGO_MANIFEST_DIR"))
        .expect("the environment loads");
    let container = app::Container::build(&env).expect("the container builds");
    let authors = container.get::<AuthorRepository>();
    let books = container.get::<BookRepository>();
    let images = container.get::<ImageRepository>();
    let tags = container.get::<TagRepository>();
    let publishers = container.get::<PublisherRepository>();
    let folders = container.get::<FolderRepository>();

    authors.save(Author { id: 1, name: "Ada".into() });
    let book = |id, author_id, cover_id, publisher_id| Book {
        id,
        title: format!("Book {id}"),
        author_id,
        cover_id,
        publisher_id,
    };
    books.save(book(1, 1, Some(5), Some(7)));
    books.save(book(2, 1, None, None));
    books.save(book(3, 2, None, Some(7)));
    assert_eq!(books.find_by_author(1).len(), 2);
    assert_eq!(authors.find_books(1).len(), 2);
    assert_eq!(books.find_one_by_cover(5).map(|book| book.id), Some(1));
    assert_eq!(images.find_book(5).map(|book| book.id), Some(1));
    assert_eq!(images.find_book(6).map(|book| book.id), None);

    tags.save(Tag { id: 1, label: "rust".into(), book_ids: vec![1, 3] });
    assert_eq!(tags.find_by_book(3)[0].id, 1);
    assert_eq!(books.find_tags(3)[0].label, "rust");

    publishers.save(Publisher { id: 7, name: "P".into() });
    assert_eq!(books.find_by_publisher(7).len(), 2);
    assert_eq!(publishers.find_books(7).len(), 2);

    folders.save(Folder { id: 1, parent_id: None });
    folders.save(Folder { id: 2, parent_id: Some(1) });
    assert_eq!(folders.find_children(1)[0].id, 2);
    assert_eq!(folders.find_by_parent(1)[0].id, 2);
}
"#;

/// Runs the generated project's `bin/console` on `project`.
fn console(project: &Path, args: &[&str]) -> Output {
    Command::new(&generated().1)
        .args(args)
        .env("CARGO_MANIFEST_DIR", project)
        .output()
        .expect("run bin/console")
}

#[test]
fn generated_project_compiles() {
    let (dir, _) = generated();
    assert!(dir.join("src/Controller/product.rs").is_file());
    assert!(dir.join("src/Service/mailer.rs").is_file());
    assert!(dir.join("src/Entity/product.rs").is_file());
    assert!(dir.join("src/Repository/product_repository.rs").is_file());
}

#[test]
fn generated_controller_is_routed() {
    let (dir, _) = generated();
    let routes = assert_success(&console(dir, &["debug:router"]), "debug:router");
    assert!(routes.contains("product_index"), "{routes}");
    assert!(routes.contains("/product"), "{routes}");
    for route in ["post_index", "post_show", "post_comment"] {
        assert!(routes.contains(route), "{routes}");
    }
    assert!(routes.contains("GET|HEAD"), "{routes}");
    assert!(routes.contains("/posts/{id}/comments/{author}"), "{routes}");
}

#[test]
fn generated_service_has_its_dependencies() {
    let (dir, _) = generated();
    let notifier = read(&dir.join("src/Service/notifier.rs"));
    assert!(notifier.contains("pub mailer: Arc<Mailer>,"), "{notifier}");
    assert!(
        notifier.contains("pub greeter: Arc<Greeter>,"),
        "{notifier}"
    );
}

#[test]
fn generated_relations_are_followed_both_ways() {
    let (dir, _) = generated();
    let output = Command::new(std::env::var("CARGO").expect("cargo test sets CARGO"))
        .args(["test", "--quiet", "--color", "never", "--test", "relations"])
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target_dir())
        .output()
        .expect("run cargo test");
    assert_success(&output, "the relations test of the generated project");
}

#[test]
fn an_existing_entity_is_added_to_and_its_properties_removed() {
    let dir = project("maker-edited");
    let make = |entity: &str, fields: &[&str], remove: &[&str]| {
        make_entity(&dir, entity, &strings(fields), &strings(remove))
            .unwrap_or_else(|error| panic!("make:entity {entity}: {error}"))
    };
    make("Author", &["name"], &[]);
    make("Book", &["title", "author:ManyToOne<Author>"], &[]);
    make("Publisher", &["name", "books:OneToMany<Book>"], &[]);
    let book = || read(&dir.join("src/Entity/book.rs"));
    let book_repository = || read(&dir.join("src/Repository/book_repository.rs"));
    let author_repository = || read(&dir.join("src/Repository/author_repository.rs"));
    let publisher_repository = || read(&dir.join("src/Repository/publisher_repository.rs"));
    assert!(author_repository().contains("fn find_books("));

    // Replaced: removed, then added with its new type.
    let report = make("Book", &["title:Option<String>"], &["title"]);
    assert_eq!(report.updated, ["src/Entity/book.rs"]);
    assert!(book().contains("pub title: Option<String>,"), "{}", book());

    // A ManyToOne goes with its query and the other side.
    make("Book", &[], &["author"]);
    assert!(!book().contains("author_id"), "{}", book());
    assert!(!book_repository().contains("find_by_author"));
    let author = author_repository();
    assert!(
        !author.contains("find_books") && !author.contains("BookRepository"),
        "{author}"
    );
    assert!(!author.contains("Arc"), "{author}");

    // A OneToMany: its method; the field of Book stays, removed from Book.
    make("Publisher", &[], &["books"]);
    let publisher = publisher_repository();
    assert!(
        !publisher.contains("find_books") && !publisher.contains("book_repository"),
        "{publisher}"
    );
    assert!(book().contains("publisher_id"));
    make("Book", &[], &["publisher"]);
    assert!(!book().contains("publisher_id") && !book_repository().contains("find_by_publisher"));

    // Added to: a field and a relation.
    make(
        "Author",
        &["bio:Option<String>", "books:OneToMany<Book>"],
        &[],
    );
    assert!(read(&dir.join("src/Entity/author.rs")).contains("pub bio: Option<String>,"));
    assert!(author_repository().contains("fn find_books("));
    assert!(book().contains("pub author_id: Option<u64>,"));

    assert_eq!(
        make_entity(&dir, "Book", &[], &[]),
        Err(MakeError::NothingToChange("Book".to_owned()))
    );
    assert_eq!(
        make_entity(&dir, "Book", &[], &strings(&["isbn"])),
        Err(MakeError::NoProperty {
            owner: "Book".to_owned(),
            property: "isbn".to_owned()
        })
    );
    assert_eq!(
        make_entity(&dir, "Book", &strings(&["title"]), &[]),
        Err(MakeError::FieldTaken {
            owner: "Book".to_owned(),
            field: "title".to_owned()
        })
    );

    let output = Command::new(std::env::var("CARGO").expect("cargo test sets CARGO"))
        .args(["build", "--color", "never", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target_dir())
        .output()
        .expect("run cargo build");
    assert_success(&output, "building the edited project");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("warning"), "{stderr}");
}

#[test]
fn a_relation_to_an_unknown_entity_changes_no_file() {
    let dir = project("maker-unknown-entity");
    assert_eq!(
        make_entity(&dir, "Book", &strings(&["author:ManyToOne<Author>"]), &[]),
        Err(MakeError::UnknownEntity("Author".to_owned()))
    );
    assert!(!dir.join("src/Entity/book.rs").exists());
}

#[test]
fn a_field_type_out_of_the_list_changes_no_file() {
    let dir = project("maker-invalid-type");
    let entities = read(&dir.join("src/Entity/mod.rs"));
    assert_eq!(
        make_entity(
            &dir,
            "Book",
            &strings(&["title:String }\nfn owned() {}"]),
            &[]
        ),
        Err(MakeError::InvalidType {
            field: "title".to_owned(),
            ty: "String }\nfn owned() {}".to_owned(),
        })
    );
    assert!(!dir.join("src/Entity/book.rs").exists());
    assert!(!dir.join("src/Repository/book_repository.rs").exists());
    assert_eq!(read(&dir.join("src/Entity/mod.rs")), entities);
}

#[test]
fn two_repositories_cannot_hold_each_other() {
    let dir = project("maker-cycle");
    make_entity(&dir, "Author", &[], &[]).expect("make:entity Author");
    let repository = read(&dir.join("src/Repository/author_repository.rs"));
    assert_eq!(
        make_entity(
            &dir,
            "Book",
            &strings(&["author:ManyToOne<Author>", "fans:OneToMany<Author>"]),
            &[]
        ),
        Err(MakeError::DependencyCycle {
            one: "BookRepository".to_owned(),
            other: "AuthorRepository".to_owned()
        })
    );
    assert_eq!(
        read(&dir.join("src/Repository/author_repository.rs")),
        repository
    );
    make_entity(
        &dir,
        "Book",
        &strings(&["author:ManyToOne<Author.->", "fans:OneToMany<Author>"]),
        &[],
    )
    .expect("make:entity Book with no other side");
}

#[test]
fn generated_service_and_repository_are_autowired() {
    let (dir, _) = generated();
    let services = assert_success(&console(dir, &["debug:container"]), "debug:container");
    assert!(services.contains("Mailer"), "{services}");
    assert!(services.contains("ProductRepository"), "{services}");
}

#[test]
fn console_has_the_make_commands() {
    let (dir, _) = generated();
    let help = assert_success(&console(dir, &["--help"]), "--help");
    for command in ["make:controller", "make:service", "make:entity"] {
        assert!(help.contains(&format!("  {command} ")), "{help}");
    }
}

#[test]
fn make_command_writes_into_the_project_it_runs_on() {
    let dir = project("maker-console");
    let stdout = assert_success(
        &console(&dir, &["make:service", "AuditLog"]),
        "make:service AuditLog",
    );
    assert!(
        stdout.starts_with(" created: src/Service/audit_log.rs\n updated: src/Service/mod.rs\n"),
        "{stdout}"
    );
    assert!(read(&dir.join("src/Service/mod.rs")).contains("pub use audit_log::AuditLog;"));
}

#[test]
fn make_command_prints_why_it_failed() {
    let dir = project("maker-console-error");
    let output = console(&dir, &["make:controller", "2fa"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("[ERROR] `2fa` is not a valid name"),
        "{stderr}"
    );
}

#[test]
fn an_existing_file_is_not_overwritten() {
    let dir = project("maker-exists");
    make_service(&dir, "Mailer", &[]).expect("first make:service");
    fs::write(dir.join("src/Service/mailer.rs"), "// mine\n").expect("edit the service");
    assert_eq!(
        make_service(&dir, "mailer", &[]),
        Err(MakeError::Exists("src/Service/mailer.rs".to_owned()))
    );
    assert_eq!(read(&dir.join("src/Service/mailer.rs")), "// mine\n");
}

#[test]
fn a_failing_command_changes_no_file() {
    let dir = project("maker-atomic");
    fs::remove_file(dir.join("src/Repository/mod.rs")).expect("remove src/Repository/mod.rs");
    let entities = read(&dir.join("src/Entity/mod.rs"));
    assert_eq!(
        make_entity(&dir, "Product", &[], &[]),
        Err(MakeError::Missing("src/Repository/mod.rs".to_owned()))
    );
    assert!(!dir.join("src/Entity/product.rs").exists());
    assert_eq!(read(&dir.join("src/Entity/mod.rs")), entities);
}

#[test]
fn a_route_is_listed_once() {
    let dir = project("maker-route-once");
    fs::write(
        dir.join("config/routes.rs"),
        read(&dir.join("config/routes.rs")).replace(
            "controller::home::index",
            "controller::home::index, controller::product::index",
        ),
    )
    .expect("list the route");
    assert_eq!(
        make_controller(&dir, "Product", &[]),
        Err(MakeError::AlreadyRouted(
            "controller::product::index".to_owned()
        ))
    );
    assert!(!dir.join("src/Controller/product.rs").exists());
}

/// The commands write into the sources: a build without debug assertions,
/// as a release build, has none of them.
#[test]
fn a_build_without_debug_assertions_has_no_make_command() {
    let dir = project("maker-no-debug");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("maker-target-no-debug");
    let output = Command::new(std::env::var("CARGO").expect("cargo test sets CARGO"))
        .args(["run", "--quiet", "--color", "never", "--config"])
        .arg("profile.dev.debug-assertions=false")
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target)
        .args(["--", "--help"])
        .output()
        .expect("run cargo run");
    let help = assert_success(&output, "console --help without debug assertions");
    assert!(help.contains("  serve "), "{help}");
    assert!(!help.contains("make:"), "{help}");
}
