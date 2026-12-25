//! This module is responsible for translating PRQL AST to sqlparser AST, and
//! then to a String. We use sqlparser because it's trivial to create the string
//! once it's in their AST (it's just `.to_string()`). It also lets us support a
//! few dialects of SQL immediately.
use itertools::Itertools;
use regex::Regex;
use sqlparser::ast::{
    self as sql_ast, Join, JoinConstraint, JoinOperator, Select, SelectItem, SetExpr, TableAlias,
    TableFactor, TableWithJoins,
};

use super::gen_expr::*;
use super::gen_projection::*;
use super::operators::translate_operator;
use super::pq::ast::{Cte, CteKind, RelationExpr, RelationExprKind, SqlRelation, SqlTransform};
use super::pq::context::{ColumnDecl, RIId};
use super::{Context, Dialect};
use crate::debug;
use crate::ir::pl::{JoinSide, Literal};
use crate::ir::rq::{CId, Expr, ExprKind, RelationColumn, RelationLiteral, RelationalQuery};
use crate::utils::{BreakUp, Pluck};
use crate::{Error, Result, WithErrorInfo};
use prqlc_parser::generic::InterpolateItem;

type Transform = SqlTransform<RelationExpr, ()>;

pub fn translate_query(query: RelationalQuery, dialect: Option<Dialect>) -> Result<sql_ast::Query> {
    // compile from RQ to PQ
    let (pq_query, mut ctx) = super::pq::compile_query(query, dialect)?;

    debug::log_stage(debug::Stage::Sql(debug::StageSql::Main));
    let mut query = translate_relation(pq_query.main_relation, &mut ctx)?;

    if !pq_query.ctes.is_empty() {
        // attach CTEs
        let mut cte_tables = Vec::new();
        let mut recursive = false;
        for cte in pq_query.ctes {
            let (cte, rec) = translate_cte(cte, &mut ctx)?;
            cte_tables.push(cte);
            recursive = recursive || rec;
        }
        query.with = Some(sql_ast::With {
            recursive,
            cte_tables,
            with_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
        });
    }

    debug::log_entry(|| debug::DebugEntryKind::ReprSqlParser(Box::new(query.clone())));
    Ok(query)
}

fn translate_relation(relation: SqlRelation, ctx: &mut Context) -> Result<sql_ast::Query> {
    match relation {
        SqlRelation::AtomicPipeline(pipeline) => translate_pipeline(pipeline, ctx),
        SqlRelation::Literal(data) => translate_relation_literal(data, ctx),
        SqlRelation::SString(items) => translate_query_sstring(items, ctx),
        SqlRelation::Operator { name, args } => translate_query_operator(name, args, ctx),
    }
}

fn translate_pipeline(pipeline: Vec<Transform>, ctx: &mut Context) -> Result<sql_ast::Query> {
    use SqlTransform::*;

    let (select, set_ops) =
        pipeline.break_up(|t| matches!(t, Union { .. } | Except { .. } | Intersect { .. }));

    let select = translate_select_pipeline(select, ctx)?;

    translate_set_ops_pipeline(select, set_ops, ctx)
}

