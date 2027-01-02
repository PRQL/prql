//! # prqlc
//!
//! Compiler for PRQL language. Targets SQL and exposes PL and RQ abstract
//! syntax trees.
//!
//! You probably want to start with [compile] wrapper function.
//!
//! For more granular access, refer to this diagram:
//! ```ascii
//!            PRQL
//!
//!    (parse) │ ▲
//! prql_to_pl │ │ pl_to_prql
//!            │ │
//!            ▼ │      json::from_pl
//!                   ────────►
//!           PL AST            PL JSON
//!                   ◄────────
//!            │        json::to_pl
//!            │
//!  (resolve) │
//!   pl_to_rq │
//!            │
//!            │
//!            ▼        json::from_rq
//!                   ────────►
//!           RQ AST            RQ JSON
//!                   ◄────────
//!            │        json::to_rq
//!            │
//!  rq_to_sql │
//!            ▼
//!
//!            SQL
//! ```
//!
#![doc = include_str!("../ARCHITECTURE.md")]
// TODO: remove when enum-as-inner is updated with the fix from
// https://github.com/bluejekyll/enum-as-inner/pull/108
// This suppresses false positive warnings from Rust 1.92+:
// https://github.com/rust-lang/rust/issues/147648
#![allow(unused_assignments)]
//!
//! ## Common use-cases
//!
//! - Compile PRQL queries to SQL at run time.
//!
//!   ```
//!   # fn main() -> Result<(), prqlc::ErrorMessages> {
//!   let sql = prqlc::compile(
//!       "from albums | select {title, artist_id}",
//!        &prqlc::Options::default().no_format()
//!   )?;
//!   assert_eq!(&sql[..35], "SELECT title, artist_id FROM albums");
//!   # Ok(())
//!   # }
//!   ```
//!
//! - Compile PRQL queries to SQL at build time.
//!
//!   For inline strings, use the `prqlc-macros` crate; for example:
//!   ```ignore
//!   let sql: &str = prql_to_sql!("from albums | select {title, artist_id}");
//!   ```
//!
//!   For compiling whole files (`.prql` to `.sql`), call `prqlc` from
//!   `build.rs`. See [this example
//!   project](https://github.com/PRQL/prql/tree/main/prqlc/prqlc/examples/compile-files).
//!
//! - Compile, format & debug PRQL from command line.
//!
//!   ```sh
//!   $ cargo install --locked prqlc
//!   $ prqlc compile query.prql
//!   ```
//!
//! ## Feature flags
//!
//! The following feature flags are available:
//!
//! * `cli`: enables the `prqlc` CLI binary. This is enabled by default. When
//!   consuming this crate from another rust library, it can be disabled.
//! * `test-dbs`: enables the `prqlc` in-process test databases as part of the
//!   crate's tests. This significantly increases compile times so is not
//!   enabled by default.
//! * `test-dbs-external`: enables the `prqlc` external test databases,
//!   requiring a docker container with the test databases to be running. Check
//!   out the [integration tests](https://github.com/PRQL/prql/tree/main/prqlc/prqlc/tests/integration/dbs)
//!   for more details.
//! * `serde_yaml`: Enables serialization and deserialization of ASTs to YAML.
//!
//! ## Large binary sizes
//!
//! For Linux users, the binary size contributed by this crate will probably be
//! quite large (>20MB) by default. That is because it includes a lot of
//! debuginfo symbols from our parser. They can be removed by adding the
//! following to `Cargo.toml`, reducing the contribution to around 7MB:
//! ```toml
//! [profile.release.package.prqlc]
//! strip = "debuginfo"
//! ```

use std::sync::OnceLock;
use std::{collections::HashMap, path::PathBuf, str::FromStr};

use anstream::adapter::strip_str;
use semver::Version;
use serde::{Deserialize, Serialize};
use strum::VariantNames;

