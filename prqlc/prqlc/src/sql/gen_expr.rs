//! Contains functions that compile [crate::pr::pl] nodes into [sqlparser] nodes.

use std::cmp::Ordering;

use itertools::Itertools;
use prqlc_parser::generic::{InterpolateItem, Range};
use regex::Regex;
use sqlparser::ast::{
    self as sql_ast, BinaryOperator, DateTimeField, Fetch, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentList, ObjectName, OrderByExpr, OrderBySort, SelectItem, UnaryOperator, Value,
    WindowFrameBound, WindowSpec,
};

use super::gen_projection::try_into_exprs;
use super::{keywords, Context};
use crate::ir::generic::{ColumnSort, SortDirection, WindowFrame, WindowKind};
use crate::ir::pl::{self, Ident, Literal};
use crate::ir::rq;
use crate::sql::dialect::{IdentQuotingStyle, IntervalQuotingStyle};
use crate::sql::pq::context::ColumnDecl;
use crate::utils::{valid_ident, OrMap};
use crate::{Error, Result, Span, WithErrorInfo};

pub(super) fn translate_expr(expr: rq::Expr, ctx: &mut Context) -> Result<ExprOrSource> {
    Ok(match expr.kind {
        rq::ExprKind::ColumnRef(cid) => translate_cid(cid, ctx)?,

        // Fairly hacky — convert everything to a string, then concat it,
        // then convert to sql_ast::Expr. We can't use the `Item::sql_ast::Expr` code above
        // since we don't want to intersperse with spaces.
        rq::ExprKind::SString(s_string_items) => {
            let text = translate_sstring(s_string_items, ctx)?;

            ExprOrSource::Source(SourceExpr {
                text,
                binding_strength: 100,
                window_frame: false,
            })
        }
        rq::ExprKind::Param(id) => ExprOrSource::Source(SourceExpr {
            text: format!("${id}"),
            binding_strength: 100,
            window_frame: false,
        }),
        rq::ExprKind::Literal(l) => translate_literal(l, ctx)?.into(),
        rq::ExprKind::Case(mut cases) => {
            let default = cases
                .last()
                .filter(|last| {
                    matches!(
                        last.condition.kind,
                        rq::ExprKind::Literal(Literal::Boolean(true))
                    )
                })
                .map(|def| translate_expr(def.value.clone(), ctx))
                .transpose()?
                .map(|x| x.into_ast());

            if default.is_some() {
                cases.pop();
            }

            let else_result = default
                .or(Some(sql_ast::Expr::Value(Value::Null.into())))
                .map(Box::new);

            let conditions = cases
                .into_iter()
                .map(|case| -> Result<_> {
                    let condition = translate_expr(case.condition, ctx)?.into_ast();
                    let result = translate_expr(case.value, ctx)?.into_ast();
                    Ok(sql_ast::CaseWhen { condition, result })
                })
                .try_collect()?;

            sql_ast::Expr::Case {
                case_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
                end_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
                operand: None,
                conditions,
                else_result,
            }
            .into()
        }
        rq::ExprKind::Operator { ref name, ref args } => {
            // A few special cases and then fall-through to the standard approach.
            match name.as_str() {
                // See notes in `std.rs` re whether we use names vs.
                // `FunctionDecl` vs. an Enum; and getting the correct
                // number of args from there. Currently the error messages
                // for the wrong number of args will be bad (though it's an
                // unusual case where RQ contains something like `std.eq`
                // with the wrong number of args).
                "std.eq" | "std.ne" => {
                    if let [a, b] = args.as_slice() {
                        if a.kind == rq::ExprKind::Literal(Literal::Null)
                            || b.kind == rq::ExprKind::Literal(Literal::Null)
                        {
                            return Ok(process_null(name, args, ctx)?.into());
                        } else {
                            let op = operator_from_name(name).unwrap();
                            return Ok(translate_binary_operator(a, b, op, ctx)?.into());
                        }
                    }
                }
                "std.concat" => return Ok(process_concat(&expr, ctx)?.into()),
                "std.array_in" => return Ok(process_array_in(&expr, args, ctx)?.into()),
                "std.date.to_text" => {
                    return Ok(process_date_to_text(&expr, name, args, ctx)?.into())
                }
                "std.date.trunc" => return Ok(process_date_trunc(&expr, name, args, ctx)?.into()),
                _ => match try_into_between(expr.clone(), ctx)? {
                    Some(between_expr) => return Ok(between_expr.into()),
                    None => {
                        if let Some(op) = operator_from_name(name) {
                            if let [left, right] = args.as_slice() {
                                return Ok(translate_binary_operator(left, right, op, ctx)?.into());
                            }
                        }
                    }
                },
            }
            super::operators::translate_operator_expr(expr, ctx)?
        }
        rq::ExprKind::Array(exprs) => {
            let elements = exprs
                .iter()
                .map(|e| translate_expr(e.clone(), ctx).map(|x| x.into_ast()))
                .try_collect()?;

            let sql_array = ctx.dialect.translate_sql_array(elements)?;

            // Return as SourceExpr so it can be interpolated into s-strings
            ExprOrSource::Source(SourceExpr {
                text: sql_array.to_string(),
                binding_strength: 100,
                window_frame: false,
            })
        }
    })
}

/// Translates into IS NULL if possible
fn process_null(name: &str, args: &[rq::Expr], ctx: &mut Context) -> Result<sql_ast::Expr> {
    let (a, b) = (&args[0], &args[1]);
    let operand = if matches!(a.kind, rq::ExprKind::Literal(Literal::Null)) {
        b
    } else {
        a
    };

    // If this were an Enum, we could match on it (see notes in `std.rs`).
    if name == "std.eq" {
        let strength = sql_ast::Expr::IsNull(Box::new(sql_ast::Expr::Value(Value::Null.into())))
            .binding_strength();
        let expr = translate_operand(operand.clone(), true, strength, Associativity::Both, ctx)?;
        let expr = Box::new(expr.into_ast());
        Ok(sql_ast::Expr::IsNull(expr))
    } else if name == "std.ne" {
        let strength = sql_ast::Expr::IsNotNull(Box::new(sql_ast::Expr::Value(Value::Null.into())))
            .binding_strength();
        let expr = translate_operand(operand.clone(), true, strength, Associativity::Both, ctx)?;
        let expr = Box::new(expr.into_ast());
        Ok(sql_ast::Expr::IsNotNull(expr))
    } else {
        unreachable!()
    }
}

/// Translates into IN (v1, v2, ...) if possible
fn process_array_in(
    expr: &rq::Expr,
    args: &[rq::Expr],
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    match args {
        [col_expr @ rq::Expr {
            kind:
                rq::ExprKind::ColumnRef(_)
                | rq::ExprKind::Literal(_)
                | rq::ExprKind::SString(_)
                | rq::ExprKind::Param(_)
                | rq::ExprKind::Case(_)
                | rq::ExprKind::Operator { name: _, args: _ },
            ..
        }, rq::Expr {
            kind: rq::ExprKind::Array(in_values),
            ..
        }] => {
            if in_values.is_empty() {
                // We avoid producing `in ()` expressions since they are not syntactically valid
                // in some engines like PostgreSQL or MySQL.
                // We can instead optimize this to a condition that is always false
                Ok(sql_ast::Expr::Value(Value::Boolean(false).into()))
            } else {
                Ok(sql_ast::Expr::In {
                    expr: Box::new(translate_predicate_operand(col_expr.clone(), ctx)?.into_ast()),
                    target: sql_ast::InTarget::List(
                        in_values
                            .iter()
                            .map(|a| Ok(translate_expr(a.clone(), ctx)?.into_ast()))
                            .collect::<Result<Vec<sql_ast::Expr>>>()?,
                    ),
                    negated: false,
                    global: false,
                })
            }
        }
        _ => Err(
            Error::new_simple("args to `std.array_in` must be an expression and an array")
                .with_span(expr.span),
        ),
    }
}

