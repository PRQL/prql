#![cfg(not(target_family = "wasm"))]

use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::ops::Range;
use std::panic;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::str::FromStr;

use anstream::{eprintln, println};
use anyhow::anyhow;
use anyhow::bail;
use anyhow::Result;
use ariadne::Source;
use clap::{CommandFactory, Parser, Subcommand, ValueHint};
use clio::has_extension;
use clio::Output;
use is_terminal::IsTerminal;
use itertools::Itertools;
use schemars::schema_for;

use prqlc::compiler_version;
use prqlc::debug;
use prqlc::internal::pl_to_lineage;
use prqlc::ir::{pl, rq};
use prqlc::pr;
use prqlc::semantic;
use prqlc::semantic::reporting::FrameCollector;
use prqlc::utils::maybe_strip_colors;
use prqlc::{pl_to_prql, pl_to_rq_tree, prql_to_pl, prql_to_pl_tree, prql_to_tokens, rq_to_sql};
use prqlc::{Options, SourceTree, Target};

mod docs_generator;
mod highlight;
mod jinja;
#[cfg(feature = "lsp")]
mod lsp;
mod watch;

/// Entrypoint called by [`crate::main`]
pub fn main() -> color_eyre::eyre::Result<()> {
    let cli = Cli::parse();

    // redirect all log messages into the [debug::DebugLog]
    if has_debug_log(&cli) {
        static LOGGER: debug::MessageLogger = debug::MessageLogger;
        log::set_logger(&LOGGER)
            .map(|()| log::set_max_level(log::LevelFilter::max()))
            .unwrap();
    }

    color_eyre::install()?;
    cli.color.write_global();

    if let Some(mut subcommand) = cli.command {
        if let Err(error) = subcommand.run() {
            eprintln!("{error}");
            // Copied from
            // https://doc.rust-lang.org/src/std/backtrace.rs.html#1-504, since it's private
            fn backtrace_enabled() -> bool {
                match env::var("RUST_LIB_BACKTRACE") {
                    Ok(s) => s != "0",
                    Err(_) => match env::var("RUST_BACKTRACE") {
                        Ok(s) => s != "0",
                        Err(_) => false,
                    },
                }
            }
            if backtrace_enabled() {
                eprintln!("{:#}", error.backtrace());
            }

            exit(1)
        }
    } else {
        Cli::command().print_help()?;
    }

    Ok(())
}

#[derive(Parser, Debug, Clone)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    color: colorchoice_clap::Color,
}

/// This seems to be required because passing `compiler_version()` directly to
/// `command` fails because it's not a string, and we can't seem to convert it
/// to a string inline.
pub fn compiler_version_str() -> &'static str {
    static COMPILER_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COMPILER_VERSION.get_or_init(|| compiler_version().to_string())
}

#[derive(Subcommand, Debug, Clone)]
#[command(name = env!("CARGO_PKG_NAME"), about, version=compiler_version_str())]
enum Command {
    /// Parse into PL AST
    Parse {
        #[command(flatten)]
        io_args: IoArgs,
        #[arg(value_enum, long, default_value = "yaml")]
        format: Format,
    },

    /// Lex into Lexer Representation
    Lex {
        #[command(flatten)]
        io_args: IoArgs,
        #[arg(value_enum, long, default_value = "yaml")]
        format: Format,
    },

    /// Parse & generate PRQL code back
    #[command(name = "fmt")]
    Format {
        #[arg(value_parser, default_value = "-", value_hint(ValueHint::AnyPath))]
        input: clio::ClioPath,
    },

    /// Parse the whole project and collect it into a single PRQL source file
    #[command(name = "collect")]
    Collect(IoArgs),

    #[command(subcommand)]
    Debug(DebugCommand),

    #[command(subcommand)]
    Experimental(ExperimentalCommand),