pub use error_message::{ErrorMessage, ErrorMessages, SourceLocation};
pub use prqlc_parser::error::{Error, ErrorSource, Errors, MessageKind, Reason, WithErrorInfo};
pub use prqlc_parser::lexer::lr;
pub use prqlc_parser::parser::pr;
pub use prqlc_parser::span::Span;

mod codegen;
pub mod debug;
mod error_message;
pub mod ir;
pub mod parser;
pub mod semantic;
pub mod sql;
#[cfg(feature = "cli")]
pub mod utils;
#[cfg(not(feature = "cli"))]
pub(crate) mod utils;

pub type Result<T, E = Error> = core::result::Result<T, E>;

/// Get the version of the compiler. This is determined by the first of:
/// - An optional environment variable `PRQL_VERSION_OVERRIDE`; primarily useful
///   for internal testing.
///   - Note that this env var is checked on every call of this function.
///     Without checking each read, we found some internal tests were flaky. If
///     this caused any perf issues, we could adjust the tests that rely on
///     versions to run in a more encapsulated way (for example, use `prqlc`
///     binary tests, which we can guarantee won't have anything call this
///     before setting up the env var).
/// - The version returned by `git describe --tags`
/// - The version in the cargo manifest
pub fn compiler_version() -> Version {
    if let Ok(prql_version_override) = std::env::var("PRQL_VERSION_OVERRIDE") {
        return Version::parse(&prql_version_override).unwrap_or_else(|e| {
            panic!("Could not parse PRQL version {prql_version_override}\n{e}")
        });
    };

    static COMPILER_VERSION: OnceLock<Version> = OnceLock::new();
    COMPILER_VERSION
        .get_or_init(|| {
            let git_version = env!("VERGEN_GIT_DESCRIBE");
            let cargo_version = env!("CARGO_PKG_VERSION");
            Version::parse(git_version)
                .or_else(|e| {
                    log::info!("Could not parse git version number {git_version}\n{e}");
                    Version::parse(cargo_version)
                })
                .unwrap_or_else(|e| {
                    panic!("Could not parse prqlc version number {cargo_version}\n{e}")
                })
        })
        .clone()
}

/// Compile a PRQL string into a SQL string.
///
/// This is a wrapper for:
/// - [prql_to_pl] — Build PL AST from a PRQL string
/// - [pl_to_rq] — Finds variable references, validates functions calls,
///   determines frames and converts PL to RQ.
/// - [rq_to_sql] — Convert RQ AST into an SQL string.
/// # Example
/// Use the prql compiler to convert a PRQL string to SQLite dialect
///
/// ```
/// use prqlc::{compile, Options, Target, sql::Dialect};
///
/// let prql = "from employees | select {name,age}";
/// let opts = Options::default().with_target(Target::Sql(Some(Dialect::SQLite))).with_signature_comment(false).with_format(false);
/// let sql = compile(&prql, &opts).unwrap();
/// println!("PRQL: {}\nSQLite: {}", prql, &sql);
/// assert_eq!("SELECT name, age FROM employees", sql)
///
/// ```
/// See [`sql::Options`](sql/struct.Options.html) and
/// [`sql::Dialect`](sql/enum.Dialect.html) for options and supported SQL
/// dialects.
pub fn compile(prql: &str, options: &Options) -> Result<String, ErrorMessages> {
    utils::with_large_stack(|| compile_inner(prql, options))
}

