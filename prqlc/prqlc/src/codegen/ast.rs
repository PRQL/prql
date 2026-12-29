use std::borrow::Cow;
use std::sync::OnceLock;

use prqlc_parser::lexer;
use regex::Regex;

use super::{WriteOpt, WriteSource};
use crate::codegen::SeparatedExprs;
use crate::pr;

pub(crate) fn write_expr(expr: &pr::Expr) -> String {
    expr.write(WriteOpt::new_width(usize::MAX)).unwrap()
}

/// Writes an expr in a position the parser reads as a plain expression rather
/// than a function call: a parameter default or an annotation. A function call
/// or a `func` there needs parentheses, or its arguments are read as whatever
/// follows. An alias is written ahead of any parentheses on its expr, so an
/// aliased expr is parenthesized whole.
fn write_operand(expr: &pr::Expr, mut opt: WriteOpt) -> Option<String> {
    if expr.alias.is_some() {
        return expr.write_between("(", ")", opt);
    }
    opt.context_strength = opt.context_strength.max(FUNC_CALL_STRENGTH);
    expr.write(opt)
}

fn write_within<T: WriteSource>(
    node: &T,
    parent: &pr::ExprKind,
    mut opt: WriteOpt,
) -> Option<String> {
    let parent_strength = binding_strength(parent);
    opt.context_strength = opt.context_strength.max(parent_strength);

    node.write(opt)
}

impl WriteSource for pr::Expr {
    fn write(&self, mut opt: WriteOpt) -> Option<String> {
        let mut r = String::new();

        if let Some(alias) = &self.alias {
            r += opt.consume(&write_ident_part(alias))?;
            r += opt.consume(" = ")?;
            opt.unbound_expr = false;
        }

        if !needs_parenthesis(self, &opt) {
            r += &self.kind.write(opt.clone())?;
        } else {
            let value = self.kind.write_between("(", ")", opt.clone());

            if let Some(value) = value {
                r += &value;
            } else {
                r += &break_line_within_parenthesis(&self.kind, opt)?;
            }
        };
        Some(r)
    }
}

fn needs_parenthesis(this: &pr::Expr, opt: &WriteOpt) -> bool {
    if opt.unbound_expr && can_bind_left(&this.kind) {
        return true;
    }

    let binding_strength = binding_strength(&this.kind);
    if opt.context_strength > binding_strength {
        // parent has higher binding strength, which means it would "steal" operand of this expr
        // => parenthesis are needed
        return true;
    }

    if opt.context_strength < binding_strength {
        // parent has lower binding strength, so it won't "steal" operand of this expr
        // => no parenthesis needed
        return false;
    }

    // parent has equal binding strength, which means that now associativity of this expr counts
    // for example:
    //   this=(a + b), parent=(a + b) + c
    //   asoc of + is left
    //   this is the left operand of parent
    //   => assoc_matches=true => we don't need parenthesis

    //   this=(a + b), parent=c + (a + b)
    //   asoc of + is left
    //   this is the right operand of parent
    //   => assoc_matches=false => we need parenthesis
    let assoc_matches = match opt.binary_position {
        super::Position::Left => associativity(&this.kind) == super::Position::Left,
        super::Position::Right => associativity(&this.kind) == super::Position::Right,
        super::Position::Unspecified => false,
    };

    !assoc_matches
}