    /// Parse, resolve, lower into RQ & compile to SQL
    ///
    /// Only displays the main pipeline and does not handle loop.
    #[command(name = "compile")]
    Compile {
        #[command(flatten)]
        io_args: IoArgs,

        /// Exclude the signature comment containing the PRQL version
        #[arg(long = "hide-signature-comment", action = clap::ArgAction::SetFalse)]
        signature_comment: bool,

        /// Emit unformatted, dense SQL
        #[arg(long = "no-format", action = clap::ArgAction::SetFalse)]
        format: bool,

        /// Target to compile to
        #[arg(short, long, default_value = "sql.any", env = "PRQLC_TARGET")]
        target: String,

        /// File path into which to write the debug log to.
        #[arg(long, env = "PRQLC_DEBUG_LOG")]
        debug_log: Option<PathBuf>,
    },

    /// Watch a directory and compile .prql files to .sql files
    Watch(watch::WatchArgs),

    /// Show available compile target names
    #[command(name = "list-targets")]
    ListTargets,

    /// Language Server Protocol
    //
    // Only does anything when built with the `lsp` feature, which is off by
    // default. The variant stays present without it so that the help text and
    // the shell completions don't vary with the feature set. (Hence a `//`
    // comment — a second doc-comment paragraph would render as clap long help,
    // which the completion snapshots pick up.)
    #[command(hide = true)]
    Lsp,

    /// Print a shell completion for supported shells
    #[command(name = "shell-completion")]
    ShellCompletion {
        #[arg(value_enum)]
        shell: clap_complete_command::Shell,
    },
}

/// Commands meant for debugging, prone to change
#[derive(Subcommand, Debug, Clone)]
enum DebugCommand {
    /// Parse, resolve & combine source with comments annotating relation type
    Annotate(IoArgs),

    /// Output column-level lineage graph
    ///
    /// The returned data includes:
    ///
    /// * "frames": a list of Span and Lineage records corresponding to each
    ///   transformation frame in the main pipeline.
    ///
    /// * "nodes": a list of expression graph nodes.
    ///
    /// * "ast": the parsed PL abstract syntax tree.
    ///
    /// Each expression node has attributes:
    ///
    /// * "id": A unique ID for each expression.
    ///
    /// * "kind": Descriptive text about the expression type.
    ///
    /// * "span": Position of the expression in the original source (optional).
    ///
    /// * "alias": When this expression is part of a Tuple, this is its alias
    ///   (optional).
    ///
    /// * "ident": When this expression is an Ident, this is its reference
    ///   (optional).
    ///
    /// * "targets": Any upstream sources of data for this expression, as a list
    ///   of node IDs (optional).
    ///
    /// * "children": A list of expression IDs contained within this expression
    ///   (optional).
    ///
    /// * "parent": The expression ID that contains this expression (optional).
    ///
    /// A Python script for rendering this output as a GraphViz visualization is
    /// available at https://gist.github.com/kgutwin/efe5f03df5ff930d899249018a0a551b.
    Lineage {
        #[command(flatten)]
        io_args: IoArgs,
        #[arg(value_enum, long, default_value = "yaml")]
        format: Format,
    },

    /// Print info about the AST data structure
    Ast,

    /// Print JSON Schema
    JsonSchema {
        #[arg(value_enum, long)]
        ir_type: IntermediateRepr,
    },
}

/// Experimental commands are prone to change
#[derive(Subcommand, Debug, Clone)]
enum ExperimentalCommand {
    /// Generate Markdown documentation
    #[command(name = "doc")]
    GenerateDocs {
        #[command(flatten)]
        io_args: IoArgs,
        #[arg(value_enum, long, default_value = "markdown")]
        format: DocsFormat,
    },

    /// Syntax highlight
    #[command(name = "highlight")]
    Highlight(IoArgs),
}

#[derive(clap::Args, Default, Debug, Clone)]
pub struct IoArgs {
    #[arg(value_parser, default_value = "-", value_hint(ValueHint::AnyPath))]
    input: clio::ClioPath,

    #[arg(value_parser, default_value = "-", value_hint(ValueHint::FilePath))]
    output: Output,

    /// Identifier of the main pipeline.
    #[arg(value_parser, value_hint(ValueHint::Unknown))]
    main_path: Option<String>,
}

#[derive(clap::ValueEnum, Clone, Debug)]
enum DocsFormat {
    Html,
    Markdown,
}

#[derive(clap::ValueEnum, Clone, Debug)]
enum Format {
    Json,
    Yaml,
}

#[derive(clap::ValueEnum, Clone, Debug)]
enum IntermediateRepr {
    Pl,
    Rq,
    Lineage,
}