fn compile_inner(prql: &str, options: &Options) -> Result<String, ErrorMessages> {
    let sources = SourceTree::from(prql);

    Ok(&sources)
        .and_then(parser::parse)
        .and_then(|ast| {
            semantic::resolve_and_lower(ast, &[], None)
                .map_err(|e| e.with_source(ErrorSource::NameResolver).into())
        })
        .and_then(|rq| {
            sql::compile(rq, options).map_err(|e| e.with_source(ErrorSource::SQL).into())
        })
        .map_err(|e| {
            let error_messages = ErrorMessages::from(e).composed(&sources);
            match options.display {
                DisplayOptions::AnsiColor => error_messages,
                DisplayOptions::Plain => ErrorMessages {
                    inner: error_messages
                        .inner
                        .into_iter()
                        .map(|e| ErrorMessage {
                            display: e.display.map(|s| strip_str(&s).to_string()),
                            ..e
                        })
                        .collect(),
                },
            }
        })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Target {
    /// If `None` is used, dialect is extracted from `target` query header.
    Sql(Option<sql::Dialect>),
}

impl Default for Target {
    fn default() -> Self {
        Self::Sql(None)
    }
}

impl Target {
    pub fn names() -> Vec<String> {
        let mut names = vec!["sql.any".to_string()];

        let dialects = sql::Dialect::VARIANTS;
        names.extend(dialects.iter().map(|d| format!("sql.{d}")));

        names
    }
}

impl FromStr for Target {
    type Err = Error;

    fn from_str(s: &str) -> Result<Target, Self::Err> {
        if let Some(dialect) = s.strip_prefix("sql.") {
            if dialect == "any" {
                return Ok(Target::Sql(None));
            }

            if let Ok(dialect) = sql::Dialect::from_str(dialect) {
                return Ok(Target::Sql(Some(dialect)));
            }
        }

        Err(Error::new(Reason::NotFound {
            name: format!("{s:?}"),
            namespace: "target".to_string(),
        }))
    }
}

/// Compilation options for SQL backend of the compiler.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    /// Pass generated SQL string through a formatter that splits it
    /// into multiple lines and prettifies indentation and spacing.
    ///
    /// Defaults to true.
    pub format: bool,

    /// Target and dialect to compile to.
    pub target: Target,

    /// Emits the compiler signature as a comment after generated SQL
    ///
    /// Defaults to true.
    pub signature_comment: bool,

    /// Deprecated: use `display` instead.
    pub color: bool,

    /// Whether to use ANSI colors in error messages. This may be extended to
    /// other formats in the future.
    ///
    /// Note that we don't generally recommend threading a `color` option
    /// through an entire application. Instead, in order of preferences:
    /// - Use a library such as `anstream` to encapsulate presentation logic and
    ///   automatically disable colors when not connected to a TTY.
    /// - Set an environment variable such as `CLI_COLOR=0` to disable any
    ///   colors coming back from this library.
    /// - Strip colors from the output (possibly also with a library such as
    ///   `anstream`).
    pub display: DisplayOptions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            format: true,
            target: Target::Sql(None),
            signature_comment: true,
            color: true,
            display: DisplayOptions::AnsiColor,
        }
    }
}

impl Options {
    pub fn with_format(mut self, format: bool) -> Self {
        self.format = format;
        self
    }

    pub fn no_format(self) -> Self {
        self.with_format(false)
    }

    pub fn with_signature_comment(mut self, signature_comment: bool) -> Self {
        self.signature_comment = signature_comment;
        self
    }

    pub fn no_signature(self) -> Self {
        self.with_signature_comment(false)
    }

    pub fn with_target(mut self, target: Target) -> Self {
        self.target = target;
        self
    }

    #[deprecated(note = "`color` is replaced by `display`; see `Options` docs for more details")]
    pub fn with_color(mut self, color: bool) -> Self {
        self.color = color;
        self
    }

    pub fn with_display(mut self, display: DisplayOptions) -> Self {
        self.display = display;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, strum::EnumString, strum::VariantNames)]
#[strum(serialize_all = "snake_case")]
#[non_exhaustive]
pub enum DisplayOptions {
    /// Plain text
    Plain,
    /// With ANSI colors
    AnsiColor,
}

#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;