impl WriteSource for pr::ExprKind {
    fn write(&self, mut opt: WriteOpt) -> Option<String> {
        use pr::ExprKind::*;

        match &self {
            Ident(ident) => Some(write_ident(ident)),

            Pipeline(pipeline) => SeparatedExprs {
                inline: " | ",
                line_end: "",
                exprs: &pipeline.exprs,
            }
            .write_between("(", ")", opt),

            Tuple(fields) => SeparatedExprs {
                exprs: fields,
                inline: ", ",
                line_end: ",",
            }
            .write_between("{", "}", opt),

            Array(items) => SeparatedExprs {
                exprs: items,
                inline: ", ",
                line_end: ",",
            }
            .write_between("[", "]", opt),

            Range(range) => {
                let mut r = String::new();
                if let Some(start) = &range.start {
                    let start = write_within(start.as_ref(), self, opt.clone())?;
                    r += opt.consume(&start)?;
                }

                r += opt.consume("..")?;

                if let Some(end) = &range.end {
                    r += &write_within(end.as_ref(), self, opt)?;
                }
                Some(r)
            }
            Binary(pr::BinaryExpr { op, left, right }) => {
                let mut r = String::new();

                let mut opt_left = opt.clone();
                opt_left.binary_position = super::Position::Left;
                let left = write_within(left.as_ref(), self, opt_left)?;
                r += opt.consume(&left)?;

                r += opt.consume(" ")?;
                r += opt.consume(&op.to_string())?;
                r += opt.consume(" ")?;

                let mut opt_right = opt;
                opt_right.binary_position = super::Position::Right;
                r += &write_within(right.as_ref(), self, opt_right)?;
                Some(r)
            }
            Unary(pr::UnaryExpr { op, expr }) => {
                let mut r = String::new();

                r += opt.consume(&op.to_string())?;
                r += &write_within(expr.as_ref(), self, opt)?;
                Some(r)
            }
            FuncCall(func_call) => {
                let mut r = String::new();

                let name = write_within(func_call.name.as_ref(), self, opt.clone())?;
                r += opt.consume(&name)?;
                opt.unbound_expr = true;

                for (name, arg) in &func_call.named_args {
                    r += opt.consume(" ")?;

                    r += opt.consume(&write_ident_part(name))?;

                    r += opt.consume(":")?;

                    let arg = write_within(arg, self, opt.clone())?;
                    r += opt.consume(&arg)?;
                }
                for arg in &func_call.args {
                    r += opt.consume(" ")?;

                    let arg = write_within(arg, self, opt.clone())?;
                    r += opt.consume(&arg)?;
                }
                Some(r)
            }
            Func(c) => {
                let mut r = "func ".to_string();

                // The parser partitions parameters by whether they have a
                // default, so `params` never carries one and `named_params`
                // always does. A PL AST deserialized from JSON is under no such
                // constraint, so write whatever each parameter actually holds
                // rather than what its list implies: a parameter with no default
                // is a positional one, and one with a default is named.
                for param in c.params.iter().chain(&c.named_params) {
                    r += opt.consume(&write_ident_part(&param.name))?;
                    if let Some(ty) = &param.ty {
                        r += opt.consume(" ")?;
                        let ty = ty.write_between("<", ">", opt.clone())?;
                        r += opt.consume(&ty)?;
                    }
                    if let Some(default_value) = &param.default_value {
                        r += opt.consume(":")?;
                        r += opt.consume(&write_operand(default_value, opt.clone())?)?;
                    }
                    r += opt.consume(" ")?;
                }
                r += opt.consume("-> ")?;

                if let Some(ty) = &c.return_ty {
                    let ty = ty.write_between("<", ">", opt.clone())?;
                    r += opt.consume(&ty)?;
                    r += opt.consume(" ")?;
                }

                // try a single line
                if let Some(body) = c.body.write(opt.clone()) {
                    r += &body;
                } else {
                    r += &break_line_within_parenthesis(c.body.as_ref(), opt)?;
                }

                Some(r)
            }
            SString(parts) => display_interpolation("s", parts, opt),
            FString(parts) => display_interpolation("f", parts, opt),
            Literal(literal) => opt.consume(literal.to_string()),
            Case(cases) => {
                let mut r = String::new();
                r += "case ";
                r += &SeparatedExprs {
                    exprs: cases,
                    inline: ", ",
                    line_end: ",",
                }
                .write_between("[", "]", opt)?;
                Some(r)
            }
            Param(id) => Some(format!("${id}")),
            Internal(operator_name) => Some(format!("internal {operator_name}")),
        }
    }
}

fn break_line_within_parenthesis<T: WriteSource>(expr: &T, mut opt: WriteOpt) -> Option<String> {
    let mut r = "(\n".to_string();
    opt.indent += 1;
    r += &opt.write_indent();
    opt.reset_line()?;
    r += &expr.write(opt.clone())?;
    r += "\n";
    opt.indent -= 1;
    r += &opt.write_indent();
    r += ")";
    Some(r)
}