/// Translates PRQL date truncation to dialect-specific SQL.
/// BigQuery uses unquoted uppercase date_part after the column: DATE_TRUNC(col, DAY)
/// MSSQL uses unquoted lowercase datepart before the column: DATETRUNC(day, col)
/// All other dialects use: DATE_TRUNC('unit', col)
fn process_date_trunc(
    expr: &rq::Expr,
    op_name: &str,
    args: &[rq::Expr],
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    if let [unit_expr @ rq::Expr {
        kind: rq::ExprKind::Literal(Literal::String(unit)),
        ..
    }, col_expr] = args
    {
        use crate::sql::dialect::{BigQueryDialect, MsSqlDialect};

        // BigQuery and MSSQL take the unit as a bare keyword rather than a
        // string, so it's written into the SQL as is. Anything but a word, or
        // a word with one word in parentheses such as BigQuery's
        // `WEEK(MONDAY)`, would change the query around it; which units are
        // valid is left to the database, as on the other dialects.
        let is_keyword_dialect =
            ctx.dialect.is::<BigQueryDialect>() || ctx.dialect.is::<MsSqlDialect>();
        let is_word =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let is_keyword_unit = match unit.split_once('(') {
            None => is_word(unit),
            Some((part, rest)) => is_word(part) && rest.strip_suffix(')').is_some_and(is_word),
        };
        if is_keyword_dialect && !is_keyword_unit {
            return Err(Error::new_simple(format!(
                "`std.date.trunc` requires a unit that is a single word, such as \"day\", or a word with an argument, such as \"week(monday)\", but got {unit:?}"
            ))
            .with_span(unit_expr.span));
        }

        if ctx.dialect.is::<BigQueryDialect>() {
            // BigQuery: DATE_TRUNC(col, DAY) — unit is an unquoted uppercase keyword
            let col = translate_expr(col_expr.clone(), ctx)?.into_ast();
            let unit_upper = unit.to_uppercase();
            return Ok(sql_ast::Expr::Function(Function {
                name: ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
                    sql_ast::Ident::new("DATE_TRUNC"),
                )]),
                args: sql_ast::FunctionArguments::List(FunctionArgumentList {
                    args: vec![
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(col)),
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(sql_ast::Expr::Identifier(
                            sql_ast::Ident::new(unit_upper),
                        ))),
                    ],
                    clauses: vec![],
                    duplicate_treatment: None,
                }),
                over: None,
                filter: None,
                null_treatment: None,
                within_group: vec![],
                parameters: sql_ast::FunctionArguments::None,
                uses_odbc_syntax: false,
            }));
        } else if ctx.dialect.is::<MsSqlDialect>() {
            // MSSQL: DATETRUNC(day, col) — unit is an unquoted lowercase keyword (SQL Server 2022+)
            let col = translate_expr(col_expr.clone(), ctx)?.into_ast();
            let unit_lower = unit.to_lowercase();
            return Ok(sql_ast::Expr::Function(Function {
                name: ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
                    sql_ast::Ident::new("DATETRUNC"),
                )]),
                args: sql_ast::FunctionArguments::List(FunctionArgumentList {
                    args: vec![
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(sql_ast::Expr::Identifier(
                            sql_ast::Ident::new(unit_lower),
                        ))),
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(col)),
                    ],
                    clauses: vec![],
                    duplicate_treatment: None,
                }),
                over: None,
                filter: None,
                null_treatment: None,
                within_group: vec![],
                parameters: sql_ast::FunctionArguments::None,
                uses_odbc_syntax: false,
            }));
        }

        // All other dialects: DATE_TRUNC('unit', col) via the s-string in std.sql.prql
        let expr = rq::Expr {
            kind: rq::ExprKind::Operator {
                name: op_name.to_string(),
                args: vec![unit_expr.clone(), col_expr.clone()],
            },
            ..expr.clone()
        };
        Ok(super::operators::translate_operator_expr(expr, ctx)?.into_ast())
    } else {
        Err(
            Error::new_simple("`std.date.trunc` only supports a string literal as unit")
                .with_span(expr.span),
        )
    }
}

/// Translates PRQL date format (based on `chrono` crate) to dialect specific date format
/// For now only date format as string literal is supported
fn process_date_to_text(
    expr: &rq::Expr,
    op_name: &str,
    args: &[rq::Expr],
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    if let [date_format_exp @ rq::Expr {
        kind: rq::ExprKind::Literal(Literal::String(date_format)),
        ..
    }, col_expr] = args
    {
        let expr = rq::Expr {
            kind: rq::ExprKind::Operator {
                name: op_name.to_string(),
                args: vec![
                    rq::Expr {
                        kind: rq::ExprKind::Literal(Literal::String(
                            ctx.dialect
                                .translate_prql_date_format(date_format)
                                .map_err(|e| e.with_span(date_format_exp.span))?,
                        )),
                        span: date_format_exp.span,
                    },
                    col_expr.clone(),
                ],
            },
            ..expr.clone()
        };
        Ok(super::operators::translate_operator_expr(expr, ctx)?.into_ast())
    } else {
        Err(
            Error::new_simple("`std.date.to_text` only supports a string literal as format")
                .with_span(expr.span),
        )
    }
}

fn process_concat(expr: &rq::Expr, ctx: &mut Context) -> Result<sql_ast::Expr> {
    if ctx.dialect.has_concat_function() {
        let concat_args = collect_concat_args(expr);

        let args_list = concat_args
            .iter()
            .map(|a| {
                translate_expr((*a).clone(), ctx)
                    .map(|x| FunctionArg::Unnamed(FunctionArgExpr::Expr(x.into_ast())))
            })
            .try_collect()?;

        let args = sql_ast::FunctionArguments::List(FunctionArgumentList {
            args: args_list,
            clauses: vec![],
            duplicate_treatment: None,
        });

        Ok(sql_ast::Expr::Function(Function {
            name: ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
                sql_ast::Ident::new("CONCAT"),
            )]),
            args,
            over: None,
            filter: None,
            null_treatment: None,
            within_group: vec![],
            parameters: sql_ast::FunctionArguments::None,
            uses_odbc_syntax: false,
        }))
    } else {
        let concat_args = collect_concat_args(expr);

        // Operands need parenthesizing against the dialect's ranking of `||`,
        // which differs between dialects: SQLite ranks it above `* / %`, while
        // Redshift (like PostgreSQL) ranks it below binary `+`/`-`.
        let strength = ctx.dialect.string_concat_binding_strength();

        let mut iter = concat_args.into_iter();
        let first_expr = iter.next().unwrap();
        let mut current_expr = translate_concat_operand(first_expr.clone(), true, strength, ctx)?;

        for arg in iter {
            let translated_arg = translate_concat_operand(arg.clone(), false, strength, ctx)?;
            current_expr = sql_ast::Expr::BinaryOp {
                left: Box::new(current_expr),
                op: BinaryOperator::StringConcat,
                right: Box::new(translated_arg),
            };
        }

        Ok(current_expr)
    }
}

fn translate_binary_operator(
    left: &rq::Expr,
    right: &rq::Expr,
    op: BinaryOperator,
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    let strength = op.binding_strength();

    // Comparison operands go through the stricter predicate rule: SQLite ranks
    // `IN`, `LIKE` and `BETWEEN` alongside `=` and below `< > <= >=`, where
    // PostgreSQL ranks them above both, and PostgreSQL doesn't chain
    // comparisons at all. Parenthesizing every such operand reads the same
    // under either ranking, e.g. `a = (b IN (1, 2))` or `a = (b = c)`.
    if is_comparison(&op) {
        let left = Box::new(translate_predicate_operand(left.clone(), ctx)?.into_ast());
        let right = Box::new(translate_predicate_operand(right.clone(), ctx)?.into_ast());
        return Ok(sql_ast::Expr::BinaryOp { left, op, right });
    }

    if let Some(expr) = translate_interval_arithmetic(left, right, &op, ctx)? {
        return Ok(expr);
    }

    let left = translate_operand(left.clone(), true, strength, op.associativity(), ctx)?;
    let right = translate_operand(right.clone(), false, strength, op.associativity(), ctx)?;

    // An associative parent only lets an equal-strength right operand drop its
    // parentheses when that operand's own operator regroups with it, as in
    // `a + (b - c)`. An s-string operand like `std.mod` or `std.div_f` hides
    // its operator, and `a * (b % c)` is not `(a * b) % c`, so keep them.
    let right = match right {
        ExprOrSource::Source(source) if source.binding_strength == strength => {
            ExprOrSource::Source(source).wrap_in_parenthesis()
        }
        right => right,
    };

    let left = Box::new(left.into_ast());
    let right = Box::new(right.into_ast());

    Ok(sql_ast::Expr::BinaryOp { left, op, right })
}

