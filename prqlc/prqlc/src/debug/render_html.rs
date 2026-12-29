use std::collections::HashMap;
use std::fmt::{Debug, Result, Write};
use std::iter::Peekable;

use crate::sql::pq_ast;
use crate::utils::escape_html;
use crate::{codegen, SourceTree};

use super::log::*;
use crate::ir::{decl, pl, rq};
use itertools::Itertools;
use prqlc_parser::lexer::lr;
use prqlc_parser::parser::pr;

pub fn render_log_to_html<W: std::io::Write>(
    writer: W,
    debug_log: &DebugLog,
) -> std::io::Result<()> {
    let mut io_writer = IoWriter {
        inner: writer,
        error: None,
    };

    write_debug_log(&mut io_writer, debug_log).map_err(|err| io_writer.into_io_error(err))
}

/// Adapts a [std::io::Write] to the [core::fmt::Write] that the `write!`
/// machinery below needs.
struct IoWriter<W: std::io::Write> {
    inner: W,
    /// The `io::Error` that stopped the write, kept because the
    /// [core::fmt::Error] returned in its place cannot carry it.
    error: Option<std::io::Error>,
}

impl<W: std::io::Write> IoWriter<W> {
    /// Recovers the cause behind a [core::fmt::Error]: `write_str` can only
    /// report *that* the write failed, so the [std::io::Error] it met is taken
    /// back off the writer here. A full disk, a permission failure or an
    /// interrupted write then reaches the caller intact.
    fn into_io_error(self, err: core::fmt::Error) -> std::io::Error {
        self.error.unwrap_or_else(|| std::io::Error::other(err))
    }
}

impl<W: std::io::Write> core::fmt::Write for IoWriter<W> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        // `write_all` rather than `write`: a single `write` is free to consume
        // only part of the slice, which would drop the rest of the fragment
        // silently. Fragments here are unbounded — a whole escaped source file
        // or the whole generated SQL arrives as one `write_str`.
        self.inner.write_all(s.as_bytes()).map_err(|err| {
            self.error = Some(err);
            std::fmt::Error
        })
    }
}