impl Command {
    /// Entrypoint called by [`main`]
    pub fn run(&mut self) -> Result<()> {
        match self {
            Command::Watch(command) => watch::run(command),
            Command::ListTargets => self.list_targets(),
            // Format is handled differently to the other IO commands, since it
            // always writes to the same output.
            Command::Format { input } => {
                let sources = read_files(input)?;
                let root = sources.root;

                for (path, source) in sources.sources {
                    let ast = prql_to_pl(&source)?;

                    // If we're writing to stdout (though could this be nicer?
                    // We're discarding many of the benefits of Clio here...)
                    if path.as_os_str() == "" {
                        let mut output: Output = Output::new(input.path())?;
                        output.write_all(&pl_to_prql(&ast)?.into_bytes())?;
                        break;
                    }

                    let path_buf = root
                        .as_ref()
                        .map_or_else(|| path.clone(), |root| root.join(&path));
                    let path_str = path_buf.to_str().ok_or_else(|| {
                        anyhow!("Path `{}` is not valid UTF-8", path_buf.display())
                    })?;
                    let mut output: Output = Output::new(path_str)?;

                    output.write_all(&pl_to_prql(&ast)?.into_bytes())?;
                }
                Ok(())
            }
            Command::ShellCompletion { shell } => {
                shell.generate(&mut Cli::command(), &mut std::io::stdout());
                Ok(())
            }
            Command::Debug(DebugCommand::Ast) => {
                prqlc::ir::pl::print_mem_sizes();
                Ok(())
            }
            Command::Debug(DebugCommand::JsonSchema { ir_type }) => {
                let schema = match ir_type {
                    IntermediateRepr::Pl => schema_for!(pl::ModuleDef),
                    IntermediateRepr::Rq => schema_for!(rq::RelationalQuery),
                    IntermediateRepr::Lineage => schema_for!(FrameCollector),
                };
                io::stdout().write_all(&serde_json::to_string_pretty(&schema)?.into_bytes())?;
                Ok(())
            }
            #[cfg(feature = "lsp")]
            Command::Lsp => match lsp::run() {
                Ok(_) => Ok(()),
                Err(err) => Err(anyhow!(err)),
            },
            // Without the feature there's no server to start. This has to be
            // handled here rather than falling through to `run_io_command`,
            // which has no `IoArgs` to work with and would panic.
            #[cfg(not(feature = "lsp"))]
            Command::Lsp => Err(anyhow!(
                "`lsp` requires `prqlc` to be built with the `lsp` feature"
            )),
            _ => self.run_io_command(),
        }
    }

    fn list_targets(&self) -> std::result::Result<(), anyhow::Error> {
        println!("{}", Target::names().join("\n"));
        Ok(())
    }

    fn run_io_command(&mut self) -> std::result::Result<(), anyhow::Error> {
        let (mut file_tree, main_path) = self.read_input()?;

        self.execute(&mut file_tree, &main_path)
            .and_then(|buf| self.write_output(&buf))
    }

    /// The [`IoArgs`] of the commands that read input and write output.
    ///
    /// `None` for the commands that handle their own IO, which [`Self::run`]
    /// dispatches before falling through to [`Self::run_io_command`].
    fn io_args(&mut self) -> Option<&mut IoArgs> {
        use Command::*;
        match self {
            Parse { io_args, .. }
            | Lex { io_args, .. }
            | Collect(io_args)
            | Compile { io_args, .. }
            | Debug(DebugCommand::Annotate(io_args) | DebugCommand::Lineage { io_args, .. })
            | Experimental(
                ExperimentalCommand::GenerateDocs { io_args, .. }
                | ExperimentalCommand::Highlight(io_args),
            ) => Some(io_args),
            _ => None,
        }
    }

    fn execute<'a>(&self, sources: &'a mut SourceTree, main_path: &'a str) -> Result<Vec<u8>> {
        let main_path = main_path
            .split('.')
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect_vec();

