use prqlc::pr::{Expr, ExprKind, Stmt, StmtKind, VarDefKind};
use prqlc::utils::escape_html;

/// Whether a statement is a `let` function definition that gets its own
/// documentation section. The Functions index and the detail sections must
/// agree on this predicate; otherwise the index links to anchors that the
/// detail loop never emits (dangling links for `main` pipelines etc.).
/// A `let` bound to anything other than a function, such as `let a = 5`, is
/// not a function and isn't listed.
fn is_documented_function(stmt: &Stmt) -> bool {
    matches!(
        &stmt.kind,
        StmtKind::VarDef(var_def)
            if var_def.kind == VarDefKind::Let
                && matches!(var_def.value.as_deref(), Some(Expr { kind: ExprKind::Func(_), .. }))
    )
}

/// The anchor a Markdown renderer gives a heading, following GitHub's rules:
/// lowercase, spaces become `-`, and punctuation other than `-` and `_` is
/// dropped. So `### my f` is linked as `#my-f`.
fn markdown_anchor(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Wrap text in a Markdown inline-code span. The delimiter is one backtick
/// longer than the longest backtick run in the text, so quoted identifiers
/// such as `` {`my col` = int} `` don't close the span early.
fn markdown_code(text: &str) -> String {
    let longest_run = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest_run + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// Generate HTML documentation.
pub fn generate_html_docs(stmts: Vec<Stmt>) -> String {
    let html = format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <meta name="keywords" content="prql">
    <meta name="generator" content="prqlc {}">
    <link href="https://cdn.jsdelivr.net/npm/bootstrap@5.3.2/dist/css/bootstrap.min.css" rel="stylesheet" integrity="sha384-T3c6CoIi6uLrA9TneNEoa7RxnatzjcDSCmG1MXxSR1GAsXEV/Dwwykc2MPK8M2HN" crossorigin="anonymous">
    <title>PRQL Docs</title>
  </head>
  <body>
    <header class="bg-body-tertiary">
      <div class="container">
        <h1>Documentation</h1>
      </div>
    </header>
    <main class="container">
      {{{{ content }}}}
    </main>
    <footer class="container border-top">
      <small class="text-body-secondary">Generated with <a href="https://prql-lang.org/" rel="external" target="_blank">prqlc</a> {}.</small>
    </footer>
  </body>
</html>
"#,
        prqlc::compiler_version(),
        prqlc::compiler_version()
    );

    let mut docs = String::new();

    docs.push_str("<h2>Functions</h2>\n");
    docs.push_str("<ul>\n");
    for stmt in stmts.iter().filter(|stmt| is_documented_function(stmt)) {
        let var_def = stmt.kind.as_var_def().unwrap();
        let name = escape_html(&var_def.name);
        docs.push_str(&format!("  <li><a href=\"#fn-{name}\">{name}</a></li>\n"));
    }
    docs.push_str("</ul>\n\n");
    if !stmts.iter().any(is_documented_function) {
        docs.push_str("<p>None.</p>\n\n");
    }

    if stmts
        .clone()
        .into_iter()
        .filter(|stmt| matches!(stmt.kind, StmtKind::TypeDef(_)))
        .count()
        > 0
    {
        docs.push_str("<h2>Types</h2>\n");
        docs.push_str("<ul>\n");
        for stmt in stmts
            .clone()
            .into_iter()
            .filter(|stmt| matches!(stmt.kind, StmtKind::TypeDef(_)))
        {
            let type_def = stmt.kind.as_type_def().unwrap();
            docs.push_str(&format!(
                "  <li><code>{}</code> – <code>{}</code></li>\n",
                escape_html(&type_def.name),
                escape_html(&prqlc::internal::ty_to_prql(&type_def.value))
            ));
        }
        docs.push_str("</ul>\n");
    }

    if stmts
        .clone()
        .into_iter()
        .filter(|stmt| matches!(stmt.kind, StmtKind::ModuleDef(_)))
        .count()
        > 0
    {
        docs.push_str("<h2>Modules</h2>\n");
        docs.push_str("<ul>\n");
        for stmt in stmts
            .clone()
            .into_iter()
            .filter(|stmt| matches!(stmt.kind, StmtKind::ModuleDef(_)))
        {
            let module_def = stmt.kind.as_module_def().unwrap();
            docs.push_str(&format!("  <li>{}</li>\n", escape_html(&module_def.name)));
        }
        docs.push_str("</ul>\n");
    }

    for stmt in stmts.iter().filter(|stmt| is_documented_function(stmt)) {
        let var_def = stmt.kind.as_var_def().unwrap();

        docs.push_str("<section>\n");
        let name = escape_html(&var_def.name);
        docs.push_str(&format!("  <h3 id=\"fn-{name}\">{name}</h3>\n"));

        docs.push_str("<div class=\"ms-3\">\n");

        if let Some(doc_comment) = &stmt.doc_comment {
            docs.push_str(&format!("  <p>{}</p>\n", escape_html(doc_comment)));
        }

        if let Some(expr) = &var_def.value {
            if let ExprKind::Func(func) = &expr.kind {
                if !func.params.is_empty() {
                    docs.push_str("  <h4 class=\"h6\">Parameters</h4>\n");
                    docs.push_str("  <ul>\n");
                    for param in &func.params {
                        docs.push_str(&format!(
                            "    <li><var>{}</var></li>\n",
                            escape_html(&param.name)
                        ));
                    }
                    docs.push_str("  </ul>\n");
                }

                if !func.named_params.is_empty() {
                    docs.push_str("  <h4 class=\"h6\">Named parameters</h4>\n");
                    docs.push_str("  <ul>\n");
                    for param in &func.named_params {
                        docs.push_str(&format!(
                            "    <li><var>{}</var></li>\n",
                            escape_html(&param.name)
                        ));
                    }
                    docs.push_str("  </ul>\n");
                }

                if let Some(return_ty) = &func.return_ty {
                    docs.push_str("  <h4 class=\"h6\">Returns</h4>\n");
                    docs.push_str(&format!(
                        "  <p><code>{}</code></p>\n",
                        escape_html(&prqlc::internal::ty_to_prql(return_ty))
                    ));
                }
            }
        }

        docs.push_str("</div>\n");
        docs.push_str("</section>\n");
    }

    html.replacen("{{ content }}", &docs, 1)
}

/// Generate Markdown documentation.
pub fn generate_markdown_docs(stmts: Vec<Stmt>) -> String {
    let markdown = format!(
        r#"# Documentation

{{{{ content }}}}

Generated with [prqlc](https://prql-lang.org/) {}.
"#,
        prqlc::compiler_version()
    );

    let mut docs = String::new();

    docs.push_str("## Functions\n");
    for stmt in stmts.iter().filter(|stmt| is_documented_function(stmt)) {
        let var_def = stmt.kind.as_var_def().unwrap();
        docs.push_str(&format!(
            "* [{}](#{})\n",
            var_def.name,
            markdown_anchor(&var_def.name)
        ));
    }
    docs.push('\n');

    if !stmts.iter().any(is_documented_function) {
        docs.push_str("None.\n\n");
    }

    if stmts
        .clone()
        .into_iter()
        .filter(|stmt| matches!(stmt.kind, StmtKind::TypeDef(_)))
        .count()
        > 0
    {
        docs.push_str("## Types\n");
        for stmt in stmts
            .clone()
            .into_iter()
            .filter(|stmt| matches!(stmt.kind, StmtKind::TypeDef(_)))
        {
            let type_def = stmt.kind.as_type_def().unwrap();
            docs.push_str(&format!(
                "* `{}` – {}\n",
                type_def.name,
                markdown_code(&prqlc::internal::ty_to_prql(&type_def.value))
            ));
        }
        docs.push('\n');
    }

    if stmts
        .clone()
        .into_iter()
        .filter(|stmt| matches!(stmt.kind, StmtKind::ModuleDef(_)))
        .count()
        > 0
    {
        docs.push_str("## Modules\n");
        for stmt in stmts
            .clone()
            .into_iter()
            .filter(|stmt| matches!(stmt.kind, StmtKind::ModuleDef(_)))
        {
            let module_def = stmt.kind.as_module_def().unwrap();
            docs.push_str(&format!("* {}\n", module_def.name));
        }
        docs.push('\n');
    }

    for stmt in stmts.iter().filter(|stmt| is_documented_function(stmt)) {
        let var_def = stmt.kind.as_var_def().unwrap();

        docs.push_str(&format!("### {}\n", var_def.name));

        if let Some(doc_comment) = &stmt.doc_comment {
            docs.push_str(&format!("{}\n", doc_comment.trim_start()));
        }
        docs.push('\n');

        if let Some(expr) = &var_def.value {
            if let ExprKind::Func(func) = &expr.kind {
                if !func.params.is_empty() {
                    docs.push_str("#### Parameters\n");
                    for param in &func.params {
                        docs.push_str(&format!("* *{}*\n", param.name));
                    }
                    docs.push('\n');
                }

                if !func.named_params.is_empty() {
                    docs.push_str("#### Named parameters\n");
                    for param in &func.named_params {
                        docs.push_str(&format!("* *{}*\n", param.name));
                    }
                    docs.push('\n');
                }

                if let Some(return_ty) = &func.return_ty {
                    docs.push_str("#### Returns\n");
                    docs.push_str(&format!(
                        "{}\n",
                        markdown_code(&prqlc::internal::ty_to_prql(return_ty))
                    ));
                }
                docs.push('\n');
            }
        }
    }

    markdown.replacen("{{ content }}", &docs, 1)
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;

    use super::markdown_code;

    #[test]
    fn markdown_code_fences_around_backticks() {
        assert_snapshot!(markdown_code("{a = int}"), @"`{a = int}`");
        assert_snapshot!(markdown_code("{`my col` = int}"), @"``{`my col` = int}``");
        assert_snapshot!(markdown_code("`my t`"), @"`` `my t` ``");
    }
}