/// Lex PRQL source into Lexer Representation.
pub fn prql_to_tokens(prql: &str) -> Result<lr::Tokens, ErrorMessages> {
    // `SourceTree::from` registers its single source under id 1; lex with the
    // same id so the errors compose against it and carry a location.
    let source_tree = SourceTree::from(prql);
    let (tokens, errors) = prqlc_parser::lexer::lex_source_recovery(prql, 1);
    match tokens {
        Some(tokens) if errors.is_empty() => Ok(lr::Tokens(tokens)),
        _ => Err(ErrorMessages::from(
            errors
                .into_iter()
                .map(|e| e.into())
                .collect::<Vec<ErrorMessage>>(),
        )
        .composed(&source_tree)),
    }
}

/// Parse PRQL into a PL AST
// TODO: rename this to `prql_to_pl_simple`
pub fn prql_to_pl(prql: &str) -> Result<pr::ModuleDef, ErrorMessages> {
    let source_tree = SourceTree::from(prql);
    prql_to_pl_tree(&source_tree)
}

/// Parse PRQL into a PL AST
pub fn prql_to_pl_tree(prql: &SourceTree) -> Result<pr::ModuleDef, ErrorMessages> {
    utils::with_large_stack(|| parser::parse(prql))
        .map_err(|e| ErrorMessages::from(e).composed(prql))
}

/// Perform semantic analysis and convert PL to RQ.
// TODO: rename this to `pl_to_rq_simple`
pub fn pl_to_rq(pl: pr::ModuleDef) -> Result<ir::rq::RelationalQuery, ErrorMessages> {
    utils::with_large_stack(|| semantic::resolve_and_lower(pl, &[], None))
        .map_err(|e| e.with_source(ErrorSource::NameResolver).into())
}

/// Perform semantic analysis and convert PL to RQ.
pub fn pl_to_rq_tree(
    pl: pr::ModuleDef,
    main_path: &[String],
    database_module_path: &[String],
) -> Result<ir::rq::RelationalQuery, ErrorMessages> {
    utils::with_large_stack(|| {
        semantic::resolve_and_lower(pl, main_path, Some(database_module_path))
    })
    .map_err(|e| e.with_source(ErrorSource::NameResolver).into())
}

/// Generate SQL from RQ.
pub fn rq_to_sql(rq: ir::rq::RelationalQuery, options: &Options) -> Result<String, ErrorMessages> {
    utils::with_large_stack(|| sql::compile(rq, options))
        .map_err(|e| e.with_source(ErrorSource::SQL).into())
}

/// Generate PRQL code from PL AST
pub fn pl_to_prql(pl: &pr::ModuleDef) -> Result<String, ErrorMessages> {
    Ok(utils::with_large_stack(|| {
        codegen::WriteSource::write(&pl.stmts, codegen::WriteOpt::default()).unwrap()
    }))
}

/// JSON serialization and deserialization functions
pub mod json {
    use super::*;

    /// JSON serialization
    pub fn from_pl(pl: &pr::ModuleDef) -> Result<String, ErrorMessages> {
        serde_json::to_string(pl).map_err(convert_json_err)
    }

    /// JSON deserialization
    pub fn to_pl(json: &str) -> Result<pr::ModuleDef, ErrorMessages> {
        serde_json::from_str(json).map_err(convert_json_err)
    }

    /// JSON serialization
    pub fn from_rq(rq: &ir::rq::RelationalQuery) -> Result<String, ErrorMessages> {
        serde_json::to_string(rq).map_err(convert_json_err)
    }

    /// JSON deserialization
    pub fn to_rq(json: &str) -> Result<ir::rq::RelationalQuery, ErrorMessages> {
        serde_json::from_str(json).map_err(convert_json_err)
    }

    fn convert_json_err(err: serde_json::Error) -> ErrorMessages {
        ErrorMessages::from(Error::new_simple(err.to_string()))
    }
}