        Ok(match self {
            Command::Parse { format, .. } => {
                let ast = prql_to_pl_tree(sources)?;
                match format {
                    Format::Json => serde_json::to_string_pretty(&ast)?.into_bytes(),
                    Format::Yaml => serde_yaml::to_string(&ast)?.into_bytes(),
                }
            }
            Command::Lex { format, .. } => {
                let (path, s) = sources.sources.iter().exactly_one().or_else(|_| {
                    // TODO: allow multiple sources
                    bail!("Currently `lex` only works with a single source, but found multiple sources")
                })?;
                let tokens = lex_single_source(path, s)?;
                match format {
                    Format::Json => serde_json::to_string_pretty(&tokens)?.into_bytes(),
                    Format::Yaml => serde_yaml::to_string(&tokens)?.into_bytes(),
                }
            }
            Command::Collect(_) => {
                let mut root_module_def = prql_to_pl_tree(sources)?;

                drop_module_def(&mut root_module_def.stmts, "std");

                pl_to_prql(&root_module_def)?.into_bytes()
            }
            Command::Debug(DebugCommand::Annotate(_)) => {
                let (_, source) = sources.sources.clone().into_iter().exactly_one().or_else(
                    |_| bail!(
                        "Currently `annotate` only works with a single source, but found multiple sources: {:?}",
                        sources.sources.keys()
                            .map(|x| x.display().to_string())
                            .sorted()
                            .map(|x| format!("`{x}`"))
                            .join(", ")
                    )
                )?;

                // TODO: potentially if there is code performing a role beyond
                // presentation, it should be a library function; and we could
                // promote it to the `prqlc` crate.
                let root_mod = prql_to_pl(&source)?;

                // resolve
                let ctx = semantic::resolve(root_mod)?;

                let frames = if let Ok((main, _)) = ctx.find_main_rel(&[]) {
                    semantic::reporting::collect_frames(*main.clone().into_relation_var().unwrap())
                        .frames
                } else {
                    vec![]
                };

                // combine with source
                combine_prql_and_frames(&source, frames).as_bytes().to_vec()
            }
            Command::Debug(DebugCommand::Lineage { format, .. }) => {
                let stmts = prql_to_pl_tree(sources)?;
                let fc = pl_to_lineage(stmts)?;

                match format {
                    Format::Json => serde_json::to_string_pretty(&fc)?.into_bytes(),
                    Format::Yaml => serde_yaml::to_string(&fc)?.into_bytes(),
                }
            }
            Command::Experimental(ExperimentalCommand::GenerateDocs { format, .. }) => {
                let module_ref = prql_to_pl_tree(sources)?;

                match format {
                    DocsFormat::Html => {
                        docs_generator::generate_html_docs(module_ref.stmts).into_bytes()
                    }
                    DocsFormat::Markdown => {
                        docs_generator::generate_markdown_docs(module_ref.stmts).into_bytes()
                    }
                }
            }
            Command::Experimental(ExperimentalCommand::Highlight(_)) => {
                let (path, s) = sources.sources.iter().exactly_one().or_else(|_| {
                    // TODO: allow multiple sources
                    bail!("Currently `highlight` only works with a single source, but found multiple sources")
                })?;
                let tokens = lex_single_source(path, s)?;

                maybe_strip_colors(&highlight::highlight(&tokens)).into_bytes()
            }
            Command::Compile {
                signature_comment,
                format,
                target,
                debug_log,
                ..
            } => {
                if debug_log.is_some() {
                    debug::log_start();
                }

                let opts = Options::default()
                    .with_target(Target::from_str(target).map_err(prqlc::ErrorMessages::from)?)
                    .with_signature_comment(*signature_comment)
                    .with_format(*format);

                // catch any panic during compilation so that we can still produce a debug log
                let res = panic::catch_unwind(|| {
                    prql_to_pl_tree(sources)
                        .and_then(|pl| {
                            pl_to_rq_tree(pl, &main_path, &[semantic::NS_DEFAULT_DB.to_string()])
                        })
                        .and_then(|rq| rq_to_sql(rq, &opts))
                        .map_err(|e| e.composed(sources))
                });

                if let Some(path) = debug_log {
                    write_log(path)?;
                }

                match res {
                    Ok(r) => r?.as_bytes().to_vec(),
                    Err(payload) => panic::resume_unwind(payload),
                }
            }
            _ => unreachable!("Other commands shouldn't reach `execute`"),
        })
    }

    fn read_input(&mut self) -> Result<(SourceTree, String)> {
        // Possibly this should be called by the relevant subcommands passing in
        // `input`, rather than matching on them and grabbing `input` from
        // `self`? But possibly if everything moves to `io_args`, then this is
        // quite reasonable?
        let io_args = self
            .io_args()
            .ok_or_else(|| anyhow!("internal error: command does not take input & output"))?;
        let input = &mut io_args.input;

        // Don't wait without a prompt when running `prqlc compile` —
        // it's confusing whether it's waiting for input or not. This
        // offers the prompt.
        //
        // See https://github.com/PRQL/prql/issues/3228 for details on us not
        // yet using `input.is_tty()`.
        if input.path() == Path::new("-") && std::io::stdin().is_terminal() {
            #[cfg(unix)]
            eprintln!("Enter PRQL, then press ctrl-d to compile:\n");
            #[cfg(windows)]
            eprintln!("Enter PRQL, then press ctrl-z to compile:\n");
        }

        let sources = read_files(input)?;

        let main_path = io_args.main_path.clone().unwrap_or_default();

        Ok((sources, main_path))
    }

    fn write_output(&mut self, data: &[u8]) -> Result<()> {
        let mut output = self
            .io_args()
            .ok_or_else(|| anyhow!("internal error: command does not take input & output"))?
            .output
            .clone();
        Ok(output.write_all(data)?)
    }
}