const FUNC_CALL_STRENGTH: u8 = 10;

fn binding_strength(expr: &pr::ExprKind) -> u8 {
    match expr {
        // For example, if it's an Ident, it's basically infinite — a simple
        // ident never needs parentheses around it.
        pr::ExprKind::Ident(_) => 100,

        // Stronger than a range, since `-1..2` is `(-1)..2`
        // Stronger than binary op, since `-x == y` is `(-x) == y`
        // Stronger than a func call, since `exists !y` is `exists (!y)`
        pr::ExprKind::Unary(..) => 20,

        pr::ExprKind::Range(_) => 19,

        pr::ExprKind::Binary(pr::BinaryExpr { op, .. }) => match op {
            pr::BinOp::Pow => 19,
            pr::BinOp::Mul | pr::BinOp::DivInt | pr::BinOp::DivFloat | pr::BinOp::Mod => 18,
            pr::BinOp::Add | pr::BinOp::Sub => 17,
            pr::BinOp::Eq
            | pr::BinOp::Ne
            | pr::BinOp::Gt
            | pr::BinOp::Lt
            | pr::BinOp::Gte
            | pr::BinOp::Lte
            | pr::BinOp::RegexSearch => 16,
            pr::BinOp::Coalesce => 15,
            pr::BinOp::And => 14,
            pr::BinOp::Or => 13,
        },

        // Weaker than a child assign, since `select x = 1`
        // Weaker than a binary operator, since `filter x == 1`
        pr::ExprKind::FuncCall(_) => FUNC_CALL_STRENGTH,
        pr::ExprKind::Func(_) => 7,

        // other nodes should not contain any inner exprs
        _ => 100,
    }
}

fn associativity(expr: &pr::ExprKind) -> super::Position {
    match expr {
        pr::ExprKind::Binary(pr::BinaryExpr { op, .. }) => match op {
            pr::BinOp::Pow => super::Position::Right,
            pr::BinOp::Eq
            | pr::BinOp::Ne
            | pr::BinOp::Gt
            | pr::BinOp::Lt
            | pr::BinOp::Gte
            | pr::BinOp::Lte
            | pr::BinOp::RegexSearch => super::Position::Unspecified,
            _ => super::Position::Left,
        },

        _ => super::Position::Unspecified,
    }
}

/// True if this expression could be mistakenly bound with an expression on the left.
fn can_bind_left(expr: &pr::ExprKind) -> bool {
    matches!(
        expr,
        pr::ExprKind::Unary(pr::UnaryExpr {
            op: pr::UnOp::EqSelf | pr::UnOp::Add | pr::UnOp::Neg,
            ..
        })
    )
}

impl WriteSource for pr::Ident {
    fn write(&self, mut opt: WriteOpt) -> Option<String> {
        let width = self.path.iter().map(|p| p.len() + 1).sum::<usize>() + self.name.len();
        opt.consume_width(width)?;

        Some(write_ident(self))
    }
}

/// Write a dotted identifier, quoting each part that needs it.
///
/// `pr::Ident`'s `Display` impl looks similar but has its own copy of the
/// "needs backticks" rule which doesn't know about reserved words, so codegen
/// must not reach for `to_string()` here.
fn write_ident(ident: &pr::Ident) -> String {
    let mut r = String::new();
    for part in &ident.path {
        r += &write_ident_part(part);
        r += ".";
    }
    // The parser reads a final `*` and `` `*` `` as the same wildcard, so it
    // stays bare here; anywhere else `write_ident_part` quotes it.
    if ident.name == "*" {
        r += "*";
    } else {
        r += &write_ident_part(&ident.name);
    }
    r
}

fn valid_prql_ident() -> &'static Regex {
    static VALID_PRQL_IDENT: OnceLock<Regex> = OnceLock::new();
    VALID_PRQL_IDENT.get_or_init(|| {
        // Mirrors `ident_part()` in the lexer, minus its acceptance of
        // non-ASCII alphabetics — quoting one of those is merely noisy, while
        // leaving a name bare that the lexer won't accept breaks the output.
        //
        // Pomsky expression (regex is to Pomsky what SQL is to PRQL):
        // ^ [ascii_alpha '_'] [ascii_alpha ascii_digit '_']* $
        Regex::new(r"^[a-zA-Z_][a-zA-Z0-9_]*$").unwrap()
    })
}