/// Adds an interval to, or subtracts it from, a date on dialects without an
/// `INTERVAL` type: `DATEADD(day, 3, d)` on MSSQL and `DATETIME(d, '+3 days')`
/// on SQLite. Both take the date as an argument, so they're built here rather
/// than from the interval literal alone.
///
/// Returns `None` when the dialect has `INTERVAL` or neither operand is an
/// interval literal.
fn translate_interval_arithmetic(
    left: &rq::Expr,
    right: &rq::Expr,
    op: &BinaryOperator,
    ctx: &mut Context,
) -> Result<Option<sql_ast::Expr>> {
    use crate::sql::dialect::{MsSqlDialect, SQLiteDialect};

    let is_mssql = ctx.dialect.is::<MsSqlDialect>();
    if !is_mssql && !ctx.dialect.is::<SQLiteDialect>() {
        return Ok(None);
    }

    // An interval literal, or a negated one (`-3days`), with its sign
    let as_interval = |expr: &rq::Expr| match &expr.kind {
        rq::ExprKind::Literal(Literal::ValueAndUnit(vau)) => Some((vau.clone(), false, expr.span)),
        rq::ExprKind::Operator { name, args } if name == "std.neg" => match args.as_slice() {
            [rq::Expr {
                kind: rq::ExprKind::Literal(Literal::ValueAndUnit(vau)),
                ..
            }] => Some((vau.clone(), true, expr.span)),
            _ => None,
        },
        _ => None,
    };
    let (date, (vau, negated, span), subtract) = match (op, as_interval(left), as_interval(right)) {
        (BinaryOperator::Plus, _, Some(interval)) => (left, interval, false),
        (BinaryOperator::Minus, _, Some(interval)) => (left, interval, true),
        (BinaryOperator::Plus, Some(interval), None) => (right, interval, false),
        _ => return Ok(None),
    };

    let too_large = || {
        Error::new_simple(format!("Interval `{}{}` is too large", vau.n, vau.unit)).with_span(span)
    };
    let n = if negated != subtract {
        vau.n.checked_neg().ok_or_else(too_large)?
    } else {
        vau.n
    };

    let (name, args) = if is_mssql {
        // https://learn.microsoft.com/en-us/sql/t-sql/functions/dateadd-transact-sql
        // DATEADD's dateparts are PRQL's units in the singular: `days` → `day`
        let datepart = match vau.unit.as_str() {
            unit @ ("years" | "months" | "weeks" | "days" | "hours" | "minutes" | "seconds"
            | "milliseconds" | "microseconds") => unit.trim_end_matches('s'),
            unit => {
                return Err(Error::new_simple(format!(
                    "Unsupported interval unit: {unit}"
                )))
            }
        };
        let date = translate_expr(date.clone(), ctx)?.into_ast();
        (
            "DATEADD",
            vec![
                sql_ast::Expr::Identifier(sql_ast::Ident::new(datepart)),
                sql_ast::Expr::Value(Value::Number(n.to_string(), false).into()),
                date,
            ],
        )
    } else {
        // https://www.sqlite.org/lang_datefunc.html#modifiers
        let (n, unit) = match vau.unit.as_str() {
            "weeks" => (n.checked_mul(7).ok_or_else(too_large)?, "days"),
            unit @ ("years" | "months" | "days" | "hours" | "minutes" | "seconds") => (n, unit),
            "milliseconds" | "microseconds" => {
                return Err(Error::new_simple(format!(
                    "`{}` intervals are not supported on sql.sqlite, whose `DATETIME` keeps whole seconds",
                    vau.unit
                ))
                .with_span(span))
            }
            unit => {
                return Err(Error::new_simple(format!(
                    "Unsupported interval unit: {unit}"
                )))
            }
        };
        let date = translate_expr(date.clone(), ctx)?.into_ast();
        // SQLite compares dates and times as text, so `DATETIME`'s
        // `2020-01-02 00:00:00` doesn't equal a date column's `2020-01-02`.
        // When the operand is known to be a date (a date literal, or a nested
        // `DATE(…)` from here) and the unit keeps it one, stay with `DATE`.
        // A time (a time literal, or a nested `TIME(…)`) stays a `TIME`
        // whatever the unit, wrapping past midnight as an SQL `TIME` does.
        let function_name = match &date {
            sql_ast::Expr::Function(Function { name, .. }) => Some(name.to_string()),
            _ => None,
        };
        let keeps_date = matches!(unit, "years" | "months" | "days");
        (
            match function_name.as_deref() {
                Some("DATE") if keeps_date => "DATE",
                Some("TIME") => "TIME",
                _ => "DATETIME",
            },
            vec![
                date,
                sql_ast::Expr::Value(Value::SingleQuotedString(format!("{n:+} {unit}")).into()),
            ],
        )
    };

    Ok(Some(sql_ast::Expr::Function(Function {
        name: ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
            sql_ast::Ident::new(name),
        )]),
        args: sql_ast::FunctionArguments::List(FunctionArgumentList {
            args: args
                .into_iter()
                .map(|arg| FunctionArg::Unnamed(FunctionArgExpr::Expr(arg)))
                .collect(),
            clauses: vec![],
            duplicate_treatment: None,
        }),
        over: None,
        filter: None,
        null_treatment: None,
        within_group: vec![],
        parameters: sql_ast::FunctionArguments::None,
        uses_odbc_syntax: false,
    })))
}

fn is_comparison(op: &BinaryOperator) -> bool {
    use BinaryOperator::*;
    matches!(op, Gt | Lt | GtEq | LtEq | Eq | NotEq)
}

/// Translates a single operand of a hand-built `||` chain, parenthesizing it
/// against the dialect's ranking of `||`.
///
/// An operand that is itself a `||` chain is left alone. Its strength comes
/// from `BinaryOperator::binding_strength`'s generic `_ => 9` arm rather than
/// from the dialect, so on a dialect that ranks `||` above `9` the same
/// operator would be compared against two different strengths and the child
/// wrapped needlessly. `||` is associative, so a chain never needs parentheses
/// against another chain either way.
fn translate_concat_operand(
    arg: rq::Expr,
    is_left: bool,
    strength: i32,
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    let expr = translate_expr(arg, ctx)?;

    let is_concat_chain = matches!(
        &expr,
        ExprOrSource::Expr(inner) if matches!(
            **inner,
            sql_ast::Expr::BinaryOp {
                op: BinaryOperator::StringConcat,
                ..
            }
        )
    );

    // The chain is built left-nested, so an operand of equal strength needs
    // parentheses on the right: on Oracle, where `||` ranks with `+`/`-`,
    // `a || b - c` is `(a || b) - c`.
    if !is_concat_chain && needs_parentheses(&expr, is_left, strength, Associativity::Left) {
        Ok(expr.wrap_in_parenthesis().into_ast())
    } else {
        Ok(expr.into_ast())
    }
}

fn collect_concat_args(expr: &rq::Expr) -> Vec<&rq::Expr> {
    match &expr.kind {
        rq::ExprKind::Operator { name, args } if name == "std.concat" => {
            args.iter().flat_map(collect_concat_args).collect()
        }
        _ => vec![expr],
    }
}

/// Translate expr into a BETWEEN statement if possible, otherwise returns the expr unchanged.
fn try_into_between(expr: rq::Expr, ctx: &mut Context) -> Result<Option<sql_ast::Expr>> {
    match expr.kind {
        rq::ExprKind::Operator { name, args } if name == "std.and" => {
            // A user function declared `internal std.and` (or `std.gte` /
            // `std.lte`) can pass any number of args; only rewrite the
            // two-arg shape and leave the rest to the generic path.
            let Ok([a, b]) = <[_; 2]>::try_from(args) else {
                return Ok(None);
            };

            match (a.kind, b.kind) {
                (
                    rq::ExprKind::Operator {
                        name: a_name,
                        args: a_args,
                    },
                    rq::ExprKind::Operator {
                        name: b_name,
                        args: b_args,
                    },
                ) if a_name == "std.gte" && b_name == "std.lte" => {
                    let (Ok([a_l, a_r]), Ok([b_l, b_r])) =
                        (<[_; 2]>::try_from(a_args), <[_; 2]>::try_from(b_args))
                    else {
                        return Ok(None);
                    };

                    // We need for the values on each arm to be the same; e.g. x
                    // > 3 and x < 5
                    // Compare only `kind` (not `span`) since the same column
                    // referenced at two source positions has different spans.
                    if a_l.kind == b_l.kind {
                        return Ok(Some(sql_ast::Expr::Between {
                            expr: Box::new(translate_predicate_operand(a_l, ctx)?.into_ast()),
                            negated: false,
                            low: Box::new(translate_predicate_operand(a_r, ctx)?.into_ast()),
                            high: Box::new(translate_predicate_operand(b_r, ctx)?.into_ast()),
                        }));
                    }
                }
                _ => (),
            }
        }
        _ => (),
    }
    Ok(None)
}

fn operator_from_name(name: &str) -> Option<BinaryOperator> {
    use BinaryOperator::*;
    match name {
        "std.mul" => Some(Multiply),
        "std.add" => Some(Plus),
        "std.sub" => Some(Minus),
        "std.eq" => Some(Eq),
        "std.ne" => Some(NotEq),
        "std.gt" => Some(Gt),
        "std.lt" => Some(Lt),
        "std.gte" => Some(GtEq),
        "std.lte" => Some(LtEq),
        "std.and" => Some(And),
        "std.or" => Some(Or),
        "std.concat" => Some(StringConcat),
        _ => None,
    }
}