fn has_debug_log(cli: &Cli) -> bool {
    matches!(
        cli.command,
        Some(Command::Compile {
            debug_log: Some(_),
            ..
        })
    )
}

pub fn write_log(path: &std::path::Path) -> Result<()> {
    let debug_log = if let Some(debug_log) = debug::log_finish() {
        debug_log
    } else {
        return Err(anyhow!(
            "debug log was started, but it cannot be found after compilation"
        ));
    };
    // `BufWriter` flushes on drop but discards any error it meets there, so
    // each branch flushes explicitly: without it a full disk truncates the log
    // and the command still reports success.
    match path.extension().and_then(|s| s.to_str()) {
        Some("json") => {
            let mut file = BufWriter::new(File::create(path)?);
            serde_json::to_writer(&mut file, &debug_log)?;
            file.flush()?;
        }
        Some("html") => {
            let mut file = BufWriter::new(File::create(path)?);
            // The cause is interpolated rather than attached with
            // `.context()`: `main` prints the error with `{error}`, anyhow's
            // `Display`, which shows the outermost message alone.
            debug::render_log_to_html(&mut file, &debug_log)
                .and_then(|()| file.flush())
                .map_err(|err| anyhow!("failed to write the debug log to {path:?}: {err}"))?;
        }
        _ => {
            return Err(anyhow!("unknown debug log format for file {path:?}"));
        }
    }
    Ok(())
}

/// Lex a single source, labelling any error with the source's own path rather
/// than the empty one [prql_to_tokens] composes against.
fn lex_single_source(path: &std::path::Path, source: &str) -> Result<prqlc::lr::Tokens> {
    prql_to_tokens(source).map_err(|e| {
        e.composed(&SourceTree::single(path.to_path_buf(), source.to_string()))
            .into()
    })
}

fn drop_module_def(stmts: &mut Vec<pr::Stmt>, name: &str) {
    stmts.retain(|x| x.kind.as_module_def().is_none_or(|m| m.name != name));
}

fn read_files(input: &mut clio::ClioPath) -> Result<SourceTree> {
    // Should this function move to a SourceTree constructor?
    let root = input.path();

    let mut sources = HashMap::new();
    for file in input.clone().files(has_extension("prql"))? {
        let path = file.path().strip_prefix(root)?.to_owned();

        let mut file_contents = String::new();
        file.open()?.read_to_string(&mut file_contents)?;

        sources.insert(path, file_contents);
    }
    if sources.is_empty() {
        let error =
            prqlc::Error::new_simple(format!("No `.prql` files found in `{}`", root.display()));
        return Err(prqlc::ErrorMessages::from(error).into());
    }
    Ok(SourceTree::new(sources, Some(root.to_path_buf())))
}