fn write_debug_log<W: Write>(w: &mut W, debug_log: &DebugLog) -> Result {
    writeln!(w, "<!doctype html>")?;
    writeln!(w, "<html>")?;
    writeln!(w, "<head>")?;
    writeln!(w, r#"<meta charset="utf-8">"#)?;
    writeln!(w, "<title>prqlc debug log {}</title>", debug_log.started_at)?;
    writeln!(w, r#"<meta name="generator" content="prqlc">"#)?;
    writeln!(w, r#"<meta name="robots" content="noindex">"#)?;
    writeln!(w, "<style>{CSS_STYLES}</style>")?;
    writeln!(w, "<script>{JS_SCRIPT}</script>")?;
    writeln!(w, "</head>")?;
    writeln!(w, "<body>")?;

    // header
    {
        writeln!(w, "<header>")?;
        writeln!(w, "<h1>prqlc debug log</h1>")?;

        write_key_values(
            w,
            &[
                ("started_at", &debug_log.started_at),
                ("version", &debug_log.version),
            ],
        )?;
        writeln!(w, "</header>")?;
    }

    // pre-stage entries (this should be mostly source PRQL)
    for (index, entry) in debug_log.entries.iter().enumerate() {
        if let DebugEntryKind::NewStage(_) = &entry.kind {
            break;
        }

        match &entry.kind {
            DebugEntryKind::Message(message) => {
                write_message(w, message)?;
            }
            _ => {
                write_titled_entry(w, index, entry)?;
            }
        }
    }

    {
        writeln!(w, "<div class=message-filter>")?;
        for level in ["off", "error", "warn", "info", "debug", "trace"] {
            writeln!(
                w,
                r#"<input type="radio" name="message-filter" id="msg-filter-{level}">"#
            )?;
            writeln!(w, r#"<label for="msg-filter-{level}">{level}</label>"#)?;
        }

        writeln!(w, "</div>")?;
    }

    {
        writeln!(w, "<main class=tab-container>")?;
        // stage tabs

        // tab handles
        let mut entries = debug_log.entries.iter().peekable();
        while entries.peek().is_some() {
            write_stage_handles(w, &mut entries)?;
        }

        // tab panels
        writeln!(w, "<div class=tab-panels>")?;
        let mut entries = debug_log.entries.iter().enumerate().peekable();
        while entries.peek().is_some() {
            write_stage_contents(w, &mut entries)?;
        }
        writeln!(w, "</div>")?;

        writeln!(w, "</main>")?;
    }

    writeln!(w, "</body>")?;
    writeln!(w, "</html>")?;

    Ok(())
}

fn write_stage_handles<'a, W: Write>(
    w: &mut W,
    entries: &mut Peekable<impl Iterator<Item = &'a DebugEntry>>,
) -> Result {
    // find a new stage
    let stage = loop {
        match entries.next() {
            Some(entry) => {
                if let DebugEntryKind::NewStage(s) = entry.kind {
                    break s;
                }
            }
            None => return Ok(()),
        }
    };

    let stage_name = stage.full_name();

    writeln!(
        w,
        r#"<input type="radio" name="stage-tab" id="{stage_name}-tab" aria-controls="{stage_name}">"#
    )?;
    writeln!(w, r#"<label for="{stage_name}-tab">{stage_name}</label>"#)?;

    Ok(())
}

fn write_stage_contents<'a, W: Write>(
    w: &mut W,
    entries: &mut Peekable<impl Iterator<Item = (usize, &'a DebugEntry)>>,
) -> Result {
    // find a new stage
    let stage = loop {
        match entries.next() {
            Some((_, entry)) => {
                if let DebugEntryKind::NewStage(s) = entry.kind {
                    break s;
                }
            }
            None => return Ok(()),
        }
    };

    writeln!(w, "<section id={} class=tab-panel>", stage.full_name())?;
    while let Some((_, entry)) = entries.peek() {
        if matches!(entry.kind, DebugEntryKind::NewStage(_)) {
            break;
        }
        let (index, entry) = entries.next().unwrap();

        match &entry.kind {
            DebugEntryKind::Message(message) => {
                write_message(w, message)?;
            }
            _ => {
                write_titled_entry(w, index, entry)?;
            }
        }
    }
    writeln!(w, "</section>")?;
    Ok(())
}

fn write_message<W: Write>(w: &mut W, message: &Message) -> Result {
    writeln!(w, r#"<div class="entry msg-{}">"#, message.level)?;
    write!(w, "[<b>{}</b>", message.level)?;
    if let Some(module_path) = &message.module_path {
        write!(w, r#" {module_path}"#)?;
    }
    writeln!(w, "] {}", escape_html(&message.text))?;
    writeln!(w, "</div>")
}

fn write_titled_entry<W: Write>(w: &mut W, index: usize, entry: &DebugEntry) -> Result {
    writeln!(w, r#"<div class=entry>"#)?;
    let entry_id = format!("entry-{index}");

    writeln!(
        w,
        "<input id={entry_id} class=entry-collapse type=checkbox>"
    )?;

    {
        writeln!(w, r#"<label for={entry_id} class="entry-label clickable">"#)?;
        let kind = entry.kind.as_ref()[4..].to_ascii_uppercase();
        writeln!(
            w,
            r#"[<b>REPRESENTATION</b>] <span class="yellow">{kind}</span>"#,
        )?;
        writeln!(w, r#"</label>"#)?;
    }

    {
        writeln!(w, r#"<div class="entry-content">"#)?;
        match &entry.kind {
            DebugEntryKind::ReprPrql(a) => write_repr_prql(w, a)?,
            DebugEntryKind::ReprLr(a) => write_repr_lr(w, a)?,
            DebugEntryKind::ReprPr(a) => write_repr_pr(w, a)?,
            DebugEntryKind::ReprPl(a) => write_repr_pl(w, a)?,
            DebugEntryKind::ReprDecl(a) => write_repr_decl(w, a)?,
            DebugEntryKind::ReprRq(a) => write_repr_rq(w, a)?,
            DebugEntryKind::ReprPqEarly(a) => write_repr_pq_early(w, a)?,
            DebugEntryKind::ReprPq(a) => write_repr_pq(w, a)?,
            DebugEntryKind::ReprSqlParser(a) => write_repr_sql_parser(w, a)?,
            DebugEntryKind::ReprSql(a) => write_repr_sql(w, a)?,
            DebugEntryKind::NewStage(_) | DebugEntryKind::Message(_) => unreachable!(),
        }
        writeln!(w, "</div>")?;
    }

    writeln!(w, "</div>")?;
    Ok(())
}

fn write_repr_prql<W: Write>(w: &mut W, source_tree: &SourceTree) -> Result {
    writeln!(w, r#"<div class="prql repr">"#)?;

    write_key_values(w, &[("root", &source_tree.root)])?;

    let reverse_ids: HashMap<_, _> = source_tree
        .source_ids
        .iter()
        .map(|(id, path)| (path, id))
        .collect();

    for (path, source) in &source_tree.sources {
        writeln!(w, r#"<div class="source indent">"#)?;

        let source_id = reverse_ids.get(path).unwrap();
        write_key_values(w, &[("path", &path), ("source_id", source_id)])?;

        let source_escaped = escape_html(source);
        writeln!(
            w,
            r#"<code id="source-{source_id}">{source_escaped}</code>"#
        )?;
        writeln!(w, "</div>")?; // source
    }

    writeln!(w, "</div>")
}

fn write_repr_lr<W: Write>(w: &mut W, tokens: &lr::Tokens) -> Result {
    writeln!(w, r#"<table class="lr repr">"#)?;

    for token in &tokens.0 {
        writeln!(w, r#"<tr class="token">"#,)?;
        writeln!(w, "<td>{}</td>", escape_html(&format!("{:?}", token.kind)))?;
        writeln!(
            w,
            r#"<td><span class="span">{}:{}</span></td>"#,
            token.span.start, token.span.end
        )?;
        writeln!(w, "</tr>")?;
    }

    writeln!(w, "</table>")
}

fn write_repr_pr<W: Write>(w: &mut W, ast: &pr::ModuleDef) -> Result {
    writeln!(w, r#"<div class="pr repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_pl<W: Write>(w: &mut W, ast: &pl::ModuleDef) -> Result {
    writeln!(w, r#"<div class="pl repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_decl<W: Write>(w: &mut W, root_mod: &decl::RootModule) -> Result {
    writeln!(w, r#"<div class="decl repr">"#)?;

    for (name, decl) in root_mod.module.names.iter().sorted_by_key(|x| x.0.as_str()) {
        write_decl(w, decl, name, &root_mod.span_map)?;
    }

    writeln!(w, "</div>")
}

fn write_repr_rq<W: Write>(w: &mut W, ast: &rq::RelationalQuery) -> Result {
    writeln!(w, r#"<div class="rq repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_pq_early<W: Write>(w: &mut W, ast: &[pq_ast::SqlTransform]) -> Result {
    writeln!(w, r#"<div class="pq repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_pq<W: Write>(w: &mut W, ast: &pq_ast::SqlQuery) -> Result {
    writeln!(w, r#"<div class="pq repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_sql_parser<W: Write>(w: &mut W, ast: &sqlparser::ast::Query) -> Result {
    writeln!(w, r#"<div class="sql-parser repr">"#)?;

    let json = serde_json::to_string(ast).unwrap();
    let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
    write_json_ast_node(w, json_node, false)?;

    writeln!(w, "</div>")
}

fn write_repr_sql<W: Write>(w: &mut W, query: &str) -> Result {
    writeln!(w, r#"<div class="sql repr">"#)?;
    writeln!(w, "<pre><code>{}</code></pre>", escape_html(query))?;
    writeln!(w, "</div>")
}

fn write_key_values<W: Write>(w: &mut W, pairs: &[(&'static str, &dyn Debug)]) -> Result {
    writeln!(w, r#"<div class="key-values">"#)?;
    for (k, v) in pairs {
        writeln!(
            w,
            r#"<div><b class="blue">{k}</b>: {}</div>"#,
            escape_html(&format!("{v:?}"))
        )?;
    }
    writeln!(w, "</div>")
}

/// A hacky way to reconstruct AST nodes from their JSON serialization.
/// Finds structures that look like `{ "BinOp": { ... }, "span": ... }`
/// and converts them to `<div class=ast-node>...</div>`.
fn write_json_ast_node<W: Write>(
    w: &mut W,
    node: serde_json::Value,
    is_node_contents: bool,
) -> Result {
    match node {
        serde_json::Value::Null => write!(w, "None"),
        serde_json::Value::Bool(b) => write!(w, "{b}"),
        serde_json::Value::Number(n) => write!(w, "{n}"),
        serde_json::Value::String(s) => write!(w, "{}", escape_html(&s)),
        serde_json::Value::Array(items) => {
            writeln!(w, r#"<ul class="json-array">"#)?;
            for item in items {
                write!(w, "<li>")?;
                write_json_ast_node(w, item, false)?;
                write!(w, "</li>")?;
            }
            writeln!(w, "</ul>")?;
            Ok(())
        }
        serde_json::Value::Object(properties) => {
            // An AST node's `id` is an integer and its `span` a string, or
            // either is null. The value types matter as well as the keys:
            // `FuncCall::named_args` is an object keyed by argument names, so a
            // call such as `f id:1` carries an `"id"` key whose value is an
            // expression object.
            let is_ast_node = properties
                .get("span")
                .is_some_and(|v| v.is_null() || v.is_string())
                || properties
                    .get("id")
                    .is_some_and(|v| v.is_null() || v.is_i64())
                || (properties.len() == 1
                    && !is_node_contents
                    && !properties.contains_key("id")
                    && !properties.contains_key("span")
                    // `write_ast_node_from_object` takes `ty` as the node's
                    // type, so a lone `ty:` named argument would vanish.
                    && !properties.contains_key("ty")
                    && properties.values().next().unwrap().is_object());
            if is_ast_node {
                return write_ast_node_from_object(w, properties);
            }

            writeln!(w, r#"<div class="json-object">"#)?;
            for (key, value) in properties {
                // Keys originate in the query as well — a backtick-quoted named
                // argument becomes a key of `FuncCall::named_args`.
                let key_escaped = escape_html(&key);
                if key == "ty" || key == "return_ty" {
                    // Special case for better type printing. A `ty:` named
                    // argument also lands here, carrying an expression rather
                    // than a type, so only a value that is a type (or an
                    // absent one) takes this path.
                    if value.is_null() {
                        continue;
                    }
                    if let Ok(ty) = serde_json::from_value::<pr::Ty>(value.clone()) {
                        let ty_prql = escape_html(&codegen::write_ty(&ty));
                        write!(w, r#"<span>{key_escaped}: {ty_prql}</span>"#)?;
                        continue;
                    }
                }

                write!(w, r#"<span>{key_escaped}: </span><div class="json-value">"#)?;
                write_json_ast_node(w, value, false)?;
                writeln!(w, "</div>")?;
            }
            writeln!(w, "</div>")
        }
    }
}

fn write_ast_node_from_object<W: Write>(
    w: &mut W,
    mut properties: serde_json::Map<String, serde_json::Value>,
) -> Result {
    let id: Option<i64> = properties.remove("id").and_then(|s| match s {
        serde_json::Value::Null => None,
        serde_json::Value::Number(n) if n.is_i64() => n.as_i64(),
        _ => unreachable!("expected id to be int, got: {}", s),
    });
    let span: Option<String> = properties.remove("span").and_then(|s| match s {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s),
        _ => None,
        // We previously used to error, but sqlparser now has a type that
        // doesn't include spans, so we just ignore it.
        // _ => unreachable!("expected span to be string, got: {}", s),
    });
    let ty: Option<serde_json::Value> = properties.remove("ty");

    let first_item = properties.into_iter().next();
    let (name, contents) =
        first_item.unwrap_or_else(|| ("<empty>".into(), serde_json::Value::Null));

    write!(w, r#"<details class=ast-node open tabindex=2>"#)?;

    {
        write!(w, "<summary class=header>")?;

        let h2_id = id.map(|i| format!("id=ast-{i} ")).unwrap_or_default();
        write!(w, "<h2 {h2_id}class=clickable>{}</h2>", escape_html(&name))?;

        if let Some(id) = id {
            write!(w, r#"<span>id={id}</span>"#)?;
        }
        if let Some(span) = span {
            write!(w, r#"<span class="span">{span}</span>"#)?;
        }
        if let Some(ty) = ty {
            let ty_json = ty.to_string();
            if let Ok(ty) = serde_json::from_str::<pr::Ty>(&ty_json) {
                let ty_prql = escape_html(&codegen::write_ty(&ty));
                write!(w, r#"<span class="ty">{ty_prql}</span>"#)?;
            }
        }
        write!(w, "</summary>")?;
    }

    {
        write!(w, r#"<content class="contents indent">"#)?;
        write_json_ast_node(w, contents, true)?;
        write!(w, "</content>")?;
    }

    write!(w, "</details>")
}

fn write_decl<W: Write>(
    w: &mut W,
    decl: &decl::Decl,
    name: &String,
    span_map: &HashMap<usize, pr::Span>,
) -> Result {
    let open = if name != "std" { " open" } else { "" };
    write!(w, r#"<details class="ast-node" {open} tabindex=2>"#)?;

    // header
    {
        write!(w, "<summary class=header>")?;
        write!(
            w,
            r#"<h2 class="clickable blue">{}</h2>"#,
            escape_html(name)
        )?;

        let span = decl.declared_at.as_ref().and_then(|id| span_map.get(id));
        if let Some(span) = span {
            write!(w, r#"<span class="span">{span:?}</span>"#)?;
        }
        write!(w, "</summary>")?; // header
    }

    {
        write!(w, r#"<content class="contents indent">"#)?;
        match &decl.kind {
            decl::DeclKind::Module(m) => {
                for (name, decl) in m.names.iter().sorted_by_key(|x| x.0.as_str()) {
                    write_decl(w, decl, name, span_map)?;
                }
            }
            decl::DeclKind::Expr(expr) => {
                let json = serde_json::to_string(expr).unwrap();
                let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
                write_json_ast_node(w, json_node, false)?;
            }
            decl::DeclKind::Ty(ty) => {
                writeln!(w, r#"<span>{}</span>"#, escape_html(&codegen::write_ty(ty)))?;
            }
            decl::DeclKind::TableDecl(table_decl) => {
                let json = serde_json::to_string(table_decl).unwrap();
                let json_node: serde_json::Value = serde_json::from_str(&json).unwrap();
                write_json_ast_node(w, json_node, false)?;
            }
            _ => {
                write!(w, r#"<div>{}</div>"#, escape_html(&decl.kind.to_string()))?;
            }
        }
        write!(w, "</content>")?;
    }

    write!(w, "</details>")
}

const CSS_STYLES: &str = r#"
body {
    font-size: 12px;
    font-family: monospace;

    --background: #1F1F1F;
    --background-hover: #4D4F51;
    --background-focus: #623315;
    --text: #CACACA;
    --text-blue: #4ebffc;
    --text-green: #4BBFA7;
    --text-yellow: #DCDCAA;
    --text-muted: gray;

    background-color: var(--background);
    color: var(--text);
}

summary::marker {
    content: "";
}

.clickable {
    cursor: pointer;
    text-decoration: underline;
}

.highlight-hover {
    background-color: var(--background-hover);
}
.highlight-focus {
    background-color: var(--background-focus);
}
.yellow {
    color: var(--text-yellow);
}
.blue:not(#fakeId) {
    color: var(--text-blue);
}
.muted {
    color: var(--text-muted);
}

.key-values {
    display: flex;
    gap: 1em;
}

.tab-container > .tab-panels > .tab-panel {
    display: none;
}
.tab-container > input:first-child:checked ~ .tab-panels > .tab-panel:first-child,
.tab-container > input:nth-child(3):checked ~ .tab-panels > .tab-panel:nth-child(2),
.tab-container > input:nth-child(5):checked ~ .tab-panels > .tab-panel:nth-child(3),
.tab-container > input:nth-child(7):checked ~ .tab-panels > .tab-panel:nth-child(4),
.tab-container > input:nth-child(9):checked ~ .tab-panels > .tab-panel:nth-child(5),
.tab-container > input:nth-child(11):checked ~ .tab-panels > .tab-panel:nth-child(6),
.tab-container > input:nth-child(13):checked ~ .tab-panels > .tab-panel:nth-child(7),
.tab-container > input:nth-child(15):checked ~ .tab-panels > .tab-panel:nth-child(8),
.tab-container > input:nth-child(17):checked ~ .tab-panels > .tab-panel:nth-child(9) {
    display: block;
}
.tab-container > input {
    display: none;
}
.tab-container > label {
    display: inline-block;
    padding: 1em;
    cursor: pointer;
    border: 1px solid transparent;
    border-bottom: 0;
}
.tab-container > input:checked + label {
    border-color: var(--text);
    border-bottom: 1px solid var(--background);
    margin-bottom: -1px;
}

section.tab-panel {
    border-top: 1px solid;
    padding-top: 1rem;
}

.entry {
    &>.entry-label {
        margin: 0;
        display: block;
    }
    &>.entry-collapse {
        display: none;
    }
    &>.entry-collapse:checked + .entry-label + .entry-content {
        display: none;
    }
    &>.entry-content {
        display: flex;
        flex-direction: column;
    }
}

.msg-ERROR, .msg-WARN, .msg-INFO, .msg-DEBUG, .msg-TRACE {
    display: none;
}
.msg-filter-error .msg-ERROR {
    display: block;
}
.msg-filter-warn .msg-WARN,
.msg-filter-warn .msg-ERROR {
    display: block;
}
.msg-filter-info .msg-INFO,
.msg-filter-info .msg-WARN,
.msg-filter-info .msg-ERROR {
    display: block;
}
.msg-filter-debug .msg-DEBUG,
.msg-filter-debug .msg-INFO,
.msg-filter-debug .msg-WARN,
.msg-filter-debug .msg-ERROR {
    display: block;
}
.msg-filter-trace .msg-TRACE,
.msg-filter-trace .msg-DEBUG,
.msg-filter-trace .msg-INFO,
.msg-filter-trace .msg-WARN,
.msg-filter-trace .msg-ERROR {
    display: block;
}

code {
    white-space: preserve;
    word-break: keep-all;
}
.indent {
    padding-left: 1em;
    margin-top: 2px;
    border-left: 1px solid gray;
}
.span {
    color: var(--text-muted);
}
table.repr.lr {
    border-collapse: collapse;
}

.ast-node>.header {
    display: flex;
}
.ast-node>.contents {
    display: block;
}
.ast-node>.header>h2 {
    font-size: inherit;
    color: var(--text-green);
    margin: 0;
}
.ast-node>.header>span {
    display: inline-block;
    margin-left: 1em;
}
.ast-node:not([open])>.header::after {
    content: '...';
    margin-left: 1em;
}
.ast-node>.contents.indent>.json-array,
.ast-node>.contents.indent>.json-object {
    padding-left: 0;
}
.ast-node:focus {
    background-color: var(--background-focus);
}

.json-array {
    margin: 0;
    list-style-type: "- ";
}
.json-array,.json-object,.json-value {
    padding-left: 1em;
}
"#;

const JS_SCRIPT: &str = r#"
const ast_node_mousedown = (event) => {
    event.stopPropagation();

    const ast_node = event.currentTarget;

    if (document.activeElement == ast_node) {
        // unfocus after click (and focusing) is finished
        setTimeout(() => {
            ast_node.blur();
            highlight(null, null, 'highlight-focus');
        }, 0)
    }
};

const ast_node_focus = (event) => {
    event.stopPropagation();

    const ast_node = event.currentTarget;

    const span_element = ast_node.querySelector(':scope > .header > .span');
    highlight(span_element, null, 'highlight-focus');
};

const ast_node_mouseover = (event) => {
    if (document.activeElement != document.body) {
        // something else has focus, we don't show hover highlight
        event.stopPropagation();
        return;
    }

    const ast_node = event.currentTarget;
    if (ast_node.classList.contains("highlight-hover")) {
        event.stopPropagation();
        return;
    }

    // find the span DOM node
    const span_element = ast_node.querySelector(':scope > .header > .span');
    if (!span_element) {
        // if there is no node, return without stopping propagation
        return;
    }

    event.stopPropagation();
    highlight(span_element, ast_node, 'highlight-hover');
}

const highlight = (span_element, origin_element, highlight_class) => {
    // remove all existing highlights
    document.querySelectorAll("." + highlight_class).forEach(e => {
        e.classList.remove(highlight_class);
    });

    // highlight origin element
    if (origin_element) {
        origin_element.classList.add(highlight_class);
    }

    // highlight source
    if (span_element) {
        const span = extract_span(span_element);
        const code_element = document.getElementById(`source-${span.source_id}`);
        if (!code_element) {
            console.error(`cannot find source with id=${span.source_id}`);
        } else {
            const source_text = code_element.innerText;

            const before = escape_html(source_text.substring(0, span.start));
            const selected = escape_html(source_text.substring(span.start, span.end));
            const after = escape_html(source_text.substring(span.end));
            code_element.innerHTML = `${before}<span class=${highlight_class}>${selected}</span>${after}`;
        }
    }
};

const escape_html = (text) => {
    return text
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#039;");
}

const extract_span = (span_element) => {
    const parts = span_element.innerText.split(':');
    const source_id = Number.parseInt(parts[0]);
    const start_end = parts[1].split('-');
    const start = Number.parseInt(start_end[0]);
    const end = Number.parseInt(start_end[1]);
    return { source_id, start, end };
};

const message_filter_change = (event) => {
    if (!event.target.checked) {
        return;
    }
    const active_id = document.querySelector(".message-filter > input:checked").id;

    const main = document.getElementsByTagName('main')[0];
    main.classList.forEach(c => {
        if (c.startsWith("msg-filter-")) {
            main.classList.remove(c);
        }
    });
    main.classList.add(active_id);
};

document.addEventListener('DOMContentLoaded', () => {
    const ast_nodes = document.querySelectorAll(".ast-node");
    ast_nodes.forEach(ast_node => {
        ast_node.addEventListener("mouseover", ast_node_mouseover);
        ast_node.addEventListener("mousedown", ast_node_mousedown);
        ast_node.addEventListener("focus", ast_node_focus);
    });

    const message_filter_nodes = document.querySelectorAll(".message-filter > input");
    message_filter_nodes.forEach(node => {
        node.addEventListener("change", message_filter_change);
    });
});
"#;

#[cfg(test)]
mod tests {
    use insta::assert_snapshot;

    use super::*;

    /// Every writer that interpolates user-controlled text into the debug page
    /// has to escape it. Source, SQL, log text, declaration names and JSON
    /// string leaves all originate in the compiled query, so `<`, `>` and `&`
    /// reach them verbatim — unescaped, a `select {a = "<script>…"}` both
    /// mangles the page and runs in the browser that opens it.
    #[test]
    fn escapes_user_content() {
        let mut w = String::new();

        write_repr_sql(&mut w, "SELECT '<script>alert(1)</script>' AS a").unwrap();

        write_message(
            &mut w,
            &Message {
                level: "DEBUG".to_string(),
                file: None,
                line: None,
                module_path: None,
                text: "folding `a < b & c > d`".to_string(),
            },
        )
        .unwrap();

        write_key_values(&mut w, &[("path", &"<a&b>.prql")]).unwrap();

        write_json_ast_node(
            &mut w,
            serde_json::Value::String("<script>alert(1)</script>".to_string()),
            false,
        )
        .unwrap();

        assert_snapshot!(w, @r#"
        <div class="sql repr">
        <pre><code>SELECT &#39;&lt;script&gt;alert(1)&lt;/script&gt;&#39; AS a</code></pre>
        </div>
        <div class="entry msg-DEBUG">
        [<b>DEBUG</b>] folding `a &lt; b &amp; c &gt; d`
        </div>
        <div class="key-values">
        <div><b class="blue">path</b>: &quot;&lt;a&amp;b&gt;.prql&quot;</div>
        </div>
        &lt;script&gt;alert(1)&lt;/script&gt;
        "#);
    }

    /// JSON object keys are user-controlled too: a backtick-quoted named
    /// argument becomes a key of `FuncCall::named_args`, so it renders both as
    /// an object-property label and — when it is the object's only key — as an
    /// AST-node header.
    #[test]
    fn escapes_json_object_keys() {
        let mut w = String::new();

        write_json_ast_node(
            &mut w,
            serde_json::json!({"<b>one</b>": 1, "<b>two</b>": 2}),
            false,
        )
        .unwrap();

        write_json_ast_node(
            &mut w,
            serde_json::json!({"<script>alert(1)</script>": {"Literal": "x"}}),
            false,
        )
        .unwrap();

        assert_snapshot!(w, @r#"
        <div class="json-object">
        <span>&lt;b&gt;one&lt;/b&gt;: </span><div class="json-value">1</div>
        <span>&lt;b&gt;two&lt;/b&gt;: </span><div class="json-value">2</div>
        </div>
        <details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>&lt;script&gt;alert(1)&lt;/script&gt;</h2></summary><content class="contents indent"><div class="json-object">
        <span>Literal: </span><div class="json-value">x</div>
        </div>
        </content></details>
        "#);
    }

    /// A named argument called `id` or `span` becomes a key of
    /// `FuncCall::named_args` whose value is an expression object. That object
    /// must render as plain properties, not as an AST node — treating it as
    /// one read the expression as the node's `id` and panicked.
    #[test]
    fn named_args_called_id_or_span() {
        let mut w = String::new();

        write_json_ast_node(
            &mut w,
            serde_json::json!({
                "id": {"Literal": {"Integer": 1}, "span": "1:56-57"},
                "span": {"Literal": {"Integer": 2}, "span": "1:58-59"},
            }),
            false,
        )
        .unwrap();

        // A lone `id:` named argument leaves a single key, which must not
        // trip the single-key heuristic either.
        let mut w_single = String::new();
        write_json_ast_node(
            &mut w_single,
            serde_json::json!({"id": {"Literal": {"Integer": 1}, "span": "1:56-57"}}),
            false,
        )
        .unwrap();
        assert_snapshot!(w_single, @r#"
        <div class="json-object">
        <span>id: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:56-57</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">1</div>
        </div>
        </content></details></div>
        </div>
        "#);

        assert_snapshot!(w, @r#"
        <div class="json-object">
        <span>id: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:56-57</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">1</div>
        </div>
        </content></details></div>
        <span>span: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:58-59</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">2</div>
        </div>
        </content></details></div>
        </div>
        "#);
    }

    /// A named argument called `ty` (or `return_ty`) carries an expression,
    /// not a type, so it renders like any other argument.
    #[test]
    fn named_args_called_ty() {
        let mut w = String::new();
        write_json_ast_node(
            &mut w,
            serde_json::json!({
                "ty": {"Literal": {"Integer": 5}, "span": "1:56-57"},
                "other": {"Literal": {"Integer": 6}, "span": "1:58-59"},
            }),
            false,
        )
        .unwrap();
        assert_snapshot!(w, @r#"
        <div class="json-object">
        <span>other: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:58-59</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">6</div>
        </div>
        </content></details></div>
        <span>ty: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:56-57</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">5</div>
        </div>
        </content></details></div>
        </div>
        "#);

        let mut w_single = String::new();
        write_json_ast_node(
            &mut w_single,
            serde_json::json!({"ty": {"Literal": {"Integer": 5}, "span": "1:56-57"}}),
            false,
        )
        .unwrap();
        assert_snapshot!(w_single, @r#"
        <div class="json-object">
        <span>ty: </span><div class="json-value"><details class=ast-node open tabindex=2><summary class=header><h2 class=clickable>Literal</h2><span class="span">1:56-57</span></summary><content class="contents indent"><div class="json-object">
        <span>Integer: </span><div class="json-value">5</div>
        </div>
        </content></details></div>
        </div>
        "#);
    }

    /// `write_decl` interpolates two pieces of query-derived text: the
    /// declaration name, which can be backtick-quoted and so near-arbitrary,
    /// and — for kinds without a dedicated branch — the `Display` of the kind,
    /// which prints idents (`DeclKind::Import`, `InstanceOf`) that are
    /// themselves names from the query.
    #[test]
    fn escapes_declaration_names() {
        let mut w = String::new();
        let span_map = HashMap::new();

        write_decl(
            &mut w,
            &decl::Decl::from(decl::DeclKind::Import(pl::Ident::from_name("a<b"))),
            &r#"q<u"o"#.to_string(),
            &span_map,
        )
        .unwrap();

        assert_snapshot!(w, @r#"<details class="ast-node"  open tabindex=2><summary class=header><h2 class="clickable blue">q&lt;u&quot;o</h2></summary><content class="contents indent"><div>Import `a&lt;b`</div></content></details>"#);
    }

    /// `std::io::Write::write` may consume only part of the slice it is given.
    /// `BufWriter` passes a slice at least as large as its buffer straight
    /// through to the inner writer, and fragments here reach that size — a
    /// whole escaped source file or the whole generated SQL arrives as one
    /// `write_str` — so a partial write would drop the rest of the page.
    #[test]
    fn a_short_write_does_not_truncate() {
        struct ShortWriter(Vec<u8>);

        impl std::io::Write for ShortWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                let taken = buf.len().min(4);
                self.0.extend_from_slice(&buf[..taken]);
                Ok(taken)
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut writer = IoWriter {
            inner: ShortWriter(Vec::new()),
            error: None,
        };

        writer.write_str("0123456789").unwrap();

        assert_eq!(String::from_utf8(writer.inner.0).unwrap(), "0123456789");
    }

    /// The `io::Error` has to survive the trip through [core::fmt::Error],
    /// which carries no cause of its own: the caller names the file it was
    /// writing, and this is what tells the user *why* that write failed.
    #[test]
    fn a_write_failure_keeps_its_cause() {
        struct FailingWriter;

        impl std::io::Write for FailingWriter {
            fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "No space left on device (os error 28)",
                ))
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut writer = IoWriter {
            inner: FailingWriter,
            error: None,
        };

        let err = writer.write_str("anything").unwrap_err();
        let err = writer.into_io_error(err);

        assert_eq!(err.kind(), std::io::ErrorKind::StorageFull);
        assert_snapshot!(err, @"No space left on device (os error 28)");
    }
}