pub(super) fn translate_literal(l: Literal, ctx: &Context) -> Result<sql_ast::Expr> {
    Ok(match l {
        Literal::Null => sql_ast::Expr::Value(Value::Null.into()),
        Literal::String(s) | Literal::RawString(s) => {
            sql_ast::Expr::Value(Value::SingleQuotedString(s).into())
        }
        Literal::Boolean(b) => sql_ast::Expr::Value(Value::Boolean(b).into()),
        Literal::Float(f) => sql_ast::Expr::Value(Value::Number(format!("{f:?}"), false).into()),
        Literal::Integer(i) => sql_ast::Expr::Value(Value::Number(format!("{i}"), false).into()),
        Literal::Date(value) => translate_datetime_literal(sql_ast::DataType::Date, value, ctx),
        Literal::Time(value) => {
            let tz = timezone_info(&value, ctx);
            translate_datetime_literal(sql_ast::DataType::Time(None, tz), value, ctx)
        }
        Literal::Timestamp(value) => {
            let tz = timezone_info(&value, ctx);
            translate_datetime_literal(sql_ast::DataType::Timestamp(None, tz), value, ctx)
        }
        Literal::ValueAndUnit(vau)
            if ctx.dialect.is::<crate::sql::dialect::MsSqlDialect>()
                || ctx.dialect.is::<crate::sql::dialect::SQLiteDialect>() =>
        {
            let target = if ctx.dialect.is::<crate::sql::dialect::MsSqlDialect>() {
                "sql.mssql"
            } else {
                "sql.sqlite"
            };
            return Err(Error::new_simple(format!(
                "`{}{}` can't be compiled on its own for {target}, which has no interval type",
                vau.n, vau.unit
            ))
            .push_hint("an interval can be added to or subtracted from a date or timestamp"));
        }
        Literal::ValueAndUnit(vau) => {
            let sql_parser_datetime = match vau.unit.as_str() {
                "years" => DateTimeField::Year,
                "months" => DateTimeField::Month,
                "weeks" => DateTimeField::Week(None),
                "days" => DateTimeField::Day,
                "hours" => DateTimeField::Hour,
                "minutes" => DateTimeField::Minute,
                "seconds" => DateTimeField::Second,
                "milliseconds" => DateTimeField::Millisecond,
                "microseconds" => DateTimeField::Microsecond,
                _ => {
                    return Err(Error::new_simple(format!(
                        "Unsupported interval unit: {}",
                        vau.unit
                    )))
                }
            };
            // MySQL's interval units stop at `MICROSECOND`; it has no `MILLISECOND`.
            let (n, sql_parser_datetime) = if sql_parser_datetime == DateTimeField::Millisecond
                && ctx.dialect.is::<crate::sql::dialect::MySqlDialect>()
            {
                let n = vau.n.checked_mul(1000).ok_or_else(|| {
                    Error::new_simple(format!("Interval `{}milliseconds` is too large", vau.n))
                })?;
                (n, DateTimeField::Microsecond)
            } else {
                (vau.n, sql_parser_datetime)
            };
            match ctx.dialect.interval_quoting_style(&sql_parser_datetime) {
                IntervalQuotingStyle::ValueAndUnitQuoted => {
                    //postgres requires quotes around number and unit together eg '3 WEEK'
                    let value = Box::new(sql_ast::Expr::Value(
                        Value::SingleQuotedString(format!("{} {}", n, sql_parser_datetime)).into(),
                    ));
                    sql_ast::Expr::Interval(sqlparser::ast::Interval {
                        value,
                        leading_field: None, //set to none since field is now contained in string
                        leading_precision: None,
                        last_field: None,
                        fractional_seconds_precision: None,
                    })
                }
                IntervalQuotingStyle::NoQuotes => {
                    let value = Box::new(translate_literal(Literal::Integer(n), ctx)?);
                    sql_ast::Expr::Interval(sqlparser::ast::Interval {
                        value,
                        leading_field: Some(sql_parser_datetime),
                        leading_precision: None,
                        last_field: None,
                        fractional_seconds_precision: None,
                    })
                }
                // Redshift requires quotes around the number only, otherwise months and years are
                // not supported. eg '3' MONTH
                IntervalQuotingStyle::ValueQuoted => {
                    // Adding single quotes around the number
                    let value = Box::new(sql_ast::Expr::Value(
                        Value::SingleQuotedString(n.to_string()).into(),
                    ));
                    sql_ast::Expr::Interval(sqlparser::ast::Interval {
                        value,
                        leading_field: Some(sql_parser_datetime),
                        leading_precision: None,
                        last_field: None,
                        fractional_seconds_precision: None,
                    })
                }
            }
        }
    })
}

/// The time zone of a `TIME` or `TIMESTAMP` literal's type.
///
/// Postgres reads `TIME '…'` and `TIMESTAMP '…'` as types without a time zone
/// and discards an offset, so a value ending in one (`Z`, `+05:00`, `-0800`)
/// is a `TIMETZ` or `TIMESTAMPTZ` there.
fn timezone_info(value: &str, ctx: &Context) -> sql_ast::TimezoneInfo {
    let offset = Regex::new(r"(Z|[+-]\d{2}:?\d{2})$").unwrap();
    if ctx.dialect.is::<crate::sql::dialect::PostgresDialect>() && offset.is_match(value) {
        sql_ast::TimezoneInfo::Tz
    } else {
        sql_ast::TimezoneInfo::None
    }
}

fn translate_datetime_literal(
    data_type: sql_ast::DataType,
    value: String,
    ctx: &Context,
) -> sql_ast::Expr {
    if ctx.dialect.is::<crate::sql::dialect::SQLiteDialect>() {
        translate_datetime_literal_with_sqlite_function(data_type, value)
    } else if ctx.dialect.is::<crate::sql::dialect::MsSqlDialect>() {
        translate_datetime_literal_with_mssql_cast(data_type, value)
    } else {
        translate_datetime_literal_with_typed_string(data_type, value)
    }
}

fn translate_datetime_literal_with_typed_string(
    data_type: sql_ast::DataType,
    value: String,
) -> sql_ast::Expr {
    sql_ast::Expr::TypedString(sqlparser::ast::TypedString {
        data_type,
        value: sqlparser::ast::Value::SingleQuotedString(value).into(),
        uses_odbc_syntax: false,
    })
}

/// T-SQL has no typed-string literals (`TIMESTAMP` is a synonym for
/// `rowversion` there), so the string is cast: `CAST('2020-01-01' AS DATE)`.
/// A timestamp with an offset or `Z` is a `DATETIMEOFFSET`, whose offset
/// needs a colon (`+05:00`).
fn translate_datetime_literal_with_mssql_cast(
    data_type: sql_ast::DataType,
    value: String,
) -> sql_ast::Expr {
    let (type_name, value) = match data_type {
        sql_ast::DataType::Date => ("DATE", value),
        sql_ast::DataType::Time(..) => ("TIME", value),
        sql_ast::DataType::Timestamp(..) => {
            if let Some(value) = with_colon_in_offset(&value) {
                ("DATETIMEOFFSET", value)
            } else if value.ends_with('Z') {
                ("DATETIMEOFFSET", value)
            } else {
                ("DATETIME2", value)
            }
        }
        _ => unreachable!(),
    };
    sql_ast::Expr::Cast {
        kind: sql_ast::CastKind::Cast,
        expr: Box::new(sql_ast::Expr::Value(
            Value::SingleQuotedString(value).into(),
        )),
        data_type: sql_ast::DataType::Custom(
            ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
                sql_ast::Ident::new(type_name),
            )]),
            vec![],
        ),
        format: None,
    }
}

/// Rewrites a trailing UTC offset to `+HH:MM`, the form SQLite and T-SQL
/// document. Returns `None` when the value has no numeric offset.
fn with_colon_in_offset(value: &str) -> Option<String> {
    // TODO: promote parsing timezone handling to the parser; we should be storing
    // structured data rather than strings in the AST
    let offset = Regex::new(r"([+-]\d{2}):?(\d{2})$").unwrap();
    let groups = offset.captures(value)?;
    let replacement = format!("{}:{}", &groups[1], &groups[2]);
    Some(offset.replace(value, replacement.as_str()).to_string())
}

fn translate_datetime_literal_with_sqlite_function(
    data_type: sql_ast::DataType,
    value: String,
) -> sql_ast::Expr {
    // ref: https://www.sqlite.org/lang_datefunc.html
    let time_value = with_colon_in_offset(&value).unwrap_or(value);

    let arg = FunctionArg::Unnamed(FunctionArgExpr::Expr(sql_ast::Expr::Value(
        Value::SingleQuotedString(time_value).into(),
    )));

    let func_name = match data_type {
        sql_ast::DataType::Date => data_type.to_string(),
        sql_ast::DataType::Time(..) => data_type.to_string(),
        sql_ast::DataType::Timestamp(..) => "DATETIME".to_string(),
        _ => unreachable!(),
    };

    let args = sql_ast::FunctionArguments::List(FunctionArgumentList {
        args: vec![arg],
        clauses: vec![],
        duplicate_treatment: None,
    });

    sql_ast::Expr::Function(Function {
        name: ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
            sql_ast::Ident::new(func_name),
        )]),
        args,
        over: None,
        filter: None,
        null_treatment: None,
        within_group: vec![],
        parameters: sql_ast::FunctionArguments::None,
        uses_odbc_syntax: false,
    })
}