/// All paths are relative to the project root.
// We use `SourceTree` to represent both a single file (including a "file" piped
// from stdin), and a collection of files. (Possibly this could be implemented
// as a Trait with a Struct for each type, which would use structure over values
// (i.e. `Option<PathBuf>` below signifies whether it's a project or not). But
// waiting until it's necessary before splitting it out.)
#[derive(Debug, Clone, Default, Serialize)]
pub struct SourceTree {
    /// Path to the root of the source tree.
    pub root: Option<PathBuf>,

    /// Mapping from file paths into into their contents.
    /// Paths are relative to the root.
    pub sources: HashMap<PathBuf, String>,

    /// Index of source ids to paths. Used to keep [error::Span] lean.
    source_ids: HashMap<u16, PathBuf>,
}

impl SourceTree {
    pub fn single(path: PathBuf, content: String) -> Self {
        SourceTree {
            sources: [(path.clone(), content)].into(),
            // the std lib source ID is 0, so user-supplied sources are 1 or greater
            source_ids: [(1, path)].into(),
            root: None,
        }
    }

    pub fn new<I>(iter: I, root: Option<PathBuf>) -> Self
    where
        I: IntoIterator<Item = (PathBuf, String)>,
    {
        let mut res = SourceTree {
            sources: HashMap::new(),
            source_ids: HashMap::new(),
            root,
        };

        for (index, (path, content)) in iter.into_iter().enumerate() {
            res.sources.insert(path.clone(), content);
            // the std lib source ID is 0, so user-supplied sources are 1 or greater
            res.source_ids.insert((index + 1) as u16, path);
        }
        res
    }

    pub fn insert(&mut self, path: PathBuf, content: String) {
        let last_id = self.source_ids.keys().max().cloned().unwrap_or(0);
        self.sources.insert(path.clone(), content);
        self.source_ids.insert(last_id + 1, path);
    }

    pub fn get_path(&self, source_id: u16) -> Option<&PathBuf> {
        self.source_ids.get(&source_id)
    }
}

impl<S: ToString> From<S> for SourceTree {
    fn from(source: S) -> Self {
        SourceTree::single(PathBuf::from(""), source.to_string())
    }
}

/// Debugging and unstable API functions
pub mod internal {
    use super::*;

    /// Write a type as PRQL source, such as `{a = int}`.
    pub fn ty_to_prql(ty: &pr::Ty) -> String {
        codegen::write_ty(ty)
    }

    /// Create column-level lineage graph
    pub fn pl_to_lineage(
        pl: pr::ModuleDef,
    ) -> Result<semantic::reporting::FrameCollector, ErrorMessages> {
        utils::with_large_stack(|| pl_to_lineage_inner(pl))
    }

    fn pl_to_lineage_inner(
        pl: pr::ModuleDef,
    ) -> Result<semantic::reporting::FrameCollector, ErrorMessages> {
        let ast = Some(pl.clone());

        let root_module = semantic::resolve(pl).map_err(ErrorMessages::from)?;

        let (main, _) = root_module
            .find_main_rel(&[])
            .map_err(|(_, span)| semantic::missing_main_error(&root_module, &[], span))?;
        let main = main
            .clone()
            .into_relation_var()
            .map_err(|_| semantic::missing_main_error(&root_module, &[], None))?;
        let mut fc = semantic::reporting::collect_frames(*main);
        semantic::reporting::trace_inputs_to_source_tables(&mut fc, &root_module);
        fc.ast = ast;

        Ok(fc)
    }

    pub mod json {
        use super::*;

        /// JSON serialization of FrameCollector lineage
        pub fn from_lineage(
            fc: &semantic::reporting::FrameCollector,
        ) -> Result<String, ErrorMessages> {
            serde_json::to_string(fc).map_err(convert_json_err)
        }