fn combine_prql_and_frames(source: &str, frames: Vec<(Option<pr::Span>, pl::Lineage)>) -> String {
    let source = Source::from(source);
    let lines = source.lines().collect_vec();
    let width = lines.iter().map(|l| l.len()).max().unwrap_or(0);

    // Not sure this is the nicest construction. Some of this was added in the
    // upgrade from ariande 0.3.0 to 0.4.0 and possibly there are more elegant
    // ways to build the output. (Though `.get_line_text` seems to be the only
    // method to get actual text out of a `Source`...)
    let mut printed_lines_count = 0;
    let mut result = Vec::new();
    for (span, frame) in frames {
        if let Some(span) = span {
            let line_len = source.get_line_range(&Range::from(span)).end - 1;

            while printed_lines_count < line_len {
                result.push(
                    source
                        .get_line_text(source.line(printed_lines_count).unwrap())
                        .unwrap()
                        // Ariadne 0.4.1 added a line break at the end of the line, so we
                        // trim it.
                        .trim_end()
                        .to_string(),
                );
                printed_lines_count += 1;
            }

            if printed_lines_count >= lines.len() {
                break;
            }
            let chars: String = source
                .get_line_text(source.line(printed_lines_count).unwrap())
                .unwrap()
                // Ariadne 0.4.1 added a line break at the end of the line, so we
                // trim it.
                .trim_end()
                .to_string();
            printed_lines_count += 1;

            result.push(format!("{chars:width$} # {frame}"));
        }
    }
    for line in lines.iter().skip(printed_lines_count) {
        result.push(
            source
                .get_line_text(line.to_owned())
                .unwrap()
                .trim_end()
                .to_string(),
        );
    }

    result.into_iter().join("\n") + "\n"
}

/// Unit tests for `prqlc`. Integration tests (where we call the actual binary)
/// are in `prqlc/prqlc/tests/integration/cli/`.
#[cfg(test)]
mod tests {
    use insta::{assert_debug_snapshot, assert_snapshot};

    use super::*;