pub(super) fn translate_cid(cid: rq::CId, ctx: &mut Context) -> Result<ExprOrSource> {
    if ctx.query.pre_projection {
        log::debug!("translating {cid:?} pre projection");
        let decl = ctx.anchor.column_decls.get(&cid).expect("bad RQ ids");

        Ok(match decl {
            ColumnDecl::Compute(compute) => {
                let window = compute.window.clone();
                let span = compute.expr.span;

                let prev_wf = ctx.query.window_function;
                ctx.query.window_function = window.is_some();
                let expr = translate_expr(compute.expr.clone(), ctx)?;
                ctx.query.window_function = prev_wf;

                if let Some(window) = window {
                    translate_windowed(expr, window, ctx, span)?
                } else {
                    expr
                }
            }
            ColumnDecl::RelationColumn(riid, _, col) => {
                let column = match col.clone() {
                    rq::RelationColumn::Wildcard => translate_star(ctx, None)?,
                    rq::RelationColumn::Single(name) => name.unwrap(),
                };
                let t = &ctx.anchor.relation_instances[riid];

                let table_ident = t.table_ref.name.clone().map(Ident::from_name);
                let ident = translate_ident(table_ident, Some(column), ctx);
                sql_ast::Expr::CompoundIdentifier(ident).into()
            }
        })
    } else {
        // translate into ident
        let column_decl = &&ctx.anchor.column_decls[&cid];

        let table_name = if let ColumnDecl::RelationColumn(riid, _, _) = column_decl {
            let t = &ctx.anchor.relation_instances[riid];
            Some(t.table_ref.name.clone().unwrap())
        } else {
            None
        };

        let column = match &column_decl {
            ColumnDecl::RelationColumn(_, _, rq::RelationColumn::Wildcard) => {
                translate_star(ctx, None)?
            }

            _ => {
                let name = ctx.anchor.column_names.get(&cid).cloned();
                name.expect("name of this column has not been to be set before generating SQL")
            }
        };

        let ident = translate_ident(table_name.map(Ident::from_name), Some(column), ctx);

        log::debug!("translating {cid:?} post projection: {ident:?}");

        let ident = sql_ast::Expr::CompoundIdentifier(ident);
        Ok(ident.into())
    }
}

pub(super) fn translate_star(ctx: &Context, span: Option<Span>) -> Result<String> {
    if !ctx.query.allow_stars {
        Err(
            Error::new_simple("Target dialect does not support * in this position.")
                .with_span(span),
        )
    } else {
        Ok("*".to_string())
    }
}

pub(super) fn translate_sstring(
    items: Vec<InterpolateItem<rq::Expr>>,
    ctx: &mut Context,
) -> Result<String> {
    let mut text = String::new();
    for item in items {
        match item {
            InterpolateItem::String(string) => text += &string,
            InterpolateItem::Expr { expr, .. } => {
                let arg = translate_expr(*expr, ctx)?.into_source();
                push_interpolated(&mut text, &arg);
            }
        }
    }
    Ok(text)
}

/// Appends an interpolated operand, parenthesizing it when `-` followed by
/// `-` would otherwise start a SQL line comment (e.g. `-{x}` with `x = -1`).
pub(super) fn push_interpolated(text: &mut String, arg: &str) {
    if text.ends_with('-') && arg.starts_with('-') {
        *text += &format!("({arg})");
    } else {
        *text += arg;
    }
}

/// Aggregate several ordered ranges into one, computing the intersection.
///
/// Returns a tuple of `(start, end)`, where `end` is optional.
pub(super) fn range_of_ranges(ranges: Vec<Range<rq::Expr>>) -> Result<Range<i64>> {
    let mut current = Range::default();
    for range in ranges {
        // Kept before the conversion below, which consumes the bounds, so an
        // overflow can be reported against the bound that caused it.
        let start_span = range.start.as_ref().and_then(|bound| bound.span);
        let end_span = range.end.as_ref().and_then(|bound| bound.span);
        let range = try_range_into_int(range)?;

        // b = b + a.start -1 (take care of 1-based index!)
        //
        // Both bounds are checked: a `take` nested inside another one shifts
        // its bounds by the outer range's start, and two bounds near
        // `i64::MAX` sum past it. Overflowing here panics in a debug build and,
        // because `[profile.release]` leaves `overflow-checks` off, silently
        // wraps to a nonsense `LIMIT`/`OFFSET` in a release one — so an
        // overflow that the intersection and emptiness check below cannot
        // discard is reported as a compile error instead.
        let start = match (range.start, current.start) {
            (Some(a), Some(b)) => match shift_bound(a, b, start_span) {
                Ok(start) => Some(start),
                // A start past `i64::MAX` is past every representable end, so
                // a bounded enclosing range selects nothing — the same result
                // the emptiness check below reaches for `take 2..3 | take 5..`.
                // Only an unbounded enclosing end leaves no representable
                // answer.
                Err(err) if current.end.is_none() => return Err(err),
                Err(_) => return Ok(empty_range()),
            },
            (a, None) => a,
            (None, b) => b,
        };
        let end = match range.end {
            Some(b) => match shift_bound(b, current.start.unwrap_or(1), end_span) {
                Ok(end) => Some(end),
                // The intersection below clamps the end to the enclosing one,
                // which is necessarily the smaller of the two once the shifted
                // bound has run past `i64::MAX`. So an overflow the
                // intersection would discard is not an error; only an
                // unbounded enclosing range leaves it with no representable
                // answer.
                Err(err) => Some(current.end.ok_or(err)?),
            },
            None => None,
        };
        let mut range = Range { start, end };

        // b.end = min(a.end, b.end)
        range.end = current.end.or_map(range.end, i64::min);
        current = range;
    }

    if let Some((s, e)) = current.start.zip(current.end) {
        if e < s {
            return Ok(empty_range());
        }
    }
    Ok(current)
}

/// The range that selects no rows.
fn empty_range() -> Range<i64> {
    Range {
        start: None,
        end: Some(0),
    }
}

/// Shifts a 1-based range bound by the start of the range it is nested in,
/// i.e. `bound + enclosing_start - 1`.
///
/// Subtracting before adding keeps the intermediate in range: lowering has
/// already rejected bounds below 1, so `bound - 1` cannot underflow, and the
/// sum then overflows only when the result genuinely exceeds `i64::MAX`.
/// Adding first would reject `take ..9223372036854775807`, whose result is
/// representable.
fn shift_bound(bound: i64, enclosing_start: i64, span: Option<Span>) -> Result<i64> {
    bound
        .checked_sub(1)
        .and_then(|shifted| shifted.checked_add(enclosing_start))
        .ok_or_else(|| {
            Error::new_simple("`take` bounds are too large to combine with the enclosing `take`")
                .with_span(span)
        })
}

fn unpack_as_int_literal(bound: rq::Expr) -> Result<i64> {
    Some(bound.kind)
        .and_then(|x| x.into_literal().ok())
        .and_then(|x| x.into_integer().ok())
        .ok_or_else(|| Error::new_simple("expected an integer literal").with_span(bound.span))
}

fn try_range_into_int(range: Range<rq::Expr>) -> Result<Range<i64>> {
    Ok(Range {
        start: range.start.map(unpack_as_int_literal).transpose()?,
        end: range.end.map(unpack_as_int_literal).transpose()?,
    })
}

pub(super) fn expr_of_i64(number: i64) -> sql_ast::Expr {
    // The second field is sqlparser's `long` flag, which renders an `L` suffix
    // — not a width hint. Every other number this module emits passes `false`,
    // and `fetch_of_i64` renders the same value through `translate_literal`,
    // so a dialect using FETCH already got it right where LIMIT did not.
    sql_ast::Expr::Value(Value::Number(number.to_string(), false).into())
}

pub(super) fn fetch_of_i64(take: i64, ctx: &mut Context) -> Fetch {
    let kind = rq::ExprKind::Literal(Literal::Integer(take));
    let expr = rq::Expr { kind, span: None };
    Fetch {
        quantity: Some(translate_expr(expr, ctx).unwrap().into_ast()),
        with_ties: false,
        percent: false,
    }
}

pub(super) fn translate_select_item(cid: rq::CId, ctx: &mut Context) -> Result<SelectItem> {
    let expr = translate_cid(cid, ctx)?.into_ast();

    let inferred_name = match &expr {
        // sql_ast::Expr::Identifier is used for s-strings
        sql_ast::Expr::CompoundIdentifier(parts) => parts.last().map(|p| &p.value),
        _ => None,
    }
    .filter(|n| *n != "*");

    let expected = ctx.anchor.column_names.get(&cid);

    if inferred_name != expected {
        // use expected name
        let ident = expected.cloned().unwrap_or_else(|| {
            // or use something that will not clash with other names
            ctx.anchor.col_name.gen()
        });
        ctx.anchor.column_names.insert(cid, ident.to_string());

        return Ok(SelectItem::ExprWithAlias {
            alias: translate_ident_part(ident, ctx),
            expr,
        });
    }

    Ok(SelectItem::UnnamedExpr(expr))
}