pub fn write_ident_part(s: &str) -> Cow<'_, str> {
    let reserved = lexer::KEYWORDS.contains(&s) || lexer::RESERVED_LITERALS.contains(&s);
    if valid_prql_ident().is_match(s) && !reserved {
        s.into()
    } else {
        format!("`{s}`").into()
    }
}

impl WriteSource for Vec<pr::Stmt> {
    fn write(&self, mut opt: WriteOpt) -> Option<String> {
        opt.reset_line()?;

        let mut r = String::new();
        for stmt in self {
            if !r.is_empty() {
                r += "\n";
            }

            r += &opt.write_indent();
            r += &stmt.write_or_expand(opt.clone());
        }
        Some(r)
    }
}

impl WriteSource for pr::Stmt {
    fn write(&self, mut opt: WriteOpt) -> Option<String> {
        let mut r = String::new();

        for annotation in &self.annotations {
            r += "@";
            r += &write_operand(&annotation.expr, opt.clone())?;
            r += "\n";
            r += &opt.write_indent();
            opt.reset_line()?;
        }

        match &self.kind {
            pr::StmtKind::QueryDef(query) => {
                r += "prql";
                if let Some(version) = &query.version {
                    r += &format!(r#" version:"{version}""#);
                }
                for (key, value) in &query.other {
                    r += &format!(" {key}:{value}");
                }
                r += "\n";
            }
            pr::StmtKind::VarDef(var_def) => match var_def.kind {
                _ if var_def.value.is_none() || var_def.ty.is_some() => {
                    let typo = if let Some(ty) = &var_def.ty {
                        format!("<{}> ", ty.write(opt.clone())?)
                    } else {
                        "".to_string()
                    };

                    r +=
                        opt.consume(&format!("let {} {}", write_ident_part(&var_def.name), typo))?;

                    if let Some(val) = &var_def.value {
                        r += opt.consume("= ")?;
                        r += &val.write(opt)?;
                    }
                    r += "\n";
                }

                pr::VarDefKind::Let => {
                    r += opt.consume(&format!("let {} = ", write_ident_part(&var_def.name)))?;

                    r += &var_def.value.as_ref().unwrap().write(opt)?;
                    r += "\n";
                }
                pr::VarDefKind::Into | pr::VarDefKind::Main => {
                    let val = var_def.value.as_ref().unwrap();
                    match &val.kind {
                        pr::ExprKind::Pipeline(pipeline) => {
                            for expr in &pipeline.exprs {
                                r += &expr.write(opt.clone())?;
                                r += "\n";
                            }
                        }
                        _ => {
                            r += &val.write(opt)?;
                            r += "\n";
                        }
                    }

                    if var_def.kind == pr::VarDefKind::Into {
                        r += &format!("into {}", write_ident_part(&var_def.name));
                        r += "\n";
                    }
                }
            },
            pr::StmtKind::TypeDef(pr::TypeDef {
                name,
                value:
                    pr::Ty {
                        kind: pr::TyKind::Enum(enum_tuple),
                        ..
                    },
            }) => {
                r += opt.consume(&format!("enum {} ", write_ident_part(name)))?;
                r += &enum_tuple.write(opt)?;
                r += "\n";
            }
            pr::StmtKind::TypeDef(type_def) => {
                r += opt.consume(&format!("type {}", write_ident_part(&type_def.name)))?;
                r += opt.consume(" = ")?;
                r += &type_def.value.kind.write(opt)?;
                r += "\n";
            }
            pr::StmtKind::ModuleDef(module_def) => {
                r += &format!("module {} {{\n", write_ident_part(&module_def.name));
                opt.indent += 1;

                r += &module_def.stmts.write(opt.clone())?;

                opt.indent -= 1;
                r += &opt.write_indent();
                r += "}\n";
            }
            pr::StmtKind::ImportDef(import_def) => {
                r += "import ";
                if let Some(alias) = &import_def.alias {
                    r += &write_ident_part(alias);
                    r += " = ";
                }
                r += &import_def.name.write(opt)?;
                r += "\n";
            }
        }
        Some(r)
    }
}

fn display_interpolation(
    prefix: &str,
    parts: &[pr::InterpolateItem],
    opt: WriteOpt,
) -> Option<String> {
    let mut r = String::new();
    r += prefix;
    r += "\"";
    for part in parts {
        match &part {
            // We use double braces to escape braces and backslash-quote to escape quotes
            pr::InterpolateItem::String(s) => {
                r += s
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('{', "{{")
                    .replace('}', "}}")
                    .as_str()
            }
            // The `:format` suffix carries meaning — in `std.sql.prql` it's the
            // required binding strength of the interpolated expression — so it
            // has to be written back out. The parser reads it as "everything up
            // to the closing brace", so braces don't need escaping, but the
            // string escapes the lexer removed do.
            pr::InterpolateItem::Expr { expr, format } => {
                r += "{";
                r += &expr.write(opt.clone())?;
                if let Some(format) = format {
                    r += ":";
                    r += &format.replace('\\', "\\\\").replace('"', "\\\"");
                }
                r += "}"
            }
        }
    }
    r += "\"";
    Some(r)
}

impl WriteSource for pr::SwitchCase {
    fn write(&self, opt: WriteOpt) -> Option<String> {
        let mut r = String::new();
        r += &self.condition.write(opt.clone())?;
        r += " => ";
        r += &self.value.write(opt)?;
        Some(r)
    }
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;