fn translate_select_pipeline(
    mut pipeline: Vec<Transform>,
    ctx: &mut Context,
) -> Result<sql_ast::Query> {
    let table_count = count_tables(&pipeline);
    log::debug!("atomic query contains {table_count} tables");
    ctx.push_query();
    ctx.query.omit_ident_prefix = table_count == 1
        && !(ctx.dialect.aliases_shadow_columns() && has_shadowed_column(&pipeline, ctx));
    ctx.query.pre_projection = true;

    let mut from: Vec<_> = pipeline
        .pluck(|t| t.into_from())
        .into_iter()
        .map(|source| -> Result<TableWithJoins> {
            Ok(TableWithJoins {
                relation: translate_relation_expr(source, ctx)?,
                joins: vec![],
            })
        })
        .try_collect()?;

    if from.is_empty() {
        from = from_dummy_table(ctx);
    }

    let joins = pipeline
        .pluck(|t| t.into_join())
        .into_iter()
        .map(|j| translate_join(j, ctx))
        .collect::<Result<Vec<_>>>()?;
    if !joins.is_empty() {
        if let Some(from) = from.last_mut() {
            from.joins = joins;
        } else {
            unreachable!()
        }
    }

    let projection = pipeline
        .pluck(|t| t.into_select())
        .into_iter()
        .exactly_one()
        .unwrap();
    let selected = projection.clone();
    let projection = translate_wildcards(&ctx.anchor, projection, true);
    let mut projection = translate_select_items(projection.0, projection.1, ctx)?;

    let order_by = pipeline.pluck(|t| t.into_sort());
    let takes = pipeline.pluck(|t| t.into_take());
    let is_distinct = pipeline.iter().any(|t| matches!(t, SqlTransform::Distinct));
    let distinct_ons = pipeline.pluck(|t| t.into_distinct_on());
    let distinct_on_cids = distinct_ons.concat();
    let distinct = if is_distinct {
        Some(sql_ast::Distinct::Distinct)
    } else if !distinct_ons.is_empty() {
        Some(sql_ast::Distinct::On(
            distinct_ons
                .into_iter()
                .exactly_one()
                .unwrap()
                .into_iter()
                .map(|id| translate_cid_beside_projection(id, &projection, ctx))
                .collect::<Result<Vec<_>>>()?,
        ))
    } else {
        None
    };

    // When we have DISTINCT ON, we must have at least a wildcard in the projection
    // (PostgreSQL requires DISTINCT ON to have a non-empty SELECT list)
    // Replace NULL placeholder with wildcard if present, or add wildcard if empty
    if matches!(distinct, Some(sql_ast::Distinct::On(_))) {
        if projection.len() == 1 {
            if let SelectItem::UnnamedExpr(sql_ast::Expr::Value(ref v)) = projection[0] {
                if matches!(v.value, sql_ast::Value::Null) {
                    projection[0] =
                        SelectItem::Wildcard(sql_ast::WildcardAdditionalOptions::default());
                }
            }
        } else if projection.is_empty() {
            projection.push(SelectItem::Wildcard(
                sql_ast::WildcardAdditionalOptions::default(),
            ));
        }
    }

    // Split the pipeline into before & after the aggregate
    let (mut before_agg, mut after_agg) =
        pipeline.break_up(|t| matches!(t, Transform::Aggregate { .. } | Transform::Union { .. }));

    // WHERE and HAVING
    let where_ = filter_of_conditions(before_agg.pluck(|t| t.into_filter()), ctx)?;
    let having = filter_of_conditions(after_agg.pluck(|t| t.into_filter()), ctx)?;

    // GROUP BY
    let aggregate = after_agg.pluck(|t| t.into_aggregate()).into_iter().next();
    let group_by: Vec<CId> = aggregate.map(|(part, _)| part).unwrap_or_default();
    ctx.query.allow_stars = ctx.dialect.stars_in_group();
    let group_by = sql_ast::GroupByExpr::Expressions(try_into_exprs(group_by, ctx, None)?, vec![]);
    ctx.query.allow_stars = true;

    ctx.query.pre_projection = false;

    let ranges = takes.into_iter().map(|x| x.range).collect();
    let take = range_of_ranges(ranges)?;
    let offset = take.start.map(|s| s - 1).unwrap_or(0);
    let limit = take.end.map(|e| e - offset);

    let mut offset = if offset == 0 {
        None
    } else {
        let kind = ExprKind::Literal(Literal::Integer(offset));
        let expr = Expr { kind, span: None };
        Some(sqlparser::ast::Offset {
            value: translate_expr(expr, ctx)?.into_ast(),
            rows: if ctx.dialect.use_fetch() {
                sqlparser::ast::OffsetRows::Rows
            } else {
                sqlparser::ast::OffsetRows::None
            },
        })
    };

    // Use sorting from the frame
    let mut order_by: Vec<sql_ast::OrderByExpr> = order_by
        .last()
        .map(|sorts| {
            sorts
                .iter()
                .map(|s| -> Result<_> {
                    // A column that isn't selected has no alias to refer to.
                    ctx.query.pre_projection = !selected.contains(&s.column);
                    let mut sort = translate_column_sort(s, ctx)?;
                    if !is_named_like_key(s.column, &distinct_on_cids, ctx) {
                        sort.expr = translate_cid_beside_projection(s.column, &projection, ctx)?;
                    }
                    Ok(sort)
                })
                .filter_ok(|sort| !is_constant_sort(sort))
                .try_collect()
        })
        .transpose()?
        .unwrap_or_default();
    ctx.query.pre_projection = false;

    let distinct_keys = match &distinct {
        Some(sql_ast::Distinct::On(keys)) => keys.as_slice(),
        _ => &[],
    };
    if ctx.query.omit_ident_prefix
        && (distinct_keys.iter())
            .chain(order_by.iter().map(|sort| &sort.expr))
            .any(|e| matches!(e, sql_ast::Expr::CompoundIdentifier(parts) if parts.len() > 1))
    {
        ensure_path_alias(&mut from, ctx);
    }

    let (fetch, limit) = if ctx.dialect.use_fetch() {
        (limit.map(|l| fetch_of_i64(l, ctx)), None)
    } else {
        (None, limit.map(expr_of_i64))
    };

    // If we have a FETCH we need to make sure that:
    // - we have an OFFSET (set to 0)
    // - we have an ORDER BY, where the dialect requires one alongside `FETCH`
    //   (see https://stackoverflow.com/a/44919325)
    if fetch.is_some() {
        if offset.is_none() {
            let kind = ExprKind::Literal(Literal::Integer(0));
            let expr = Expr { kind, span: None };
            offset = Some(sqlparser::ast::Offset {
                value: translate_expr(expr, ctx)?.into_ast(),
                rows: sqlparser::ast::OffsetRows::Rows,
            })
        }
        if order_by.is_empty() && ctx.dialect.fetch_requires_order_by() {
            // When DISTINCT is used, MSSQL requires ORDER BY items to appear
            // in the SELECT list. Use the first column from the projection
            // instead of (SELECT NULL).
            let order_expr = is_distinct
                .then(|| first_expr_from_projection(&projection))
                .flatten()
                .unwrap_or_else(|| {
                    sql_ast::Expr::Value(
                        sql_ast::Value::Placeholder("(SELECT NULL)".to_string()).into(),
                    )
                });
            order_by.push(sql_ast::OrderByExpr {
                expr: order_expr,
                options: sqlparser::ast::OrderByOptions {
                    sort: None,
                    nulls_first: None,
                },
                with_fill: None,
            });
        }
    }

    ctx.pop_query();

    Ok(sql_ast::Query {
        order_by: if order_by.is_empty() {
            None
        } else {
            Some(sql_ast::OrderBy {
                kind: sqlparser::ast::OrderByKind::Expressions(order_by),
                interpolate: None,
            })
        },
        limit_clause: if limit.is_some() || offset.is_some() {
            Some(sql_ast::LimitClause::LimitOffset {
                limit,
                offset,
                limit_by: Vec::new(),
            })
        } else {
            None
        },
        fetch,
        ..default_query(SetExpr::Select(Box::new(Select {
            distinct,
            projection,
            from,
            selection: where_,
            group_by,
            having,
            ..default_select()
        })))
    })
}