fn translate_windowed(
    expr: ExprOrSource,
    window: rq::Window,
    ctx: &mut Context,
    span: Option<Span>,
) -> Result<ExprOrSource> {
    let default_frame = {
        let (kind, range) = if window.sort.is_empty() {
            (WindowKind::Rows, Range::unbounded())
        } else {
            (
                WindowKind::Range,
                Range {
                    start: None,
                    end: Some(rq::Expr {
                        kind: rq::ExprKind::Literal(Literal::Integer(0)),
                        span: None,
                    }),
                },
            )
        };
        WindowFrame { kind, range }
    };

    let supports_frame = matches!(
        expr,
        ExprOrSource::Source(SourceExpr {
            window_frame: true,
            ..
        })
    );

    let mut order_by: Vec<OrderByExpr> = (window.sort)
        .into_iter()
        .map(|sort| translate_column_sort(&sort, ctx))
        .try_collect()?;

    // Some dialects (e.g., Snowflake) require ORDER BY for window functions
    // When no ORDER BY is specified, use ORDER BY 1 as a fallback
    if order_by.is_empty() && ctx.dialect.requires_order_by_in_window_function() {
        order_by.push(OrderByExpr {
            expr: sql_ast::Expr::Value(Value::Number("1".to_string(), false).into()),
            options: sqlparser::ast::OrderByOptions {
                sort: None,
                nulls_first: None,
            },
            with_fill: None,
        });
    }

    let window = WindowSpec {
        window_name: None,
        partition_by: try_into_exprs(window.partition, ctx, span)?,
        order_by,
        window_frame: if supports_frame && window.frame != default_frame {
            Some(try_into_window_frame(window.frame)?)
        } else {
            None
        },
    };

    let expr = expr.into_source();
    Ok(ExprOrSource::Source(SourceExpr {
        text: format!("{expr} OVER ({window})"),
        binding_strength: 100,
        window_frame: false,
    }))
}

fn try_into_window_frame(frame: WindowFrame<rq::Expr>) -> Result<sql_ast::WindowFrame> {
    fn parse_bound(bound: rq::Expr) -> Result<WindowFrameBound> {
        let as_int = unpack_as_int_literal(bound)?;
        Ok(match as_int {
            0 => WindowFrameBound::CurrentRow,
            1.. => WindowFrameBound::Following(Some(Box::new(sql_ast::Expr::Value(
                sql_ast::Value::Number(as_int.to_string(), false).into(),
            )))),
            _ => WindowFrameBound::Preceding(Some(Box::new(sql_ast::Expr::Value(
                sql_ast::Value::Number((-as_int).to_string(), false).into(),
            )))),
        })
    }

    Ok(sql_ast::WindowFrame {
        units: match frame.kind {
            WindowKind::Rows => sql_ast::WindowFrameUnits::Rows,
            WindowKind::Range => sql_ast::WindowFrameUnits::Range,
        },
        start_bound: if let Some(start) = frame.range.start {
            parse_bound(start)?
        } else {
            WindowFrameBound::Preceding(None)
        },
        end_bound: Some(if let Some(end) = frame.range.end {
            parse_bound(end)?
        } else {
            WindowFrameBound::Following(None)
        }),
    })
}

pub(super) fn translate_column_sort(
    sort: &ColumnSort<rq::CId>,
    ctx: &mut Context,
) -> Result<OrderByExpr> {
    Ok(OrderByExpr {
        expr: translate_cid(sort.column, ctx)?.into_ast(),
        options: sqlparser::ast::OrderByOptions {
            sort: if matches!(sort.direction, SortDirection::Asc) {
                None // default order is ASC, so there is no need to emit it
            } else {
                Some(OrderBySort::Desc)
            },
            nulls_first: None,
        },
        with_fill: None,
    })
}

/// Translate a PRQL Ident to a Vec of SQL Idents.
// We return a vec of SQL Idents because sqlparser sometimes uses
// [ObjectName](sql_ast::ObjectName) and sometimes uses
// [sql_ast::Expr::CompoundIdentifier](sql_ast::Expr::CompoundIdentifier), each of which
// contains `Vec<Ident>`.
pub(super) fn translate_ident(
    table_ident: Option<pl::Ident>,
    column: Option<String>,
    ctx: &Context,
) -> Vec<sql_ast::Ident> {
    let mut parts = Vec::with_capacity(4);
    if !ctx.query.omit_ident_prefix || column.is_none() {
        if let Some(table) = table_ident {
            parts.extend(table);
        }
    }

    parts.extend(column);

    parts
        .into_iter()
        .map(|x| translate_ident_part(x, ctx))
        .collect()
}

pub(super) fn translate_ident_part(ident: String, ctx: &Context) -> sql_ast::Ident {
    let is_bare = valid_ident().is_match(&ident);
    match ctx.dialect.ident_quoting_style() {
        IdentQuotingStyle::ConditionallyQuoted => {
            if is_bare && !keywords::is_keyword(&ident, &ctx.dialect_enum) {
                sql_ast::Ident::new(ident)
            } else {
                sql_ast::Ident::with_quote(ctx.dialect.ident_quote(), ident)
            }
        }
        IdentQuotingStyle::AlwaysQuoted => {
            sql_ast::Ident::with_quote(ctx.dialect.ident_quote(), ident)
        }
    }
}

pub(super) fn translate_operand(
    expr: rq::Expr,
    is_left: bool,
    parent_strength: i32,
    parent_associativity: Associativity,
    context: &mut Context,
) -> Result<ExprOrSource> {
    let expr = translate_expr(expr, context)?;

    if needs_parentheses(&expr, is_left, parent_strength, parent_associativity) {
        Ok(expr.wrap_in_parenthesis())
    } else {
        Ok(expr)
    }
}

/// Translates an operand of `BETWEEN` or `IN`, parenthesizing it unless it
/// binds more tightly than they do. Neither is associative, so an operand at
/// the same level (e.g. a `LIKE`) is parenthesized too.
fn translate_predicate_operand(expr: rq::Expr, ctx: &mut Context) -> Result<ExprOrSource> {
    let expr = translate_expr(expr, ctx)?;
    if expr.binding_strength() <= PREDICATE_STRENGTH {
        Ok(expr.wrap_in_parenthesis())
    } else {
        Ok(expr)
    }
}

/// Binding strength of `BETWEEN`, `IN` and `LIKE`.
const PREDICATE_STRENGTH: i32 = 7;

/// For an operation represented as `a child b` with a surrounding parent
/// operation (e.g., `(a child b) parent c` or `a parent (b child c)`):
///
/// 1. When the child operator has higher precedence than the parent,
///    parentheses *are not* required.
///
/// 2. When the child operator has lower precedence than the parent,
///    parentheses *are* required.
///
/// 3. When the child and parent operators have the same precedence, the child
///    is on the {left,right} and the parent is {left,right} associative,
///    parentheses are not required. Some examples of when parentheses are not required:
///    - `(a - b) - c` & `(a + b) - c` — as opposed to `a - (b - c)`
///    - `a + (b - c)` & `a + (b + c)` — as opposed to `a - (b + c)` & `a - (b - c)`
///
///
//
// If it were possible to evaluate this with less context that would be
// preferable, but it's not clear how to do that. (For example, even if we
// passed a reference to the parent, that still wouldn't tell us whether the
// child were on the left or the right, which is required...)
//
// Note that the code is deliberately somewhat verbose. While it could instead
// be a neat single expression, it was quite difficult to work through, so
// please do not make the code terser without being confident that it's easier
// to understand.
fn needs_parentheses(
    expr: &ExprOrSource,
    is_left: bool,
    parent_strength: i32,
    parent_associativity: Associativity,
) -> bool {
    let rule_3a = matches!(parent_associativity, Associativity::Both);
    let rule_3b_left = is_left && parent_associativity.left_associative();
    let rule_3b_right = !is_left && parent_associativity.right_associative();

    match expr.binding_strength().cmp(&parent_strength) {
        // Rule 1
        Ordering::Greater => false,
        // Rule 2
        Ordering::Less => true,
        // Rule 3
        Ordering::Equal => !(rule_3a || rule_3b_left || rule_3b_right),
    }
}

/// Associativity of an expression's operator.
/// Note that there's no exponent symbol in SQL, so we don't seem to require a `Right` variant.
/// https://en.wikipedia.org/wiki/Operator_associativity
#[allow(dead_code)]
#[derive(Debug, PartialEq, Eq)]
pub enum Associativity {
    Left,
    /// `Both` means mathematically associative, like `+` or `*`
    Both,
    Right,
}

impl Associativity {
    /// Returns true iff `a + b + c = (a + b) + c`
    fn left_associative(&self) -> bool {
        matches!(self, Associativity::Left | Associativity::Both)
    }

    /// Returns true iff `a + b + c = a + (b + c)`
    fn right_associative(&self) -> bool {
        matches!(self, Associativity::Right | Associativity::Both)
    }
}

