//! The framework in one crate, the equivalent of `symfony/framework-bundle` (US-1.0, DEV-SFR-78).
//!
//! An application depends on `symfony` alone: every component is a module
//! of this crate ([`container`], [`routing`], [`http_kernel`], [`config`],
//! [`console`], [`clock`], [`log`], [`error`], [`server`], and [`test`] for
//! tests). An optional brick is a Cargo feature whose module does not exist
//! without it: `monolog` (on by default) gives [`log`], Monolog-style
//! channels, handlers and processors (DEV-SFR-80); `stopwatch` (on by
//! default, DEV-SFR-79) adds [`stopwatch`]; `profiler` (off by default,
//! DEV-SFR-81) adds `profiler`; `maker` (off by default) adds `maker`, the
//! `make:controller`, `make:service` and `make:entity` commands of debug
//! builds.
//!
//! ```toml
//! [dependencies]
//! symfony = { path = "..." }
//!
//! [build-dependencies]
//! symfony = { path = "...", default-features = false, features = ["build"] }
//! ```
//!
//! The build script is one line, `symfony::build();`, and the crate root
//! includes the generated container:
//!
//! ```ignore
//! include!(concat!(env!("OUT_DIR"), "/container.rs"));
//!
//! pub fn routes() -> symfony::routing::Routes<std::sync::Arc<Container>> {
//!     symfony::routing::routes![home]
//! }
//!
//! // src/main.rs
//! fn main() -> std::process::ExitCode {
//!     symfony::run(app::routes())
//! }
//! ```
//!
//! # Services
//!
//! Cargo hands a provider's `links` metadata to its direct dependents only,
//! so this crate declares `links = "symfony"` and its build script exports
//! the manifests of its provider components with their paths rewritten to
//! `symfony::<module>::Type`: the application's container sees the
//! framework's services and names them through this crate. The attribute
//! macros name the components the same way in a crate that depends on
//! `symfony` and not on the component.
//!
//! Default wiring, with no line in the application:
//! - `Arc<dyn Clock>` is [`clock::NativeClock`]; a test replaces it through
//!   [`container::Overrides`] given to [`Kernel::boot_with`];
//! - the log layer ([`Kernel::log_layer`]) timestamps with that clock; `run`
//!   installs the Monolog recipe of `APP_ENV` ([`Kernel::monolog`]), and
//!   each HTTP request runs in its own span, so `fingers_crossed` buffers
//!   and request ids are per request;
//! - the console ([`Kernel::console`]) has `serve`, `debug:container`,
//!   `debug:router` and every `#[service]` implementing
//!   [`console::Command`], which is tagged by autoconfiguration;
//! - `APP_DEBUG` sets the server's debug mode
//!   ([`server::with_error_handling`]): the detail, class and trace of a 500
//!   error are shown only in debug mode;
//! - with the `stopwatch` feature, `Arc<Stopwatch>` is a service reading
//!   the container's `Arc<dyn Clock>`, and in debug mode the kernel
//!   ([`http_kernel::Kernel::with_stopwatch`]) times each request in a
//!   section of it: the event dispatches, the listeners and the handler.
//!   Outside debug mode nothing is timed.
//! - with the `profiler` feature, in debug mode, the kernel profiles each
//!   request (`symfony::profiler`): every response carries `X-Debug-Token`
//!   and its profile is written under `$APP_CACHE_DIR/<env>/profiler`
//!   (`var/cache/<env>/profiler` without `APP_CACHE_DIR`, as Symfony's
//!   `MicroKernelTrait`). In the `test` environment only the requests the
//!   test client enabled are profiled. `debug:profiler` shows a profile by
//!   its token or lists the latest. The web profiler serves the profiles
//!   at `/_profiler/` and injects its debug toolbar into each profiled
//!   HTML page (`symfony-web-profiler`). Outside debug mode nothing is
//!   collected. Profiles store full URLs, query strings, non-credential
//!   headers, error messages and log fields: never enable the profiler in
//!   production.
//! - with the `maker` feature, in a debug build, the console has
//!   `make:controller`, `make:service` and `make:entity` (`symfony::maker`),
//!   which write a new controller, service or entity into the application's
//!   sources and register it; in a terminal, they ask for its actions,
//!   dependencies or properties (relations between entities included).

#[cfg(feature = "runtime")]
pub use symfony_clock as clock;
#[cfg(feature = "runtime")]
pub use symfony_config as config;
#[cfg(feature = "runtime")]
pub use symfony_console as console;
#[cfg(feature = "runtime")]
pub use symfony_container as container;
#[cfg(feature = "runtime")]
pub use symfony_error as error;
#[cfg(feature = "runtime")]
pub use symfony_http_kernel as http_kernel;
#[cfg(feature = "monolog")]
pub use symfony_log as log;
#[cfg(feature = "maker")]
pub use symfony_maker as maker;
#[cfg(feature = "profiler")]
pub use symfony_profiler as profiler;
#[cfg(feature = "runtime")]
pub use symfony_routing as routing;
#[cfg(feature = "runtime")]
pub use symfony_server as server;
#[cfg(feature = "stopwatch")]
pub use symfony_stopwatch as stopwatch;
/// The test client and assertions; `#[symfony::test]` is the test attribute.
#[cfg(feature = "runtime")]
pub use symfony_test as test;
#[cfg(feature = "runtime")]
pub use symfony_test::test;

/// The HTTP framework handlers are written with.
#[cfg(feature = "runtime")]
pub use axum;

#[cfg(feature = "runtime")]
pub mod kernel;

#[cfg(feature = "runtime")]
pub use kernel::{AppContainer, DebugRouterCommand, Kernel, run};

/// The application's build script: generates the container from the
/// application's services and the framework's.
#[cfg(feature = "build")]
pub fn build() {
    symfony_container_codegen::generate_container();
}