/// True iff the SELECT gives an expression the name of a column of the FROM relation and
/// there is anything besides that expression which could refer to the column.
fn has_shadowed_column(pipeline: &[Transform], ctx: &Context) -> bool {
    let anchor = &ctx.anchor;
    let from = pipeline.iter().find_map(|t| t.as_from());
    let selected = pipeline.iter().find_map(|t| t.as_select());
    let (Some(from), Some(selected)) = (from, selected) else {
        return false;
    };
    // (ORDER BY is qualified separately)
    let is_select_only = (pipeline.iter()).all(|t| t.is_from() || t.is_select() || t.is_sort());
    if selected.len() == 1 && is_select_only {
        return false;
    }
    let columns = &anchor.relation_instances[&from.riid].original_cids;
    let mut names = (columns.iter()).filter_map(|c| {
        anchor.column_decls[c]
            .as_relation_column()?
            .2
            .as_single()?
            .as_ref()
    });
    names.any(|name| {
        (selected.iter()).any(|c| {
            anchor.column_decls[c].is_compute() && anchor.column_names.get(c) == Some(name)
        })
    })
}

/// Translates a column for `ORDER BY` or `DISTINCT ON`, where a bare name refers to
/// an alias in the projection before a column of the relation.
///
/// When the projection gives the name of a relation's column to something else, the
/// column is qualified: `SELECT *, -a AS a FROM t ORDER BY t.a`.
fn translate_cid_beside_projection(
    cid: CId,
    projection: &[SelectItem],
    ctx: &mut Context,
) -> Result<sql_ast::Expr> {
    let expr = translate_cid(cid, ctx)?.into_ast();

    let bare_name = match &expr {
        sql_ast::Expr::CompoundIdentifier(parts) if parts.len() == 1 => &parts[0].value,
        _ => return Ok(expr),
    };
    let is_shadowed = projection.iter().any(|item| {
        matches!(item, SelectItem::ExprWithAlias { alias, .. }
            if alias.value.eq_ignore_ascii_case(bare_name))
    });
    if !is_shadowed {
        return Ok(expr);
    }

    // this doesn't affect a computed column, which is what the alias refers to
    let omit_ident_prefix = std::mem::replace(&mut ctx.query.omit_ident_prefix, false);
    let expr = translate_cid(cid, ctx).map(|x| x.into_ast());
    ctx.query.omit_ident_prefix = omit_ident_prefix;
    expr
}

/// True iff `cid` is a column of the relation that has the name of a computed key of
/// `DISTINCT ON`.
///
/// The key of a `group` isn't in scope within it, so in `group k (sort k | take 1)`,
/// the sort resolves to a column `k` of the relation, which might not exist.
fn is_named_like_key(cid: CId, distinct_on: &[CId], ctx: &Context) -> bool {
    let ColumnDecl::RelationColumn(_, _, RelationColumn::Single(Some(name))) =
        &ctx.anchor.column_decls[&cid]
    else {
        return false;
    };
    (distinct_on.iter()).any(|key| {
        ctx.anchor.column_decls[key].is_compute() && ctx.anchor.column_names.get(key) == Some(name)
    })
}

/// Gives the only relation of a query an alias if its name is a path. DuckDB names
/// `FROM "dir/a.parquet"` just `a`, so a column can't be qualified with the path.
fn ensure_path_alias(from: &mut [TableWithJoins], ctx: &Context) {
    let Some(TableFactor::Table { name, alias, .. }) = from.first_mut().map(|f| &mut f.relation)
    else {
        return;
    };
    let ident = name.0.last().and_then(|part| part.as_ident());
    if let Some(ident) = ident.filter(|i| alias.is_none() && i.value.contains(['.', '/'])) {
        *alias = Some(simple_table_alias(
            ident.clone(),
            ctx.dialect.table_alias_uses_as(),
        ));
    }
}