trait SQLExpression {
    /// Returns binding strength of a SQL expression
    /// https://www.postgresql.org/docs/14/sql-syntax-lexical.html#id-1.5.3.5.13.2
    /// https://docs.microsoft.com/en-us/sql/t-sql/language-elements/operator-precedence-transact-sql?view=sql-server-ver16
    fn binding_strength(&self) -> i32;

    /// Default to `Both`, but expected to be overwritten by concrete types
    fn associativity(&self) -> Associativity {
        Associativity::Both
    }
}

impl SQLExpression for sql_ast::Expr {
    fn binding_strength(&self) -> i32 {
        // Strength of an expression depends only on the top-level operator, because all
        // other nested expressions can only have lower strength
        match self {
            sql_ast::Expr::BinaryOp { op, .. } => op.binding_strength(),

            sql_ast::Expr::UnaryOp { op, .. } => op.binding_strength(),

            // `BETWEEN`, `IN` and `LIKE` sit at the same level as each other, below
            // `||`, in both PostgreSQL and SQLite. `7` follows PostgreSQL,
            // which puts that level above the comparison operators; SQLite
            // instead ranks it alongside `=` and below `< > <= >=`.
            sql_ast::Expr::Like { .. }
            | sql_ast::Expr::ILike { .. }
            | sql_ast::Expr::Between { .. }
            | sql_ast::Expr::In { .. } => PREDICATE_STRENGTH,

            sql_ast::Expr::IsNull(_) | sql_ast::Expr::IsNotNull(_) => 5,

            // all other items types bind stronger (function calls, literals, ...)
            _ => 20,
        }
    }
    fn associativity(&self) -> Associativity {
        match self {
            sql_ast::Expr::BinaryOp { op, .. } => op.associativity(),
            sql_ast::Expr::UnaryOp { op, .. } => op.associativity(),
            _ => Associativity::Both,
        }
    }
}

impl SQLExpression for BinaryOperator {
    fn binding_strength(&self) -> i32 {
        use BinaryOperator::*;
        match self {
            Modulo | Multiply | Divide => 11,
            Minus | Plus => 10,

            Gt | Lt | GtEq | LtEq | Eq | NotEq => 6,

            And => 3,
            Or => 2,

            _ => 9,
        }
    }
    fn associativity(&self) -> Associativity {
        use BinaryOperator::*;
        match self {
            Minus | Divide | Modulo => Associativity::Left,
            _ => Associativity::Both,
        }
    }
}
impl SQLExpression for UnaryOperator {
    fn binding_strength(&self) -> i32 {
        match self {
            UnaryOperator::Minus | UnaryOperator::Plus => 13,
            UnaryOperator::Not => 4,
            _ => 9,
        }
    }
}

/// A wrapper around sql_ast::Expr, that may have already been converted to source.
#[derive(Debug, Clone)]
pub enum ExprOrSource {
    Expr(Box<sql_ast::Expr>),
    Source(SourceExpr),
}

#[derive(Debug, Clone)]
pub struct SourceExpr {
    pub text: String,
    pub binding_strength: i32,

    /// True for expressions that support (and need) the window frame (OVER ...)
    pub window_frame: bool,
}

impl ExprOrSource {
    pub fn into_ast(self) -> sql_ast::Expr {
        match self {
            ExprOrSource::Expr(ast) => *ast,
            ExprOrSource::Source(SourceExpr { text: source, .. }) => {
                // The s-string hack
                sql_ast::Expr::Identifier(sql_ast::Ident::new(source))
            }
        }
    }

    pub fn into_source(self) -> String {
        match self {
            ExprOrSource::Expr(e) => e.to_string(),
            ExprOrSource::Source(SourceExpr { text, .. }) => text,
        }
    }

    fn wrap_in_parenthesis(self) -> Self {
        match self {
            ExprOrSource::Expr(expr) => ExprOrSource::Expr(Box::new(sql_ast::Expr::Nested(expr))),
            ExprOrSource::Source(SourceExpr {
                text, window_frame, ..
            }) => {
                let text = format!("({text})");
                ExprOrSource::Source(SourceExpr {
                    text,
                    binding_strength: 100,
                    window_frame,
                })
            }
        }
    }
}

impl SQLExpression for ExprOrSource {
    fn binding_strength(&self) -> i32 {
        match self {
            ExprOrSource::Expr(expr) => expr.binding_strength(),
            ExprOrSource::Source(SourceExpr {
                binding_strength, ..
            }) => *binding_strength,
        }
    }
}

impl From<sql_ast::Expr> for ExprOrSource {
    fn from(value: sql_ast::Expr) -> Self {
        ExprOrSource::Expr(Box::new(value))
    }
}

#[cfg(test)]
mod test {
    use insta::{assert_snapshot, assert_yaml_snapshot};

    use super::*;