        fn convert_json_err(err: serde_json::Error) -> ErrorMessages {
            ErrorMessages::from(Error::new_simple(err.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use insta::assert_debug_snapshot;

    use crate::pr::Ident;
    use crate::Target;

    pub fn compile(prql: &str) -> Result<String, super::ErrorMessages> {
        anstream::ColorChoice::Never.write_global();
        super::compile(prql, &super::Options::default().no_signature())
    }

    #[test]
    fn test_starts_with() {
        // Over-testing, from co-pilot, can remove some of them.
        let a = Ident::from_path(vec!["a", "b", "c"]);
        let b = Ident::from_path(vec!["a", "b"]);
        let c = Ident::from_path(vec!["a", "b", "c", "d"]);
        let d = Ident::from_path(vec!["a", "b", "d"]);
        let e = Ident::from_path(vec!["a", "c"]);
        let f = Ident::from_path(vec!["b", "c"]);
        assert!(a.starts_with(&b));
        assert!(a.starts_with(&a));
        assert!(!a.starts_with(&c));
        assert!(!a.starts_with(&d));
        assert!(!a.starts_with(&e));
        assert!(!a.starts_with(&f));
    }

    #[test]
    fn test_prql_to_tokens_error_location() {
        let errors = super::prql_to_tokens(r#"from x | "abc"#).unwrap_err();
        assert_debug_snapshot!(errors.inner[0].location, @"
        Some(
            SourceLocation {
                start: (
                    0,
                    9,
                ),
                end: (
                    0,
                    10,
                ),
            },
        )
        ");
    }

    #[test]
    fn test_target_from_str() {
        assert_debug_snapshot!(Target::from_str("sql.postgres"), @"
        Ok(
            Sql(
                Some(
                    Postgres,
                ),
            ),
        )
        ");

        assert_debug_snapshot!(Target::from_str("sql.poostgres"), @r#"
        Err(
            Error {
                kind: Error,
                span: None,
                reason: NotFound {
                    name: "\"sql.poostgres\"",
                    namespace: "target",
                },
                hints: [],
                code: None,
            },
        )
        "#);

        assert_debug_snapshot!(Target::from_str("postgres"), @r#"
        Err(
            Error {
                kind: Error,
                span: None,
                reason: NotFound {
                    name: "\"postgres\"",
                    namespace: "target",
                },
                hints: [],
                code: None,
            },
        )
        "#);
    }

    /// Lineage of a query with no main pipeline reports the same error as
    /// `compile`, rather than panicking.
    #[test]
    fn test_lineage_without_main_pipeline() {
        use insta::assert_snapshot;

        let lineage = |prql: &str| {
            let pl = super::prql_to_pl(prql).unwrap();
            let Err(errors) = super::internal::pl_to_lineage(pl) else {
                panic!("expected an error");
            };
            errors.inner[0].reason.clone()
        };

        assert_snapshot!(lineage("let x = 5"), @"PRQL queries must begin with 'from'");
        assert_snapshot!(lineage("5"), @"PRQL queries must begin with 'from'");
    }

    /// Regression test for #2857: a long query compiles even if the caller's
    /// stack is small. 1 MiB is what a main thread has on Windows.
    #[test]
    #[cfg(not(target_family = "wasm"))]
    fn test_long_query_on_small_stack() {
        use insta::assert_snapshot;

        fn on_small_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(1024 * 1024)
                    .spawn_scoped(scope, f)
                    .unwrap()
                    .join()
                    .unwrap()
            })
        }
        let options = super::Options::default().no_signature().no_format();

        let query = "
        from employees
        filter gross_cost > 0
        group {title} (
          aggregate {
            ct = count this,
          }
        )
        sort ct
        filter ct > 200
        take 20
        sort ct
        filter ct > 200
        take 20
        sort ct
        filter ct > 200
        take 20
        sort ct
        filter ct > 200
        take 20
        ";
        assert_snapshot!(on_small_stack(|| super::compile(query, &options)).unwrap(), @"WITH table_2 AS (SELECT title, COUNT(*) AS ct FROM employees WHERE gross_cost > 0 GROUP BY title HAVING COUNT(*) > 200 ORDER BY ct LIMIT 20), table_1 AS (SELECT title, ct FROM table_2 WHERE ct > 200 ORDER BY ct LIMIT 20), table_0 AS (SELECT title, ct FROM table_1 WHERE ct > 200 ORDER BY ct LIMIT 20) SELECT title, ct FROM table_0 WHERE ct > 200 ORDER BY ct LIMIT 20");

        // The stages can also be called one by one
        let query = format!("from t\n{}", "filter a > 1\n".repeat(100));
        let sql = on_small_stack(|| {
            let pl = super::prql_to_pl(&query)?;
            super::internal::pl_to_lineage(pl.clone())?;
            super::rq_to_sql(super::pl_to_rq(pl)?, &options)
        })
        .unwrap();
        assert_eq!(sql.matches("a > 1").count(), 100);

        let query = format!("from t\nderive x = a{}", " + 1".repeat(300));
        let prql = on_small_stack(|| super::pl_to_prql(&super::prql_to_pl(&query)?)).unwrap();
        assert_eq!(prql.matches("+ 1").count(), 300);
    }

    /// Confirm that all target names can be parsed.
    #[test]
    fn test_target_names() {
        for name in Target::names() {
            assert!(Target::from_str(&name).is_ok(), "can't parse target {name}");
        }
    }

    /// Regression test for #4633: sort inside group should not leak to outer query after join.
    ///
    /// Per PRQL spec, `group` resets the order. The `sort` inside a group is for
    /// row selection (which row to keep), not output ordering. After the group,
    /// there is no defined order, so it should not appear in the outer query.
    #[test]
    fn test_sort_not_propagated_after_join() {
        use insta::assert_snapshot;

        // DISTINCT ON (postgres) uses the sort for row selection within the CTE.
        // This internal sorting must not leak to the outer query after a join.
        assert_snapshot!(
            super::compile(
                r#"
                prql target:sql.postgres

                from tracks
                group media_type_id (
                    sort name
                    take 1
                )
                join media_types (== media_type_id)
                select {
                    tracks.track_id,
                    media_types.name
                }
                "#,
                &super::Options::default().no_signature()
            ).unwrap(),
            @"
        WITH
        table_0 AS (
          SELECT DISTINCT
            ON (media_type_id) track_id,
            media_type_id,
            name
          FROM
            tracks
          ORDER BY
            media_type_id,
            name
        )
        SELECT
          table_0.track_id,
          media_types.name
        FROM
          table_0
          INNER JOIN media_types ON table_0.media_type_id = media_types.media_type_id
        "
        );
    }

    /// Verify that explicit sorts after group are preserved past joins.
    ///
    /// Per PRQL spec, `sort` introduces a new order. When the user explicitly
    /// sorts AFTER a group, that becomes the new output order and should
    /// propagate through subsequent transforms including joins.
    #[test]
    fn test_explicit_sort_after_distinct_on_preserved() {
        use insta::assert_snapshot;

        // Explicit `sort media_type_id` after the group introduces a new order.
        // This user-requested ordering should propagate past the join.
        assert_snapshot!(
            super::compile(
                r#"
                prql target:sql.postgres

                from tracks
                group media_type_id (
                    sort name
                    take 1
                )
                sort media_type_id
                join media_types (== media_type_id)
                select {
                    tracks.track_id,
                    media_types.name
                }
                "#,
                &super::Options::default().no_signature()
            ).unwrap(),
            @"
        WITH
        table_0 AS (
          SELECT DISTINCT
            ON (media_type_id) track_id,
            media_type_id,
            name
          FROM
            tracks
          ORDER BY
            media_type_id,
            name
        ),
        table_1 AS (
          SELECT
            table_0.track_id,
            media_types.name,
            table_0.media_type_id
          FROM
            table_0
            INNER JOIN media_types ON table_0.media_type_id = media_types.media_type_id
        )
        SELECT
          track_id,
          name
        FROM
          table_1
        ORDER BY
          media_type_id
        "
        );
    }
}