    #[test]
    fn drop_named_module_def() {
        let module = |name: &str| {
            pr::Stmt::new(pr::StmtKind::ModuleDef(pr::ModuleDef {
                name: name.to_string(),
                stmts: Vec::new(),
            }))
        };
        let mut stmts = vec![
            module("std"),
            module("user"),
            pr::Stmt::new(pr::StmtKind::VarDef(pr::VarDef {
                kind: pr::VarDefKind::Let,
                name: "value".to_string(),
                value: None,
                ty: None,
            })),
        ];

        drop_module_def(&mut stmts, "std");

        let remaining = stmts
            .iter()
            .map(|stmt| {
                stmt.kind
                    .as_module_def()
                    .map_or("<non-module>", |module| module.name.as_str())
            })
            .collect::<Vec<_>>();
        assert_debug_snapshot!(remaining, @r#"
        [
            "user",
            "<non-module>",
        ]
        "#);
    }

    #[test]
    fn layouts() {
        let output = Command::execute(
            &Command::Debug(DebugCommand::Annotate(IoArgs::default())),
            &mut r#"
from initial_table
select {f = first_name, l = last_name, gender}
derive full_name = f"{f} {l}"
take 23
select {f"{l} {f}", full = full_name, gender}
sort full
        "#
            .into(),
            "",
        )
        .unwrap();
        assert_snapshot!(String::from_utf8(output).unwrap().trim(),
        @r#"
        from initial_table
        select {f = first_name, l = last_name, gender}  # [f, l, initial_table.gender]
        derive full_name = f"{f} {l}"                   # [f, l, initial_table.gender, full_name]
        take 23                                         # [f, l, initial_table.gender, full_name]
        select {f"{l} {f}", full = full_name, gender}   # [?, full, initial_table.gender]
        sort full                                       # [?, full, initial_table.gender]
        "#);
    }

    #[test]
    fn layouts_trailing_lines() {
        // Lines after the last annotated line keep a single line break
        let output = Command::execute(
            &Command::Debug(DebugCommand::Annotate(IoArgs::default())),
            &mut "from t\ntake 1\n# trailing\n# more\n".into(),
            "",
        )
        .unwrap();
        assert_debug_snapshot!(String::from_utf8(output).unwrap(), @r#""from t\ntake 1      # [7.*]\n# trailing\n# more\n""#);
    }

    /// Check we get an error on a bad input
    #[test]
    fn compile_bad() {
        anstream::ColorChoice::Never.write_global();

        let result = Command::execute(
            &Command::Compile {
                io_args: IoArgs::default(),
                signature_comment: false,
                format: true,
                target: "sql.any".to_string(),
                debug_log: None,
            },
            &mut "asdf".into(),
            "",
        );

        assert_snapshot!(&result.unwrap_err().to_string(), @"
        Error:
           ╭─[ :1:1 ]
           │
         1 │ asdf
           │ ──┬─
           │   ╰─── Unknown name `asdf`
        ───╯
        ");
    }

    #[test]
    fn compile() {
        let result = Command::execute(
            &Command::Compile {
                io_args: IoArgs::default(),
                signature_comment: false,
                format: true,
                target: "sql.any".to_string(),
                debug_log: None,
            },
            &mut SourceTree::new(
                [
                    ("Project.prql".into(), "orders.x | select y".to_string()),
                    (
                        "orders.prql".into(),
                        "let x = (from z | select {y, u})".to_string(),
                    ),
                ],
                None,
            ),
            "main",
        )
        .unwrap();
        assert_snapshot!(String::from_utf8(result).unwrap().trim(), @"
        WITH
        x AS (
          SELECT
            y,
            u
          FROM
            z
        )
        SELECT
          y
        FROM
          x
        ");
    }

    #[test]
    fn parse() {
        let output = Command::execute(
            &Command::Parse {
                io_args: IoArgs::default(),
                format: Format::Yaml,
            },
            &mut "from x | select y".into(),
            "",
        )
        .unwrap();

        assert_snapshot!(String::from_utf8(output).unwrap().trim(), @"
        name: Project
        stmts:
        - VarDef:
            kind: Main
            name: main
            value:
              Pipeline:
                exprs:
                - FuncCall:
                    name:
                      Ident:
                      - from
                      span: 1:0-4
                    args:
                    - Ident:
                      - x
                      span: 1:5-6
                  span: 1:0-6
                - FuncCall:
                    name:
                      Ident:
                      - select
                      span: 1:9-15
                    args:
                    - Ident:
                      - y
                      span: 1:16-17
                  span: 1:9-17
              span: 1:0-17
          span: 1:0-17
        ");
    }
    #[test]
    fn lex() {
        let output = Command::execute(
            &Command::Lex {
                io_args: IoArgs::default(),
                format: Format::Yaml,
            },
            &mut "from x | select y".into(),
            "",
        )
        .unwrap();

        // TODO: terser output; maybe serialize span as `0..4`? Remove the
        // `!Ident` complication?
        assert_snapshot!(String::from_utf8(output).unwrap().trim(), @"
        - kind: Start
          span:
            start: 0
            end: 0
        - kind: !Ident from
          span:
            start: 0
            end: 4
        - kind: !Ident x
          span:
            start: 5
            end: 6
        - kind: !Control '|'
          span:
            start: 7
            end: 8
        - kind: !Ident select
          span:
            start: 9
            end: 15
        - kind: !Ident y
          span:
            start: 16
            end: 17
        ");
    }
    #[test]
    fn lex_nested_enum() {
        let output = Command::execute(
            &Command::Lex {
                io_args: IoArgs::default(),
                format: Format::Yaml,
            },
            &mut r#"
            from tracks
            take 10
            "#
            .into(),
            "",
        )
        .unwrap();

        assert_snapshot!(String::from_utf8(output).unwrap().trim(), @"
        - kind: Start
          span:
            start: 0
            end: 0
        - kind: NewLine
          span:
            start: 0
            end: 1
        - kind: !Ident from
          span:
            start: 13
            end: 17
        - kind: !Ident tracks
          span:
            start: 18
            end: 24
        - kind: NewLine
          span:
            start: 24
            end: 25
        - kind: !Ident take
          span:
            start: 37
            end: 41
        - kind: !Literal
            Integer: 10
          span:
            start: 42
            end: 44
        - kind: NewLine
          span:
            start: 44
            end: 45
        ");
    }
}