fn translate_set_ops_pipeline(
    mut top: sql_ast::Query,
    mut pipeline: Vec<Transform>,
    context: &mut Context,
) -> Result<sql_ast::Query> {
    // reverse, so it's easier (and O(1)) to pop
    pipeline.reverse();

    while let Some(transform) = pipeline.pop() {
        use SqlTransform::*;

        let op = match &transform {
            Union { .. } => sql_ast::SetOperator::Union,
            Except { .. } => context.dialect.except_operator(),
            Intersect { .. } => sql_ast::SetOperator::Intersect,
            Sort(_) => continue,
            _ => unreachable!(),
        };

        let (distinct, bottom) = match transform {
            Union { distinct, bottom }
            | Except { distinct, bottom }
            | Intersect { distinct, bottom } => (distinct, bottom),
            _ => unreachable!(),
        };

        // Some engines (like SQLite) do not support subqueries between simple parentheses, so we keep
        // the general `SELECT * FROM (query)` or `SELECT * FROM cte` by default for complex cases.
        //
        // Some engines (like Postgres) need the subquery directly to properly match column type on
        // both sides. For those:
        // 1. we need the subquery as-is or in parentheses
        // 2. we need to avoid CTEs

        // Left hand side (aka top)
        let left = query_to_set_expr(top, context);

        // Right hand side (aka bottom)
        let projection = translate_all_columns(&bottom.riid, context);
        let right_rel = translate_relation_expr(bottom, context)?;
        let right = if let TableFactor::Derived { subquery, .. } = right_rel {
            query_to_set_expr(*subquery, context)
        } else {
            Box::new(SetExpr::Select(Box::new(sql_ast::Select {
                projection,
                from: vec![TableWithJoins {
                    relation: right_rel,
                    joins: vec![],
                }],
                ..default_select()
            })))
        };

        top = default_query(SetExpr::SetOperation {
            left,
            right,
            set_quantifier: if distinct {
                if context.dialect.set_ops_distinct() {
                    sql_ast::SetQuantifier::Distinct
                } else {
                    sql_ast::SetQuantifier::None
                }
            } else {
                sql_ast::SetQuantifier::All
            },
            op,
        });
    }

    Ok(top)
}