    use super::*;

    #[track_caller]
    fn assert_is_formatted(input: &str) {
        let formatted = format_single_stmt(input);
        similar_asserts::assert_eq!(input.trim(), formatted.trim());
    }

    fn format_single_stmt(query: &str) -> String {
        use itertools::Itertools;
        let stmt = crate::prql_to_pl(query)
            .unwrap()
            .stmts
            .into_iter()
            .exactly_one()
            .unwrap();
        stmt.write(WriteOpt::default()).unwrap()
    }

    #[test]
    fn test_pipeline() {
        let short = pr::Expr::new(pr::ExprKind::Ident(pr::Ident::from_name(
            "short".to_string(),
        )));
        let long = pr::Expr::new(pr::ExprKind::Ident(pr::Ident::from_name(
            "some_really_long_and_really_long_name".to_string(),
        )));

        let mut opt = WriteOpt {
            indent: 1,
            ..Default::default()
        };

        // short pipelines should be inlined
        let pipeline = pr::Expr::new(pr::ExprKind::Pipeline(pr::Pipeline {
            exprs: vec![short.clone(), short.clone(), short.clone()],
        }));
        assert_snapshot!(pipeline.write(opt.clone()).unwrap(), @"(short | short | short)");

        // long pipelines should be indented
        let pipeline = pr::Expr::new(pr::ExprKind::Pipeline(pr::Pipeline {
            exprs: vec![short.clone(), long.clone(), long, short.clone()],
        }));
        // colons are a workaround to avoid trimming
        assert_snapshot!(pipeline.write(opt.clone()).unwrap(), @"
        (
            short
            some_really_long_and_really_long_name
            some_really_long_and_really_long_name
            short
          )
        ");

        // sometimes, there is just not enough space
        opt.rem_width = 4;
        opt.indent = 100;
        let pipeline = pr::Expr::new(pr::ExprKind::Pipeline(pr::Pipeline { exprs: vec![short] }));
        assert!(pipeline.write(opt).is_none());
    }

    #[test]
    fn test_escaped_string() {
        assert_is_formatted(r#"filter name ~= "\\(I Can't Help\\) Falling""#);
    }

    #[test]
    fn test_non_ascii_string() {
        // Non-ASCII text stays as written; control and invisible characters
        // are still escaped
        assert_is_formatted(r#"derive x = "日本 🎉 café""#);
        assert_snapshot!(format_single_stmt("derive x = \"a\\tb\\u{7}c\""), @r#"derive x = "a\tb\u{7}c""#);
        assert_is_formatted(r#"derive x = "a\u{200b}b\u{202e}c""#);
    }

    #[test]
    fn test_double_braces() {
        assert_is_formatted(
            r#"let has_valid_title = s"regexp_contains(title, '([a-z0-9]*-){{2,}}')""#,
        );
    }

    #[test]
    fn test_sstring_escaped_quotes() {
        // Test that escaped quotes in s-strings round-trip correctly (issue #5496)
        assert_is_formatted(r#"from s"SELECT \"col1 foo\"""#);
    }

    #[test]
    fn test_float() {
        // A float written with a whole value must keep its decimal point, or it
        // reads back as an integer and `1.0 / 2` turns into integer division.
        assert_is_formatted(r#"let a = 1.0 / 2"#);
        assert_is_formatted(r#"let a = 2.5"#);
        assert_snapshot!(format_single_stmt("let a = 1e5"), @"let a = 100000.0");
    }

    #[test]
    fn test_unary() {
        assert_is_formatted(r#"sort {-duration}"#);

        assert_is_formatted(r#"select a = -b"#);
        assert_is_formatted(r#"join `project-bar.dataset.table` (==col_bax)"#);
    }

    #[test]
    fn test_binary() {
        assert_is_formatted(r#"let a = 5 * (4 + 3) ?? 5 / 2 // 2 == 1 and true"#);

        assert_is_formatted(r#"let a = 5 / 2 / 2"#);
        assert_is_formatted(r#"let a = 5 / (2 / 2)"#);

        assert_is_formatted(r#"let a = (5 ** 2) ** 2"#);
        assert_is_formatted(r#"let a = 5 ** 2 ** 2"#);
    }

    #[test]
    fn test_func() {
        assert_is_formatted(r#"let a = func x y:false -> x and y"#);
    }

    /// A type annotation on a parameter with a default used to be dropped, so
    /// `fmt` silently removed the constraint: `f x:"str"` against
    /// `func x <int>:5` is a type error before formatting and compiles clean
    /// after it.
    #[test]
    fn test_typed_func_params() {
        assert_is_formatted(r#"let a = func x <int> -> x"#);
        assert_is_formatted(r#"let a = func x <int>:5 -> x"#);
        assert_is_formatted(r#"let a = func x <int>:5 y <text>:"d" -> x"#);
        assert_is_formatted(r#"let a = func x <int> y <text>:"d" -> x"#);
    }

    /// The parser reads a parameter default as a plain expression, so a
    /// function call or a `func` there needs parentheses: without them
    /// `y:(math.abs 1)` came out as `y:math.abs 1`, which doesn't parse.
    #[test]
    fn test_func_param_default_needing_parentheses() {
        assert_is_formatted(r#"let f = func x y:(math.abs 1) -> x + y"#);
        assert_is_formatted(r#"let f = func x y:(func z -> z) -> x"#);
        assert_is_formatted(r#"let f = func x y:1 + 2 -> x + y"#);
    }

    /// An alias is written before the parenthesization of its expr, so an
    /// aliased default came out bare as `y:a = 1`, which doesn't parse.
    #[test]
    fn test_func_param_default_with_alias() {
        assert_is_formatted(r#"let f = func x y:(a = 1) -> x + y"#);
        assert_is_formatted(r#"let f = func x y:(a = math.abs 1) -> x + y"#);
    }

    /// Tuple-type fields are written in the syntax the parser reads: unpacking
    /// as `..text` (not `text..`) and an untyped field as `*` (not `?`).
    #[test]
    fn test_tuple_type_fields() {
        assert_is_formatted(r#"type t = {a = int, ..text}"#);
        assert_is_formatted(r#"type t = {a = int, ..}"#);
        assert_is_formatted(r#"type t = {a = *, *}"#);
        assert_is_formatted(r#"let f = func x <{b = *, ..}> -> x"#);
    }

    /// The parser partitions parameters by whether they have a default, so
    /// `params` never carries one and `named_params` always does. A PL AST
    /// deserialized from JSON — which `pl_to_prql` also accepts — is under no
    /// such constraint, so a parameter is written as what it holds rather than
    /// as what its list implies. Writing a `named_params` entry without a
    /// default used to panic, and a `params` entry's default was dropped.
    #[test]
    fn test_func_params_mismatching_their_list() {
        /// `x <int>`, with the default supplied by the caller.
        fn param(default_value: Option<pr::Expr>) -> pr::FuncParam {
            pr::FuncParam {
                name: "x".to_string(),
                ty: Some(pr::Ty::new(pr::TyKind::Ident(pr::Ident::from_name("int")))),
                default_value: default_value.map(Box::new),
            }
        }

        fn write_func(params: Vec<pr::FuncParam>, named_params: Vec<pr::FuncParam>) -> String {
            let func = pr::Expr::new(pr::ExprKind::Func(
                pr::Func {
                    return_ty: None,
                    body: Box::new(pr::Expr::new(pr::ExprKind::Ident(pr::Ident::from_name(
                        "x".to_string(),
                    )))),
                    params,
                    named_params,
                }
                .into(),
            ));
            func.write(WriteOpt::default()).unwrap()
        }

        let five = || pr::Expr::new(pr::ExprKind::Literal(pr::Literal::Integer(5)));

        // A `named_params` entry with no default is a positional parameter.
        assert_snapshot!(write_func(vec![], vec![param(None)]), @"func x <int> -> x");

        // A `params` entry with a default keeps it.
        assert_snapshot!(
            write_func(vec![param(Some(five()))], vec![]),
            @"func x <int>:5 -> x"
        );
    }

    #[test]
    fn test_simple() {
        assert_is_formatted(
            r#"
aggregate average_country_salary = (
  average salary
)"#,
        );
    }

    #[test]
    fn test_alias() {
        assert_is_formatted(
            r#"
from artists
select {`customer name` = foo, x = bar.baz}"#,
        );
    }

    #[test]
    fn test_assign() {
        assert_is_formatted(
            r#"
group {title, country} (aggregate {
  average salary,
  average gross_salary,
  sum salary,
  sum gross_salary,
  average gross_cost,
  sum_gross_cost = sum gross_cost,
  ct = count salary,
})"#,
        );
    }
    #[test]
    fn test_range() {
        assert_is_formatted(
            r#"
let negative = -100..0
"#,
        );

        assert_is_formatted(
            r#"
let negative = -(100..0)
"#,
        );

        assert_is_formatted(
            r#"
let negative = -100..
"#,
        );

        assert_is_formatted(
            r#"
let negative = ..-100
"#,
        );
    }

    #[test]
    fn test_annotation() {
        assert_is_formatted(
            r#"
@deprecated
module hello {
}
"#,
        );
    }

    /// An annotation holding a function call keeps its parentheses; written
    /// bare, `@binding_strength 1` reads the `1` as a separate statement.
    #[test]
    fn test_annotation_with_func_call() {
        assert_is_formatted(
            r#"
@(binding_strength 1)
let f = func x -> x
"#,
        );
    }

    #[test]
    fn test_var_def() {
        assert_is_formatted(
            r#"
let a
"#,
        );

        assert_is_formatted(
            r#"
let a <int>
"#,
        );

        assert_is_formatted(
            r#"
let a = 5
"#,
        );

        assert_is_formatted(
            r#"
5
into a
"#,
        );
    }

    /// Declaration names that aren't valid bare idents must keep their
    /// backticks, otherwise `fmt` emits source that no longer parses.
    #[test]
    fn test_quoted_declaration_names() {
        assert_is_formatted(
            r#"
let `my var` = 5
"#,
        );

        assert_is_formatted(
            r#"
let `my var` <int>
"#,
        );

        assert_is_formatted(
            r#"
5
into `my var`
"#,
        );

        assert_is_formatted(
            r#"
type `my type` = int
"#,
        );

        assert_is_formatted(
            r#"
type t = {`my field` = int}
"#,
        );

        assert_is_formatted(
            r#"
enum `my enum` {Paid = 0}
"#,
        );

        assert_is_formatted(
            r#"
module `my mod` {
  let a = 5
}
"#,
        );

        // A declaration named after a keyword also needs quoting
        assert_is_formatted(
            r#"
let `case` = 5
"#,
        );
    }

    /// Every reserved word needs quoting, not just the ones we thought to list
    /// by hand — `import` and `enum` were missing from the codegen's own copy
    /// of the list, so `let `import` = 5` formatted to unparsable source.
    ///
    /// `true` / `false` / `null` lex as literals rather than keywords, and were
    /// missing for the same reason. In declaration position they fail loudly
    /// like `import`; in expression position they're worse, since the output
    /// still parses — as a literal instead of the column that was written.
    #[test]
    fn test_every_reserved_word_is_quoted() {
        for word in lexer::KEYWORDS
            .iter()
            .chain(lexer::RESERVED_LITERALS.iter())
        {
            assert_is_formatted(&format!("let `{word}` = 5"));
            assert_is_formatted(&format!("from t\nselect {{`{word}`}}"));
        }
    }

    /// `$` is not an ident character in PRQL — the lexer reads it as the start
    /// of a `$param` token — so a name containing one has to keep its
    /// backticks. `valid_prql_ident` accepted `$` because it was copied from
    /// the SQL-side `utils::valid_ident`, where Postgres does allow it.
    #[test]
    fn test_quoted_dollar_in_name() {
        assert_is_formatted("from t\nselect {`a$b`}");
        assert_is_formatted("from t\nselect {x = t.`$foo`}");
        assert_is_formatted("let `$foo` = 5");
    }

    /// A name `*` keeps its backticks where it's declared or used as an alias:
    /// `let * = 5` and `derive {* = 1}` don't parse. A final `*` in a
    /// reference stays bare, since the parser reads `` t.`*` `` as `t.*`.
    #[test]
    fn test_quoted_star_name() {
        assert_is_formatted("let `*` = 5");
        assert_is_formatted("from t\nderive {`*` = 1}");
        assert_is_formatted("from t\nselect {t.*}");
    }

    /// Widths used to be `u16`, so a statement longer than about 44k chars
    /// overflowed while `write_or_expand` widened the line to fit it, and
    /// `prqlc fmt` panicked.
    #[test]
    fn test_very_long_literal() {
        let query = format!("let a = \"{}\"\n", "x".repeat(50_000));
        let pl = crate::prql_to_pl(&query).unwrap();
        assert_eq!(crate::pl_to_prql(&pl).unwrap(), query);
    }

    /// Named arguments need their backticks too. Unlike the declaration names
    /// above, dropping them produces output that still parses — as a different
    /// call, since the unquoted name splits into a positional argument.
    #[test]
    fn test_quoted_named_arg() {
        assert_is_formatted(
            r#"
from t
derive x = (foo `my arg`:5)
"#,
        );
    }

    #[test]
    fn test_query_def() {
        assert_is_formatted(
            r#"
prql version:"^0.9" target:sql.sqlite
"#,
        );
    }

    /// The `:format` suffix on an interpolation used to be dropped on the floor.
    /// In `std.sql.prql` that suffix is the operand's required binding strength,
    /// so formatting the file rewrote `s"MIN({column:0})"` to `s"MIN({column})"`
    /// and silently changed how the operator parenthesizes its argument.
    #[test]
    fn test_interpolation_format_is_preserved() {
        assert_is_formatted(r#"let my_min = func column -> s"MIN({column:0})""#);
        assert_is_formatted(
            r#"let log = func base column -> s"LOG10({column:0}) / LOG10({base:0})""#,
        );
        assert_is_formatted(
            r#"
from t
derive x = f"{a:>10}-{b}"
"#,
        );
        // The lexer strips string escapes before the interpolation is parsed, so
        // a quote or a backslash in the format has to be escaped on the way out —
        // otherwise the quote terminates the string and the output doesn't parse.
        assert_is_formatted(r#"let x = f"{a:\"q\"}""#);
        assert_is_formatted(r#"let y = f"{a:\\}""#);
        // Braces are the exception: the parser reads the format up to the closing
        // brace without unescaping, so `{` round-trips as itself.
        assert_is_formatted(r#"let z = f"{a:{}""#);
    }
}