    #[test]
    fn test_range_of_ranges() -> Result<()> {
        fn from_ints(start: Option<i64>, end: Option<i64>) -> Range<rq::Expr> {
            let start = start.map(|x| rq::Expr {
                kind: rq::ExprKind::Literal(Literal::Integer(x)),
                span: None,
            });
            let end = end.map(|x| rq::Expr {
                kind: rq::ExprKind::Literal(Literal::Integer(x)),
                span: None,
            });
            Range { start, end }
        }

        let range_1_10 = from_ints(Some(1), Some(10));
        let range_5_6 = from_ints(Some(5), Some(6));
        let range_5_inf = from_ints(Some(5), None);
        let range_inf_8 = from_ints(None, Some(8));
        let range_5_5 = from_ints(Some(5), Some(5));

        assert!(range_of_ranges(vec![range_1_10.clone()])?.end.is_some());

        assert_yaml_snapshot!(range_of_ranges(vec![range_1_10.clone()])?, @"
        start: 1
        end: 10
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_1_10.clone(), range_1_10.clone()])?, @"
        start: 1
        end: 10
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_1_10.clone(), range_5_6.clone()])?, @"
        start: 5
        end: 6
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_5_6.clone(), range_1_10.clone()])?, @"
        start: 5
        end: 6
        ");

        // empty range
        assert_yaml_snapshot!(range_of_ranges(vec![range_5_6.clone(), range_5_6.clone()])?, @"
        start: ~
        end: 0
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_5_inf.clone(), range_5_inf.clone()])?, @"
        start: 9
        end: ~
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_1_10, range_5_inf])?, @"
        start: 5
        end: 10
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_5_6, range_inf_8.clone()])?, @"
        start: 5
        end: 6
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_inf_8.clone(), range_inf_8])?, @"
        start: ~
        end: 8
        ");

        assert_yaml_snapshot!(range_of_ranges(vec![range_5_5])?, @"
        start: 5
        end: 5
        ");

        Ok(())
    }

    /// The end bound is shifted by the enclosing range's start, so it
    /// overflows on its own inputs — covered separately from the start bound.
    #[test]
    fn test_range_of_ranges_overflow_end() {
        let query = "from a | take 2.. | take ..9223372036854775807";
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :1:28 ]
           │
         1 │ from a | take 2.. | take ..9223372036854775807
           │                            ─────────┬─────────
           │                                     ╰─────────── `take` bounds are too large to combine with the enclosing `take`
        ───╯
        ");
    }

    /// An end bound that overflows while being shifted is still bounded by the
    /// enclosing range's end, which the intersection picks — so this is an
    /// ordinary query, not an overflow.
    #[test]
    fn test_range_of_ranges_overflowing_end_is_clamped_by_the_enclosing_end() {
        let query = "from a | take 2..10 | take ..9223372036854775807";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          a
        LIMIT
          9 OFFSET 1
        ");
    }

    /// The error points at the bound that overflowed, not at whichever bound
    /// of the same `take` happens to come first.
    #[test]
    fn test_range_of_ranges_overflow_points_at_the_offending_bound() {
        let query = "from a | take 2.. | take 3..9223372036854775807";
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :1:29 ]
           │
         1 │ from a | take 2.. | take 3..9223372036854775807
           │                             ─────────┬─────────
           │                                      ╰─────────── `take` bounds are too large to combine with the enclosing `take`
        ───╯
        ");
    }

    /// A `LIMIT` above `u32::MAX` must render as a plain integer; sqlparser's
    /// `long` flag would append an `L` that no dialect parses.
    #[test]
    fn test_large_limit_has_no_long_suffix() {
        let query = "from a | take 5000000000";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          a
        LIMIT
          5000000000
        ");
    }

    /// An end bound at `i64::MAX` in the outermost `take` is representable —
    /// only the intermediate of a naive `a + b - 1` would overflow.
    #[test]
    fn test_range_of_ranges_max_end_is_not_an_overflow() {
        let query = "from a | take ..9223372036854775807";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          a
        LIMIT
          9223372036854775807
        ");
    }

    /// A start bound that overflows while being shifted has run past every
    /// representable end, so a bounded enclosing range selects nothing — the
    /// same result `take 2..3 | take 5..` reaches without overflowing.
    #[test]
    fn test_range_of_ranges_overflowing_start_is_empty_when_enclosing_end_is_bounded() {
        let query = "from a | take 9223372036854775807..9223372036854775807 | take 2..";
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          a
        LIMIT
          0
        ");
    }

    #[test]
    fn test_range_of_ranges_overflow() {
        let query = "from a | take 9223372036854775807.. | take 2..";
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :1:44 ]
           │
         1 │ from a | take 9223372036854775807.. | take 2..
           │                                            ┬
           │                                            ╰── `take` bounds are too large to combine with the enclosing `take`
        ───╯
        ");
    }

    #[test]
    fn test_between_operands_are_parenthesized() {
        let query = "from t | filter x >= (b || c) && x <= (y && z)";
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          t
        WHERE
          x BETWEEN (
            b
            OR c
          ) AND (
            y
            AND z
          )
        ");
    }

    #[test]
    fn test_in_operand_is_parenthesized() {
        let query = "from t | filter ((a == b) | in [false]) && ((c || d) | in [true])";
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          t
        WHERE
          (a = b) IN (false)
          AND (
            c
            OR d
          ) IN (true)
        ");
    }

    #[test]
    fn test_comparison_operand_is_parenthesized() {
        // SQLite ranks `IN`, `LIKE` and `BETWEEN` alongside `=` and below
        // `<`, and PostgreSQL doesn't chain comparisons, so a predicate or
        // comparison operand of a comparison keeps its parentheses (#6466).
        let query = r#"
        from t
        filter (a == (b | in [1, 2]))
        filter (c < (d | in 1..3))
        filter ((e | text.starts_with "x") == f)
        filter (g == (h == i))
        filter (j + 1 == k)
        "#;
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          t
        WHERE
          a = (b IN (1, 2))
          AND c < (d BETWEEN 1 AND 3)
          AND (e LIKE CONCAT('x', '%')) = f
          AND g = (h = i)
          AND j + 1 = k
        ");
    }

    #[test]
    fn test_comparison_operand_regexp_is_parenthesized_sqlite() {
        // SQLite ranks `REGEXP` with `LIKE`, so it takes the same parentheses
        // as a comparison operand.
        let query = r#"
        prql target:sql.sqlite
        from t
        filter (a == (b ~= "x"))
        filter ((c ~= "y") < d)
        filter (e ~= "z")
        "#;
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          t
        WHERE
          a = (b REGEXP 'x')
          AND (c REGEXP 'y') < d
          AND e REGEXP 'z'
        ");
    }

    #[test]
    fn test_non_associative_right_operand_of_multiply_is_parenthesized() {
        // `a * (b % c)` and `a * (b / c)` aren't `(a * b) % c` and `(a * b) / c`
        let query = "
        from t
        select {
          m = 19 * (y % 19),
          d = 19 * (y / 2),
          l = (y % 19) * 19,
          a = 19 + (y - 2),
        }
        ";
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          19 * (y % 19) AS m,
          19 * (y / 2) AS d,
          y % 19 * 19 AS l,
          19 + y - 2 AS a
        FROM
          t
        ");
    }

    #[test]
    fn test_sstring_negating_a_negative_operand() {
        // `-{b}` with a negative `b` would otherwise emit `--1`, a SQL comment
        let query = r#"
        from a
        derive {b = -1}
        select {z = s"-{b}"}
        "#;
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          -(-1) AS z
        FROM
          a
        ");
    }

    #[test]
    fn test_mysql_milliseconds_interval() {
        // MySQL's interval units stop at MICROSECOND
        let query = r#"
        prql target:sql.mysql
        from t
        derive {a = d + 5milliseconds, b = d + 5microseconds}
        "#;
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          d + INTERVAL 5000 MICROSECOND AS a,
          d + INTERVAL 5 MICROSECOND AS b
        FROM
          t
        ");
    }

    #[test]
    fn test_postgres_datetime_with_offset() {
        // `TIME '…'` and `TIMESTAMP '…'` literals on Postgres ignore the offset
        let query = r#"
        prql target:sql.postgres
        from t
        derive {
            a = @2020-01-01T10:00:00+05:00,
            b = @2020-01-01T10:00:00Z,
            c = @2020-01-01T10:00:00-0800,
            d = @2020-01-01T10:00:00,
            e = @10:00+05:00,
            f = @10:00,
        }
        "#;
        insta::assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          TIMESTAMPTZ '2020-01-01T10:00:00+0500' AS a,
          TIMESTAMPTZ '2020-01-01T10:00:00Z' AS b,
          TIMESTAMPTZ '2020-01-01T10:00:00-0800' AS c,
          TIMESTAMP '2020-01-01T10:00:00' AS d,
          TIMETZ '10:00+0500' AS e,
          TIME '10:00' AS f
        FROM
          t
        ");
    }

    #[test]
    fn test_mssql_datetime_literals_and_intervals() {
        // T-SQL has no typed-string literals and no `INTERVAL`
        let query = r#"
        prql target:sql.mssql
        from t
        select {
            a = @2020-01-01,
            b = @2020-01-01T10:00:00,
            c = @2020-01-01T10:00:00+05:00,
            d = @2020-01-01T10:00:00Z,
            e = @10:00:00,
            f = x + 3days,
            g = x - 2hours,
            h = 1weeks + x,
            i = x + 1days + 5milliseconds,
            j = @2020-01-01 - -3months,
        }
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          CAST('2020-01-01' AS DATE) AS a,
          CAST('2020-01-01T10:00:00' AS DATETIME2) AS b,
          CAST('2020-01-01T10:00:00+05:00' AS DATETIMEOFFSET) AS c,
          CAST('2020-01-01T10:00:00Z' AS DATETIMEOFFSET) AS d,
          CAST('10:00:00' AS TIME) AS e,
          DATEADD(day, 3, x) AS f,
          DATEADD(hour, -2, x) AS g,
          DATEADD(week, 1, x) AS h,
          DATEADD(millisecond, 5, DATEADD(day, 1, x)) AS i,
          DATEADD(month, 3, CAST('2020-01-01' AS DATE)) AS j
        FROM
          t
        ");
    }

    #[test]
    fn test_sqlite_intervals() {
        let query = r#"
        prql target:sql.sqlite
        from t
        select {
            a = x + 3days,
            b = x - 2hours,
            c = 1years + x,
            d = x + 2weeks,
            e = x + 1days + 30minutes,
            f = @2020-01-01 - -3months,
            g = @2020-01-01 + 1days + 1months,
            h = @2020-01-01 + 2hours,
            i = @2020-01-01T10:00:00 + 1days,
            j = @10:00 + 1hours,
            k = @10:00 + 1hours + 30minutes,
            l = @10:00 - 1days,
        }
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          DATETIME(x, '+3 days') AS a,
          DATETIME(x, '-2 hours') AS b,
          DATETIME(x, '+1 years') AS c,
          DATETIME(x, '+14 days') AS d,
          DATETIME(DATETIME(x, '+1 days'), '+30 minutes') AS e,
          DATE(DATE('2020-01-01'), '+3 months') AS f,
          DATE(DATE(DATE('2020-01-01'), '+1 days'), '+1 months') AS g,
          DATETIME(DATE('2020-01-01'), '+2 hours') AS h,
          DATETIME(DATETIME('2020-01-01T10:00:00'), '+1 days') AS i,
          TIME(TIME('10:00'), '+1 hours') AS j,
          TIME(TIME(TIME('10:00'), '+1 hours'), '+30 minutes') AS k,
          TIME(TIME('10:00'), '-1 days') AS l
        FROM
          t
        ");
    }

    #[test]
    fn test_interval_without_date_on_mssql_and_sqlite() {
        let query = r#"
        prql target:sql.sqlite
        from t
        select {a = 3days}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error: `3days` can't be compiled on its own for sql.sqlite, which has no interval type
        ↳ Hint: an interval can be added to or subtracted from a date or timestamp
        ");

        let query = r#"
        prql target:sql.mssql
        from t
        select {a = 3days}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error: `3days` can't be compiled on its own for sql.mssql, which has no interval type
        ↳ Hint: an interval can be added to or subtracted from a date or timestamp
        ");

        let query = r#"
        prql target:sql.sqlite
        from t
        select {a = x + 5milliseconds}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :4:25 ]
           │
         4 │         select {a = x + 5milliseconds}
           │                         ──────┬──────
           │                               ╰──────── `milliseconds` intervals are not supported on sql.sqlite, whose `DATETIME` keeps whole seconds
        ───╯
        ");

        let query = r#"
        prql target:sql.sqlite
        from t
        select {a = x + 2000000000000000000weeks}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap_err(), @"
        Error:
           ╭─[ :4:25 ]
           │
         4 │         select {a = x + 2000000000000000000weeks}
           │                         ────────────┬───────────
           │                                     ╰───────────── Interval `2000000000000000000weeks` is too large
        ───╯
        ");
    }
}