/// Selects all columns of a relation, except for those that it has only for sorting.
fn translate_all_columns(riid: &RIId, ctx: &mut Context) -> Vec<SelectItem> {
    let instance = &ctx.anchor.relation_instances[riid];
    if instance.hidden_cids.is_empty() {
        return vec![SelectItem::Wildcard(Default::default())];
    }

    // not all dialects can exclude columns from a wildcard, so prefer the names
    let names = (instance.original_cids.iter())
        .map(|cid| match &ctx.anchor.column_decls[cid] {
            ColumnDecl::RelationColumn(_, _, RelationColumn::Single(name)) => name.clone(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>();
    if let Some(names) = names {
        return (names.into_iter())
            .map(|name| {
                SelectItem::UnnamedExpr(sql_ast::Expr::Identifier(translate_ident_part(name, ctx)))
            })
            .collect();
    }

    let hidden = instance.hidden_cids.iter().cloned().collect();
    let excluded = translate_exclude(ctx, hidden);
    vec![SelectItem::Wildcard(excluded.unwrap_or_default())]
}

fn translate_relation_expr(relation_expr: RelationExpr, ctx: &mut Context) -> Result<TableFactor> {
    let alias = (ctx.anchor.relation_instances.get(&relation_expr.riid))
        .and_then(|ri| ri.table_ref.name.clone());

    Ok(match relation_expr.kind {
        RelationExprKind::Ref(tid) => {
            let decl = ctx.anchor.lookup_table_decl(&tid).unwrap();

            // prepare names
            let table_name = decl.name.clone().unwrap();

            let name = sql_ast::ObjectName(
                translate_ident(Some(table_name.clone()), None, ctx)
                    .into_iter()
                    .map(sqlparser::ast::ObjectNamePart::Identifier)
                    .collect(),
            );

            TableFactor::Table {
                name,
                alias: if Some(table_name.name) == alias {
                    None
                } else {
                    translate_table_alias(alias, ctx)
                },
                args: None,
                with_hints: vec![],
                with_ordinality: false,
                version: None,
                partitions: vec![],
                json_path: None,
                sample: None,
                index_directives: vec![],
                inheritance: None,
            }
        }
        RelationExprKind::SubQuery(query) => {
            let query = translate_relation(query, ctx)?;

            let alias = translate_table_alias(alias, ctx);

            TableFactor::Derived {
                lateral: false,
                subquery: Box::new(query),
                alias,
                sample: None,
            }
        }
    })
}

fn translate_table_alias(alias: Option<String>, ctx: &mut Context) -> Option<TableAlias> {
    let explicit = ctx.dialect.table_alias_uses_as();
    alias
        .map(|ident| translate_ident_part(ident, ctx))
        .map(|name| simple_table_alias(name, explicit))
}

fn translate_join(
    (side, with, filter): (JoinSide, RelationExpr, Expr),
    ctx: &mut Context,
) -> Result<Join> {
    let relation = translate_relation_expr(with, ctx)?;

    let constraint = JoinConstraint::On(translate_expr(filter, ctx)?.into_ast());

    Ok(Join {
        relation,
        join_operator: match side {
            JoinSide::Inner => JoinOperator::Inner(constraint),
            JoinSide::Left => JoinOperator::LeftOuter(constraint),
            JoinSide::Right => JoinOperator::RightOuter(constraint),
            JoinSide::Full => JoinOperator::FullOuter(constraint),
        },
        global: false,
    })
}

fn translate_cte(cte: Cte, ctx: &mut Context) -> Result<(sql_ast::Cte, bool)> {
    let decl = ctx.anchor.lookup_table_decl(&cte.tid).unwrap();
    let cte_name = decl.name.clone().unwrap();

    let cte_name = translate_ident(Some(cte_name), None, ctx).pop().unwrap();

    let mut columns = Vec::new();
    let (query, recursive) = match cte.kind {
        // base case
        CteKind::Normal(rel) => (translate_relation(rel, ctx)?, false),

        // special: WITH RECURSIVE
        CteKind::Loop {
            initial,
            step,
            columns: names,
        } => {
            // compile initial
            let initial = query_to_set_expr(translate_relation(initial, ctx)?, ctx);

            let step = query_to_set_expr(translate_relation(step, ctx)?, ctx);

            // build CTE and its SELECT
            let inner_query = default_query(SetExpr::SetOperation {
                op: sql_ast::SetOperator::Union,
                set_quantifier: sql_ast::SetQuantifier::All,
                left: initial,
                right: step,
            });

            // RECURSIVE can only follow WITH directly.
            // Initial implementation assumed that it applies only to the first CTE.
            // This meant that it had to wrap any-non-first CTE into a *nested* WITH, so the inner
            // WITH could be RECURSIVE. If a dialect ever needs that, the removed implementation is
            // in the history of this file (deleted in #6190).
            if ctx.dialect.with_recursive_keyword() {
                (inner_query, true)
            } else {
                // Without the keyword, the recursive CTE lists its column names instead.
                let Some(names) = names else {
                    return Err(Error::new_simple(
                        "the columns of a `loop` must be known on this dialect, which lists \
                         them on the recursive query",
                    )
                    .push_hint("add a `select` before the `loop`"));
                };
                columns = (names.into_iter())
                    .map(|name| translate_ident_part(name, ctx))
                    .collect();
                (inner_query, false)
            }
        }
    };

    let mut alias = cte_table_alias(cte_name);
    alias.columns = columns
        .into_iter()
        .map(|name| sql_ast::TableAliasColumnDef {
            name,
            data_type: None,
        })
        .collect();

    let cte = sql_ast::Cte {
        alias,
        query: Box::new(query),
        from: None,
        materialized: None,
        closing_paren_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
    };
    Ok((cte, recursive))
}

fn translate_relation_literal(data: RelationLiteral, ctx: &Context) -> Result<sql_ast::Query> {
    // TODO: this could be made to use VALUES instead of SELECT UNION ALL SELECT
    //       I'm not sure about compatibility though.
    // edit: probably not, because VALUES has no way of setting names of the columns
    //       Postgres will just name them column1, column2 as so on.
    //       Which means we can use VALUES, but only if this is not the top-level statement,
    //       where they really matter.

    if data.rows.is_empty() {
        let mut nulls: Vec<_> = (data.columns.iter())
            .map(|col_name| SelectItem::ExprWithAlias {
                expr: sql_ast::Expr::Value(sql_ast::Value::Null.into()),
                alias: translate_ident_part(col_name.clone(), ctx),
            })
            .collect();

        // empty projection is a parse error in some dialects, let's inject a NULL
        if nulls.is_empty() {
            nulls.push(SelectItem::UnnamedExpr(sql_ast::Expr::Value(
                sql_ast::Value::Null.into(),
            )));
        }

        return Ok(default_query(sql_ast::SetExpr::Select(Box::new(Select {
            projection: nulls,
            from: from_dummy_table(ctx),
            selection: Some(sql_ast::Expr::Value(sql_ast::Value::Boolean(false).into())),
            ..default_select()
        }))));
    }

    let mut selects = Vec::with_capacity(data.rows.len());

    for row in data.rows {
        let body = sql_ast::SetExpr::Select(Box::new(Select {
            projection: std::iter::zip(data.columns.clone(), row)
                .map(|(col, value)| -> Result<_> {
                    Ok(SelectItem::ExprWithAlias {
                        expr: translate_literal(value, ctx)?,
                        alias: translate_ident_part(col, ctx),
                    })
                })
                .try_collect()?,
            from: from_dummy_table(ctx),
            ..default_select()
        }));

        selects.push(body)
    }

    let mut body = selects.remove(0);
    for select in selects {
        body = SetExpr::SetOperation {
            op: sql_ast::SetOperator::Union,
            set_quantifier: sql_ast::SetQuantifier::All,
            left: Box::new(body),
            right: Box::new(select),
        }
    }

    Ok(default_query(body))
}

pub(super) fn translate_query_sstring(
    items: Vec<InterpolateItem<Expr>>,
    ctx: &mut Context,
) -> Result<sql_ast::Query> {
    let string = translate_sstring(items, ctx)?;

    let re = Regex::new(r"(?i)^SELECT\b").unwrap();
    let trimmed = string.trim();

    if let Some(keyword) = re.find(trimmed) {
        let rest = trimmed[keyword.end()..].trim_start();
        if !rest.is_empty() {
            return Ok(default_query(sql_ast::SetExpr::Select(Box::new(
                sql_ast::Select {
                    projection: vec![sql_ast::SelectItem::UnnamedExpr(sql_ast::Expr::Identifier(
                        sql_ast::Ident::new(rest),
                    ))],
                    ..default_select()
                },
            ))));
        }
    }

    Err(
        Error::new_simple("s-strings representing a table must start with `SELECT `".to_string())
            .push_hint("this is a limitation by current compiler implementation"),
    )
}

pub(super) fn translate_query_operator(
    name: String,
    args: Vec<Expr>,
    ctx: &mut Context,
) -> Result<sql_ast::Query> {
    let from_s_string = translate_operator(name, args, ctx)?;

    let s_string = format!(" * FROM {}", from_s_string.text);

    Ok(default_query(sql_ast::SetExpr::Select(Box::new(
        sql_ast::Select {
            projection: vec![sql_ast::SelectItem::UnnamedExpr(sql_ast::Expr::Identifier(
                sql_ast::Ident::new(s_string),
            ))],
            ..default_select()
        },
    ))))
}

fn filter_of_conditions(exprs: Vec<Expr>, context: &mut Context) -> Result<Option<sql_ast::Expr>> {
    Ok(if let Some(cond) = all(exprs) {
        Some(translate_expr(cond, context)?.into_ast())
    } else {
        None
    })
}

fn all(mut exprs: Vec<Expr>) -> Option<Expr> {
    let mut condition = exprs.pop()?;
    while let Some(expr) = exprs.pop() {
        condition = Expr {
            kind: ExprKind::Operator {
                name: "std.and".to_string(),
                args: vec![expr, condition],
            },
            span: None,
        };
    }
    Some(condition)
}

/// `FROM <dummy table>` for a `SELECT` with no source, on dialects that require
/// a `FROM` clause; nothing elsewhere.
fn from_dummy_table(ctx: &Context) -> Vec<TableWithJoins> {
    (ctx.dialect.dummy_table().into_iter())
        .map(|name| TableWithJoins {
            relation: TableFactor::Table {
                name: sql_ast::ObjectName(vec![sqlparser::ast::ObjectNamePart::Identifier(
                    sql_ast::Ident::new(name),
                )]),
                alias: None,
                args: None,
                with_hints: vec![],
                with_ordinality: false,
                version: None,
                partitions: vec![],
                json_path: None,
                sample: None,
                index_directives: vec![],
                inheritance: None,
            },
            joins: vec![],
        })
        .collect()
}

fn default_query(body: sql_ast::SetExpr) -> sql_ast::Query {
    sql_ast::Query {
        with: None,
        body: Box::new(body),
        order_by: None,
        limit_clause: None,
        fetch: None,
        locks: Vec::new(),
        for_clause: None,
        settings: None,
        format_clause: None,
        pipe_operators: Vec::new(),
    }
}

fn default_select() -> Select {
    Select {
        distinct: None,
        top: None,
        top_before_distinct: false,
        projection: Vec::new(),
        into: None,
        from: Vec::new(),
        lateral_views: Vec::new(),
        selection: None,
        group_by: sql_ast::GroupByExpr::Expressions(vec![], vec![]),
        cluster_by: Vec::new(),
        distribute_by: Vec::new(),
        sort_by: Vec::new(),
        having: None,
        named_window: vec![],
        qualify: None,
        value_table_mode: None,
        window_before_qualify: false,
        connect_by: Vec::new(),
        prewhere: None,
        exclude: None,
        optimizer_hints: Vec::new(),
        select_modifiers: None,
        select_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
        flavor: sqlparser::ast::SelectFlavor::Standard,
    }
}

/// A table alias, e.g. `FROM t AS a`. `explicit` controls the `AS` keyword,
/// which some dialects (Oracle) don't accept before a table alias — see
/// `DialectHandler::table_alias_uses_as`.
fn simple_table_alias(name: sql_ast::Ident, explicit: bool) -> TableAlias {
    TableAlias {
        name,
        columns: Vec::new(),
        explicit,
        at: None,
    }
}

fn cte_table_alias(name: sql_ast::Ident) -> TableAlias {
    TableAlias {
        name,
        columns: Vec::new(),
        explicit: false,
        at: None,
    }
}

fn query_to_set_expr(query: sql_ast::Query, context: &mut Context) -> Box<SetExpr> {
    let is_simple = query.with.is_none()
        && query.order_by.is_none()
        && query.limit_clause.is_none()
        && query.fetch.is_none()
        && query.locks.is_empty();

    if is_simple {
        return query.body;
    }

    // Query is not simple, so we need to wrap it.
    //
    // Some engines (like SQLite) do not support subqueries between simple parentheses, so we keep
    // the general `SELECT * FROM (query)` by default.
    //
    // Some engines (like Postgres) may need the subquery directly as-is or between parentheses
    // to properly match columns for syntaxes like `UNION`, `EXCEPT`, and `INTERSECT`.
    // Incidentally, the parenthesis syntax `(query)` allows for complex queries.
    let set_expr = if context.dialect.prefers_subquery_parentheses_shorthand() {
        SetExpr::Query(query.into())
    } else {
        SetExpr::Select(Box::new(Select {
            projection: vec![SelectItem::Wildcard(
                sql_ast::WildcardAdditionalOptions::default(),
            )],
            from: vec![TableWithJoins {
                relation: TableFactor::Derived {
                    lateral: false,
                    subquery: Box::new(query),
                    alias: Some(simple_table_alias(
                        sql_ast::Ident::new(context.anchor.table_name.gen()),
                        context.dialect.table_alias_uses_as(),
                    )),
                    sample: None,
                },
                joins: vec![],
            }],
            ..default_select()
        }))
    };

    Box::new(set_expr)
}

fn count_tables(transforms: &[Transform]) -> usize {
    let mut count = 0;
    for transform in transforms {
        if let Transform::Join { .. } | Transform::From(_) = transform {
            count += 1;
        }
    }

    count
}

/// Extract the first expression from a projection for use in ORDER BY.
/// Returns None if the projection is empty or only contains wildcards.
fn first_expr_from_projection(projection: &[SelectItem]) -> Option<sql_ast::Expr> {
    for item in projection {
        match item {
            SelectItem::UnnamedExpr(expr) => return Some(expr.clone()),
            SelectItem::ExprWithAlias { alias, .. } => {
                return Some(sql_ast::Expr::Identifier(alias.clone()));
            }
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => continue,
            SelectItem::ExprWithAliases { .. } => {
                unreachable!("prqlc does not construct SelectItem::ExprWithAliases")
            }
        }
    }
    None
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;

    #[test]
    fn test_variable_after_aggregate() {
        let query = &r#"
        from employees
        group {title, emp_no} (
            aggregate {emp_salary = average salary}
        )
        group {title} (
            aggregate {avg_salary = average emp_salary}
        )
        "#;

        let sql_ast = crate::tests::compile(query).unwrap();

        assert_snapshot!(sql_ast, @"
        WITH
        table_0 AS (
          SELECT
            title,
            AVG(salary) AS _expr_0
          FROM
            employees
          GROUP BY
            title,
            emp_no
        )
        SELECT
          title,
          AVG(_expr_0) AS avg_salary
        FROM
          table_0
        GROUP BY
          title
        ");
    }

    #[test]
    fn test_derive_filter() {
        // I suspect that the anchoring algorithm has a architectural flaw:
        // it assumes that it can materialize all columns, even if their
        // Compute is in a prior CTE. The problem is that because anchoring is
        // computed back-to-front, we don't know where Compute will end up when
        // materializing following transforms.
        //
        // If algorithm is changed to be front-to-back, preprocess_reorder can
        // be (must be) removed.

        let query = &r#"
        from employees
        derive {global_rank = rank country}
        filter country == "USA"
        derive {rank = rank country}
        "#;

        let sql_ast = crate::tests::compile(query).unwrap();

        assert_snapshot!(sql_ast, @"
        WITH
        table_0 AS (
          SELECT
            *,
            RANK() OVER () AS global_rank
          FROM
            employees
        )
        SELECT
          *,
          RANK() OVER () AS rank
        FROM
          table_0
        WHERE
          country = 'USA'
        ");
    }

    #[test]
    fn test_filter_windowed() {
        // #806
        let query = &r#"
        from tbl1
        filter (average bar) > 3
        "#;

        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            AVG(bar) OVER () AS _expr_0
          FROM
            tbl1
        )
        SELECT
          *
        FROM
          table_0
        WHERE
          _expr_0 > 3
        ");
    }

    #[test]
    fn test_distinct_on_with_aggregate() {
        // #5556: DISTINCT ON with aggregate should include wildcard
        let query = &r#"
        prql target:sql.postgres

        from t1
        group {id, name} (take 1)
        aggregate {c=count this}
        "#;

        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT DISTINCT
            ON (id, name) *
          FROM
            t1
        )
        SELECT
          COUNT(*) AS c
        FROM
          table_0
        ");
    }

    #[test]
    fn test_join_with_inaccessible_table() {
        // issue #5280: join referencing table not accessible in current scope
        let query = r#"
        from c = companies
        join ca = companies_addresses (c.tax_code == ca.company)
        group c.tax_code (
          join a = addresses (a.id == ca.address)
          sort {-ca.created_at}
          take 2..
        )
        sort tax_code
        "#;

        let err = crate::tests::compile(query).unwrap_err();
        assert!(err.to_string().contains("not accessible in this context"));
    }

    #[test]
    fn test_sort_both_branches_join_take() {
        // A `sort` on both the left and the joined branch (both wrapped in CTEs
        // by a preceding `group`), followed by `take`, must not leak the joined
        // branch's sort column into the implicit ORDER BY synthesized for the
        // LIMIT. The ORDER BY must reference the left CTE alias, not the joined
        // branch's out-of-scope source table.
        let query = r#"
        from foo.bar
        group {a} (aggregate {x = count c})
        sort {a}
        join side:left (
          from foo.bar
          group {a} (aggregate {y = count c})
          sort {a}
          derive {a_r = a}
          select {a_r, y}
        ) (this.a == that.a_r)
        derive {g = a}
        take 10
        select {g, x, y}
        "#;

        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_1 AS (
          SELECT
            COUNT(*) AS x,
            a
          FROM
            foo.bar
          GROUP BY
            a
        ),
        table_3 AS (
          SELECT
            COUNT(*) AS y,
            a
          FROM
            foo.bar
          GROUP BY
            a
        ),
        table_4 AS (
          SELECT
            a AS a_r,
            y,
            a
          FROM
            table_3
        ),
        table_0 AS (
          SELECT
            a_r,
            y,
            a
          FROM
            table_4
        ),
        table_2 AS (
          SELECT
            table_1.a AS g,
            table_1.x,
            table_0.y,
            table_1.a
          FROM
            table_1
            LEFT OUTER JOIN table_0 ON table_1.a = table_0.a_r
          ORDER BY
            table_1.a
          LIMIT
            10
        )
        SELECT
          g,
          x,
          y
        FROM
          table_2
        ORDER BY
          a
        ");
    }

    #[test]
    fn test_sort_by_column_shadowed_in_projection() {
        // #2655: a bare `c1` in ORDER BY would refer to the alias in the
        // projection, not to the column of `tb1` that the sort asks for.
        assert_snapshot!(crate::tests::compile(r#"
        from tb1
        sort c1
        derive {c1 = c1 * -1}
        take 2
        "#).unwrap(), @"
        SELECT
          *,
          c1 * -1 AS c1
        FROM
          tb1
        ORDER BY
          tb1.c1
        LIMIT
          2
        ");

        assert_snapshot!(crate::tests::compile(r#"
        from tb1
        derive {new_c1 = c1}
        sort {-tb1.new_c1}
        "#).unwrap(), @"
        SELECT
          *,
          c1 AS new_c1
        FROM
          tb1
        ORDER BY
          tb1.new_c1 DESC
        ");

        // SQL names are case-insensitive
        assert_snapshot!(crate::tests::compile(r#"
        from t = tb1
        sort c1
        derive {C1 = c1 * -1}
        "#).unwrap(), @r#"
        SELECT
          *,
          c1 * -1 AS "C1"
        FROM
          tb1 AS t
        ORDER BY
          t.c1
        "#);

        // a file path needs an alias to be referred to
        assert_snapshot!(crate::tests::compile(r#"
        prql target:sql.duckdb
        from `dir/a.parquet`
        sort c1
        derive {c1 = c1 * -1}
        "#).unwrap(), @r#"
        SELECT
          *,
          c1 * -1 AS c1
        FROM
          "dir/a.parquet" AS "dir/a.parquet"
        ORDER BY
          "dir/a.parquet".c1
        "#);
    }

    #[test]
    fn test_distinct_on_column_shadowed_in_projection() {
        // `DISTINCT ON` resolves bare names like ORDER BY does, and the two have
        // to match.
        assert_snapshot!(crate::tests::compile(r#"
        prql target:sql.postgres
        from tb1
        derive {c1 = c0 % 2}
        group {tb1.c1} (sort d1 | take 1)
        "#).unwrap(), @"
        SELECT DISTINCT
          ON (tb1.c1) *,
          c0 % 2 AS c1
        FROM
          tb1
        ORDER BY
          tb1.c1,
          d1
        ");

        assert_snapshot!(crate::tests::compile(r#"
        prql target:sql.postgres
        from tb1
        derive {x = c1, c1 = c0 % 2}
        group x (take 1)
        "#).unwrap(), @"
        SELECT DISTINCT
          ON (tb1.c1) c1 AS x,
          *,
          c0 % 2 AS c1
        FROM
          tb1
        ");
    }

    #[test]
    fn test_distinct_on_sorted_by_group_key() {
        // `k` is not a column of `tb1`, so it must not be qualified
        assert_snapshot!(crate::tests::compile(r#"
        prql target:sql.postgres
        from tb1
        derive {k = c0 % 2}
        group k (sort {k, d1} | take 1)
        "#).unwrap(), @"
        SELECT DISTINCT
          ON (c0 % 2) c0 % 2 AS k,
          *
        FROM
          tb1
        ORDER BY
          k,
          k,
          d1
        ");
    }

    #[test]
    fn test_table_sstring_select_without_space() {
        // The character after `SELECT` must be kept when no space follows it.
        let sql = crate::tests::compile(r#"from s"select*from x""#).unwrap();
        assert_snapshot!(sql, @"
        WITH
        table_0 AS (
          SELECT
            *
          from
            x
        )
        SELECT
          *
        FROM
          table_0
        ");

        let sql = crate::tests::compile(r#"from s"SELECT(1) AS a""#).unwrap();
        assert_snapshot!(sql, @"
        WITH
        table_0 AS (
          SELECT
            (1) AS a)
        SELECT
          a
        FROM
          table_0
        ");

        // A bare `SELECT` with nothing after it is still rejected.
        assert_snapshot!(crate::tests::compile(r#"from s"SELECT""#).unwrap_err(), @"
        Error: s-strings representing a table must start with `SELECT `
        ↳ Hint: this is a limitation by current compiler implementation
        ");
    }
}
