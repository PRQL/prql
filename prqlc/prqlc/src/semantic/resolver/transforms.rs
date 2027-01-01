use std::collections::{HashMap, HashSet};
use std::iter::zip;

use itertools::Itertools;
use serde::Deserialize;

use super::types::{ty_tuple_kind, type_intersection};
use super::Resolver;
use crate::ir::decl::{Decl, DeclKind, Module};
use crate::ir::generic::{SortDirection, WindowKind};
use crate::ir::pl::*;
use crate::pr::{Ty, TyKind, TyTupleField};
use crate::semantic::ast_expand::{restrict_null_literal, try_restrict_range};
use crate::semantic::resolver::functions::expr_of_func;
use crate::semantic::{write_pl, NS_PARAM, NS_THIS};
use crate::{compiler_version, Error, Reason, Result, Span, WithErrorInfo};

impl Resolver<'_> {
    /// try to convert function call with enough args into transform
    #[allow(clippy::boxed_local)]
    pub fn resolve_special_func(&mut self, func: Box<Func>, needs_window: bool) -> Result<Expr> {
        let body_span = func.body.span;
        let internal_name = func.body.kind.into_internal().unwrap();

        let (kind, input) = match internal_name.as_str() {
            "select" => {
                let [assigns, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let assigns = Box::new(self.coerce_into_tuple(assigns)?);
                (TransformKind::Select { assigns }, tbl)
            }
            "filter" => {
                let [filter, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let filter = Box::new(filter);
                (TransformKind::Filter { filter }, tbl)
            }
            "derive" => {
                let [assigns, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let assigns = Box::new(self.coerce_into_tuple(assigns)?);
                (TransformKind::Derive { assigns }, tbl)
            }
            "aggregate" => {
                let [assigns, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let assigns = Box::new(self.coerce_into_tuple(assigns)?);
                (TransformKind::Aggregate { assigns }, tbl)
            }
            "sort" => {
                let [by, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let by = self
                    .coerce_into_tuple(by)?
                    .try_cast(|x| x.into_tuple(), Some("sort"), "tuple")?
                    .into_iter()
                    .map(|expr| {
                        let (column, direction) = match expr.kind {
                            ExprKind::RqOperator { name, mut args } if name == "std.neg" => {
                                (args.remove(0), SortDirection::Desc)
                            }
                            _ => (expr, SortDirection::default()),
                        };
                        let column = Box::new(column);

                        ColumnSort { direction, column }
                    })
                    .collect();

                (TransformKind::Sort { by }, tbl)
            }
            "take" => {
                let [expr, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let range = if let ExprKind::Literal(Literal::Integer(n)) = expr.kind {
                    range_from_ints(None, Some(n))
                } else {
                    match try_restrict_range(expr) {
                        Ok((start, end)) => Range {
                            start: restrict_null_literal(start).map(Box::new),
                            end: restrict_null_literal(end).map(Box::new),
                        },
                        Err(expr) => {
                            return Err(Error::new(Reason::Expected {
                                who: Some("`take`".to_string()),
                                expected: "int or range".to_string(),
                                found: write_pl(expr.clone()),
                            })
                            // Possibly this should refer to the item after the `take` where
                            // one exists?
                            .with_span(expr.span));
                        }
                    }
                };

                (TransformKind::Take { range }, tbl)
            }
            "join" => {
                let [side, with, filter, tbl] = unpack::<4>(func.args, &internal_name, body_span)?;

                let side = {
                    let span = side.span;
                    let ident = side.clone().try_cast(
                        ExprKind::into_literal,
                        Some("`side`"),
                        "inner, left, right or full",
                    )?;

                    // these must match the values of JoinSide defined in std.prql
                    match ident.to_string().as_str() {
                        "\"inner\"" => JoinSide::Inner,
                        "\"left\"" => JoinSide::Left,
                        "\"right\"" => JoinSide::Right,
                        "\"full\"" => JoinSide::Full,

                        val => {
                            return Err(Error::new(Reason::Expected {
                                who: Some("`side`".to_string()),
                                expected: "inner, left, right or full".to_string(),
                                found: val.to_string(),
                            })
                            .with_span(span))
                        }
                    }
                };

                let filter = Box::new(filter);
                let with = Box::new(with);
                (TransformKind::Join { side, with, filter }, tbl)
            }
            "group" => {
                let [by, pipeline, tbl] = unpack::<3>(func.args, &internal_name, body_span)?;

                let by = Box::new(self.coerce_into_tuple(by)?);

                // construct the relation that is passed into the pipeline
                // (when generics are a thing, this can be removed)
                let partition = {
                    let partition = Expr::new(ExprKind::All {
                        within: Box::new(Expr::new(Ident::from_name(NS_THIS))),
                        except: by.clone(),
                    });
                    // wrap into select, so the names are resolved correctly
                    let partition = FuncCall {
                        name: Box::new(Expr::new(Ident::from_path(vec!["std", "select"]))),
                        args: vec![partition, tbl],
                        named_args: Default::default(),
                    };
                    let partition = Expr::new(ExprKind::FuncCall(partition));
                    // fold, so lineage and types are inferred
                    self.fold_expr(partition)?
                };
                let pipeline = self.fold_by_simulating_eval(pipeline, &partition)?;

                // unpack tbl back out
                let tbl = *partition.kind.into_transform_call().unwrap().input;

                let pipeline = Box::new(pipeline);
                (TransformKind::Group { by, pipeline }, tbl)
            }
            "window" => {
                let [rows, range, expanding, rolling, pipeline, tbl] =
                    unpack::<6>(func.args, &internal_name, body_span)?;

                let expanding = {
                    let as_bool = expanding.kind.as_literal().and_then(|l| l.as_boolean());

                    *as_bool.ok_or_else(|| {
                        Error::new(Reason::Expected {
                            who: Some("parameter `expanding`".to_string()),
                            expected: "a boolean".to_string(),
                            found: write_pl(expanding.clone()),
                        })
                        .with_span(expanding.span)
                    })?
                };

                let rolling = {
                    let as_int = rolling.kind.as_literal().and_then(|x| x.as_integer());

                    *as_int.ok_or_else(|| {
                        Error::new(Reason::Expected {
                            who: Some("parameter `rolling`".to_string()),
                            expected: "a number".to_string(),
                            found: write_pl(rolling.clone()),
                        })
                        .with_span(rolling.span)
                    })?
                };

                let rows = {
                    let range_tuple = try_restrict_range(rows).map_err(|expr| {
                        Error::new(Reason::Expected {
                            who: Some("parameter `rows`".to_string()),
                            expected: "a range".to_string(),
                            found: write_pl(expr.clone()),
                        })
                        .with_span(expr.span)
                    })?;
                    into_literal_range(range_tuple)?
                };

                let range = {
                    let range_tuple = try_restrict_range(range).map_err(|expr| {
                        Error::new(Reason::Expected {
                            who: Some("parameter `range`".to_string()),
                            expected: "a range".to_string(),
                            found: write_pl(expr.clone()),
                        })
                        .with_span(expr.span)
                    })?;
                    into_literal_range(range_tuple)?
                };

                let (kind, start, end) = if expanding {
                    (WindowKind::Rows, None, Some(0))
                } else if rolling > 0 {
                    (WindowKind::Rows, Some(-rolling + 1), Some(0))
                } else if !range_is_empty(&rows) {
                    (WindowKind::Rows, rows.0, rows.1)
                } else if !range_is_empty(&range) {
                    (WindowKind::Range, range.0, range.1)
                } else {
                    (WindowKind::Rows, None, None)
                };
                let range = Range {
                    start: start.map(Literal::Integer).map(Expr::new).map(Box::new),
                    end: end.map(Literal::Integer).map(Expr::new).map(Box::new),
                };

                let pipeline = self.fold_by_simulating_eval(pipeline, &tbl)?;

                let transform_kind = TransformKind::Window {
                    kind,
                    range,
                    pipeline: Box::new(pipeline),
                };
                (transform_kind, tbl)
            }
            "append" => {
                let [by, bottom, top] = unpack::<3>(func.args, &internal_name, body_span)?;

                let by_name = {
                    let span = by.span;
                    let ident = by.clone().try_cast(
                        ExprKind::into_literal,
                        Some("`by`"),
                        "position or name",
                    )?;

                    match ident.to_string().as_str() {
                        "\"position\"" => false,
                        "\"name\"" => true,
                        _ => {
                            return Err(Error::new(Reason::Expected {
                                who: Some("`by`".to_string()),
                                expected: "position or name".to_string(),
                                found: ident.to_string(),
                            })
                            .with_span(span))
                        }
                    }
                };

                // TODO: support database engine-level UNION ALL BY NAME in PR #6037
                if by_name {
                    // input validation for PRQL-native implementation
                    for (name, rel) in [("top", top.clone()), ("bottom", bottom.clone())] {
                        let lineage = rel.lineage.clone().ok_or_else(|| {
                            Error::new(Reason::Expected {
                                who: Some(format!("`{name}`")),
                                expected: "relation".to_string(),
                                found: write_pl(rel.clone()),
                            })
                            .with_span(rel.span)
                        })?;

                        lineage.columns.iter().try_for_each(|c| match c {
                            LineageColumn::All { .. } => Err(Error::new(Reason::Simple(format!(
                                "{name} input to append by:name must have all columns defined"
                            )))
                            .push_hint("try adding a select earlier in the pipeline")
                            .with_span(rel.span)),
                            LineageColumn::Single {
                                name: None,
                                target_name: None,
                                ..
                            } => Err(Error::new(Reason::Simple(format!(
                                "{name} input to append by:name must not have any unnamed columns"
                            )))
                            .with_span(rel.span)),
                            _ => Ok(()),
                        })?;
                    }

                    return Ok(new_binop(bottom, &["std", "_append_by_name"], top));
                } else {
                    (TransformKind::Append(Box::new(bottom)), top)
                }
            }
            "loop" => {
                let [pipeline, tbl] = unpack::<2>(func.args, &internal_name, body_span)?;

                let pipeline = self.fold_by_simulating_eval(pipeline, &tbl)?;

                (TransformKind::Loop(Box::new(pipeline)), tbl)
            }

            "in" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [pattern, value] = unpack::<2>(func.args, &internal_name, body_span)?;

                if pattern.ty.as_ref().is_some_and(|x| x.kind.is_array()) {
                    return Ok(Expr::new(ExprKind::RqOperator {
                        name: "std.array_in".to_string(),
                        args: vec![value, pattern],
                    }));
                }

                let pattern = match try_restrict_range(pattern) {
                    Ok((start, end)) => {
                        let start = restrict_null_literal(start);
                        let end = restrict_null_literal(end);

                        let start = start.map(|s| new_binop(value.clone(), &["std", "gte"], s));
                        let end = end.map(|e| new_binop(value, &["std", "lte"], e));

                        let res = maybe_binop(start, &["std", "and"], end);
                        let res = res.unwrap_or_else(|| {
                            Expr::new(ExprKind::Literal(Literal::Boolean(true)))
                        });
                        return Ok(res);
                    }
                    Err(expr) => expr,
                };

                return Err(Error::new(Reason::Expected {
                    who: Some("std.in".to_string()),
                    expected: "a pattern".to_string(),
                    found: write_pl(pattern.clone()),
                })
                .with_span(pattern.span));
            }

            "tuple_reduce" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [init, func, list] = unpack::<3>(func.args, &internal_name, body_span)?;
                let list_span = list.span;
                let list_items = tuple_items(list, "`tuple_reduce`")?;
                let num_items = list_items.len();
                let mut list_iter = list_items.into_iter();

                let mut res = init.clone();

                if let ExprKind::Literal(Literal::String(init_val)) = &init.kind {
                    if init_val == "__missing" {
                        match num_items {
                            0 => return Err(Error::new(Reason::Expected {
                                who: Some("tuple".to_string()),
                                expected:
                                    "to have at least one entry when initial value is not provided"
                                        .to_string(),
                                found: "empty tuple".to_string(),
                            })
                            .with_span(list_span)
                            .push_hint("try adding an initial:<value> parameter")),
                            1 => {
                                let item = list_iter.next().unwrap();
                                return Ok(item);
                            }
                            _ => {
                                res = list_iter.next().unwrap();
                            }
                        }
                    }
                }

                for item in list_iter {
                    res = self.fold_expr(Expr::new(ExprKind::FuncCall(FuncCall::new_simple(
                        func.clone(),
                        vec![res, item],
                    ))))?;
                }

                return Ok(res);
            }

            "tuple_map" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [func, list] = unpack::<2>(func.args, &internal_name, body_span)?;
                // `list` is cloned because its other fields are kept on the result.
                let list_items = tuple_items(list.clone(), "`tuple_map`")?;

                let list_items = list_items
                    .into_iter()
                    .map(|item| {
                        self.fold_expr(Expr {
                            alias: item.alias.clone(),
                            ..Expr::new(ExprKind::FuncCall(FuncCall::new_simple(
                                func.clone(),
                                vec![item],
                            )))
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;

                return Ok(Expr {
                    kind: ExprKind::Tuple(list_items),
                    ..list
                });
            }

            "tuple_zip" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [a, b] = unpack::<2>(func.args, &internal_name, body_span)?;
                let a = tuple_items(a, "`tuple_zip`")?;
                let b = tuple_items(b, "`tuple_zip`")?;

                let mut res = Vec::new();
                for (a, b) in std::iter::zip(a, b) {
                    res.push(Expr::new(ExprKind::Tuple(vec![a, b])));
                }

                return Ok(Expr::new(ExprKind::Tuple(res)));
            }

            "tuple_uniq" => {
                let [take, list] = unpack::<2>(func.args, &internal_name, body_span)?;

                let take_late = {
                    let span = take.span;
                    let ident = take.clone().try_cast(
                        ExprKind::into_literal,
                        Some("`take`"),
                        "early or late",
                    )?;

                    match ident.to_string().as_str() {
                        "\"early\"" => false,
                        "\"late\"" => true,
                        _ => {
                            return Err(Error::new(Reason::Expected {
                                who: Some("`take`".to_string()),
                                expected: "early or late".to_string(),
                                found: ident.to_string(),
                            })
                            .with_span(span))
                        }
                    }
                };

                let list_items = tuple_items(list, "`tuple_uniq`")?;

                log::trace!("tuple_uniq before: {list_items:#?}");

                let mut list_names: Vec<String> = Vec::new();
                let mut list_out: HashMap<String, Expr> = HashMap::new();

                for item in list_items {
                    let Some(name) = (match (&item.alias, &item.kind) {
                        (Some(name), _) => Some(name.to_string()),
                        (None, ExprKind::Ident(ident)) => Some(&ident.name).cloned(),
                        _ => None,
                    }) else {
                        continue;
                    };

                    if !list_out.contains_key(&name.to_string()) {
                        list_names.push(name.to_string());
                    }

                    if !list_out.contains_key(&name.to_string()) || take_late {
                        list_out.insert(name.to_string(), item);
                    }
                }

                let list_items = list_names
                    .into_iter()
                    .map(|name| list_out.get(&name).unwrap().clone())
                    .collect();

                log::trace!("tuple_uniq after: {list_items:#?}");

                return Ok(Expr::new(ExprKind::Tuple(list_items)));
            }

            "tuple_reverse" => {
                let [list] = unpack::<1>(func.args, &internal_name, body_span)?;
                let list_items = tuple_items(list, "`tuple_reverse`")?;

                log::trace!("tuple_reverse: {list_items:#?}");

                return Ok(Expr::new(ExprKind::Tuple(
                    list_items.into_iter().rev().collect(),
                )));
            }

            "_eq" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [list] = unpack::<1>(func.args, &internal_name, body_span)?;
                let span = list.span;
                let list = tuple_items(list, "`std._eq`")?;
                let [a, b]: [Expr; 2] = list.try_into().map_err(|list: Vec<Expr>| {
                    Error::new(Reason::Expected {
                        who: Some("`std._eq`".to_string()),
                        expected: "a tuple of 2 items".to_string(),
                        found: format!("a tuple of {} items", list.len()),
                    })
                    .with_span(span)
                })?;

                let res = maybe_binop(Some(a), &["std", "eq"], Some(b)).unwrap();
                return Ok(res);
            }

            "from_text" => {
                // yes, this is not a transform, but this is the most appropriate place for it

                let [format, text_expr] = unpack::<2>(func.args, &internal_name, body_span)?;

                let text = match text_expr.kind {
                    ExprKind::Literal(Literal::String(text)) => text,
                    _ => {
                        return Err(Error::new(Reason::Expected {
                            who: Some("std.from_text".to_string()),
                            expected: "a string literal".to_string(),
                            found: format!("`{}`", write_pl(text_expr.clone())),
                        })
                        .with_span(text_expr.span));
                    }
                };

                let res = {
                    let span = format.span;
                    let format = format
                        .try_cast(ExprKind::into_literal, Some("`format`"), "csv or json")?
                        .to_string();
                    match format.as_str() {
                        "\"csv\"" => from_text::parse_csv(&text)
                            .map_err(|r| Error::new_simple(r).with_span(span))?,
                        "\"json\"" => from_text::parse_json(&text)
                            .map_err(|r| Error::new_simple(r).with_span(span))?,

                        _ => {
                            return Err(Error::new(Reason::Expected {
                                who: Some("`format`".to_string()),
                                expected: "csv or json".to_string(),
                                found: format,
                            })
                            .with_span(span))
                        }
                    }
                };

                let expr_id = text_expr.id.unwrap();
                let input_name = text_expr.alias.unwrap_or_else(|| "text".to_string());

                let columns: Vec<_> = res
                    .columns
                    .iter()
                    .cloned()
                    .map(|x| TyTupleField::Single(Some(x), None))
                    .collect();

                let frame_ty = Ty::relation(columns.clone());
                let frame =
                    self.declare_table_for_literal(expr_id, Some(columns), Some(input_name));

                let res = Expr::new(ExprKind::Array(
                    res.rows
                        .into_iter()
                        .map(|row| {
                            Expr::new(ExprKind::Tuple(
                                row.into_iter()
                                    .map(|lit| Expr::new(ExprKind::Literal(lit)))
                                    .collect(),
                            ))
                        })
                        .collect(),
                ));
                let res = Expr {
                    lineage: Some(frame),
                    id: text_expr.id,
                    ty: Some(frame_ty),
                    ..res
                };
                return Ok(res);
            }

            "prql_version" => {
                // yes, this is not a transform, but this is the most appropriate place for it
                let ver = compiler_version().to_string();
                return Ok(Expr::new(ExprKind::Literal(Literal::String(ver))));
            }

            "count" | "row_number" => {
                // HACK: these functions get `this`, resolved to `{x = {_self}}`, which
                // throws an error during lowering.
                // But because these functions don't *really* need an arg, we can just pass
                // a null instead.
                return Ok(Expr {
                    needs_window,
                    ..Expr::new(ExprKind::RqOperator {
                        name: format!("std.{internal_name}"),
                        args: vec![Expr::new(Literal::Null)],
                    })
                });
            }

            _ => {
                return Err(
                    Error::new_simple(format!("unknown operator {internal_name}"))
                        .push_hint("this is a bug in prqlc")
                        .with_span(func.body.span),
                )
            }
        };

        let transform_call = TransformCall {
            kind: Box::new(kind),
            input: Box::new(input),
            partition: None,
            frame: WindowFrame::default(),
            sort: Vec::new(),
        };
        let ty = self.infer_type_of_special_func(&transform_call)?;
        Ok(Expr {
            ty,
            ..Expr::new(ExprKind::TransformCall(transform_call))
        })
    }

    /// Wraps non-tuple Exprs into a singleton Tuple.
    pub(super) fn coerce_into_tuple(&mut self, expr: Expr) -> Result<Expr> {
        let is_tuple_ty =
            expr.ty.as_ref().is_some_and(|t| t.kind.is_tuple()) && !expr.kind.is_all();
        Ok(if is_tuple_ty {
            // a helpful check for a common anti-pattern
            if let Some(alias) = expr.alias {
                return Err(Error::new(Reason::Unexpected {
                    found: format!("assign to `{alias}`"),
                })
                .push_hint(format!("move assign into the tuple: `[{alias} = ...]`"))
                .with_span(expr.span));
            }

            expr
        } else {
            let span = expr.span;
            let mut expr = Expr::new(ExprKind::Tuple(vec![expr]));
            expr.span = span;

            self.fold_expr(expr)?
        })
    }

    /// Figure out the type of a function call, if this function is a *special function*.
    /// (declared in std module & requires special handling).
    pub fn infer_type_of_special_func(
        &mut self,
        transform_call: &TransformCall,
    ) -> Result<Option<Ty>> {
        // Long term plan is to make this function obsolete with generic function parameters.
        // In other words, I hope to make our type system powerful enough to express return
        // type of all std module functions.

        let bad_type = |t| Error::new_assert(format!("unexpected type {t:#?}"));

        Ok(match transform_call.kind.as_ref() {
            TransformKind::Select { assigns } => assigns
                .ty
                .clone()
                .map(|x| Ty::new(TyKind::Array(Some(Box::new(x))))),
            TransformKind::Derive { assigns } => {
                let input = transform_call.input.ty.clone().unwrap();
                let input = input.into_relation().unwrap();

                let derived = assigns.ty.clone().unwrap();
                let derived = derived.kind.into_tuple().map_err(bad_type)?;

                Some(Ty::new(TyKind::Array(Some(Box::new(Ty::new(
                    ty_tuple_kind([input, derived].concat()),
                ))))))
            }
            TransformKind::Aggregate { assigns } => {
                let tuple = assigns.ty.clone().unwrap();

                Some(Ty::new(TyKind::Array(Some(Box::new(tuple)))))
            }
            TransformKind::Filter { .. }
            | TransformKind::Sort { .. }
            | TransformKind::Take { .. } => transform_call.input.ty.clone(),
            TransformKind::Join { with, .. } => {
                let input = transform_call.input.ty.clone().unwrap();
                let input = input.into_relation().unwrap();

                let with_name = with.alias.clone();
                let with_span = with.span;
                let with = with.ty.clone().unwrap();
                let with = with.kind.into_array().map_err(bad_type)?.ok_or(
                    Error::new_assert("no columns found in joining relation").with_span(with_span),
                )?;
                let with = TyTupleField::Single(with_name, Some(*with));

                Some(Ty::new(TyKind::Array(Some(Box::new(Ty::new(
                    ty_tuple_kind([input, vec![with]].concat()),
                ))))))
            }
            TransformKind::Group { pipeline, by } => {
                let by = by.ty.clone().unwrap();
                let by = by.kind.into_tuple().map_err(bad_type)?;

                let pipeline_span = pipeline.span;
                let pipeline = pipeline.ty.clone().unwrap();
                let pipeline = pipeline
                    .kind
                    .into_function()
                    .map_err(bad_type)?
                    .ok_or(Error::new_assert("expected function").with_span(pipeline_span))?;
                let pipeline = pipeline.return_ty.unwrap().into_relation().ok_or(
                    Error::new_assert("function must return relation").with_span(pipeline_span),
                )?;

                Some(Ty::new(TyKind::Array(Some(Box::new(Ty::new(
                    ty_tuple_kind([by, pipeline].concat()),
                ))))))
            }
            TransformKind::Window { pipeline, .. } | TransformKind::Loop(pipeline) => {
                let pipeline_span = pipeline.span;
                let pipeline = pipeline.ty.clone().unwrap();
                let pipeline = pipeline
                    .kind
                    .into_function()
                    .map_err(bad_type)?
                    .ok_or(Error::new_assert("expected function").with_span(pipeline_span))?;
                pipeline.return_ty.map(|x| *x)
            }
            TransformKind::Append(bottom) => {
                let top = transform_call.input.ty.clone().unwrap();
                let bottom = bottom.ty.clone().unwrap();

                Some(type_intersection(top, bottom).with_span(transform_call.input.span)?)
            }
        })
    }
}

/// Unpacks the tuple argument of a std tuple function, reporting any other
/// argument as an error.
fn tuple_items(expr: Expr, who: &str) -> Result<Vec<Expr>> {
    expr.try_cast(ExprKind::into_tuple, Some(who), "a tuple")
}

fn range_is_empty(range: &(Option<i64>, Option<i64>)) -> bool {
    match (&range.0, &range.1) {
        (Some(s), Some(e)) => s > e,
        _ => false,
    }
}

fn range_from_ints(start: Option<i64>, end: Option<i64>) -> Range {
    let start = start.map(|x| Box::new(Expr::new(ExprKind::Literal(Literal::Integer(x)))));
    let end = end.map(|x| Box::new(Expr::new(ExprKind::Literal(Literal::Integer(x)))));
    Range { start, end }
}

fn into_literal_range(range: (Expr, Expr)) -> Result<(Option<i64>, Option<i64>)> {
    fn into_int(bound: Expr) -> Result<Option<i64>> {
        match bound.kind {
            ExprKind::Literal(Literal::Null) => Ok(None),
            ExprKind::Literal(Literal::Integer(i)) => Ok(Some(i)),
            _ => Err(Error::new_simple("expected an int literal").with_span(bound.span)),
        }
    }
    Ok((into_int(range.0)?, into_int(range.1)?))
}

impl Resolver<'_> {
    /// Simulate evaluation of the inner pipeline of group or window
    // Creates a dummy node that acts as value that pipeline can be resolved upon.
    fn fold_by_simulating_eval(&mut self, pipeline: Expr, val: &Expr) -> Result<Expr> {
        log::debug!("fold by simulating evaluation");
        let span = pipeline.span;

        let param_name = "_tbl";
        let param_id = self.id.gen();

        // resolver will not resolve a function call if any arguments are missing
        // but would instead return a closure to be resolved later.
        // because the pipeline of group is a function that takes a table chunk
        // and applies the transforms to it, it would not get resolved.
        // thats why we trick the resolver with a dummy node that acts as table
        // chunk and instruct resolver to apply the transform on that.

        let mut dummy = Expr::new(ExprKind::Ident(Ident::from_name(param_name)));
        dummy.lineage.clone_from(&val.lineage);
        dummy.ty.clone_from(&val.ty);

        let pipeline = Expr::new(ExprKind::FuncCall(FuncCall::new_simple(
            pipeline,
            vec![dummy],
        )));

        let env = Module::singleton(param_name, Decl::from(DeclKind::Column(param_id)));
        self.root_mod.module.stack_push(NS_PARAM, env);

        let mut pipeline = self.fold_expr(pipeline)?;

        // attach the span to the TransformCall, as this is what will
        // be preserved after resolving is complete
        pipeline.span = pipeline.span.or(span);

        self.root_mod.module.stack_pop(NS_PARAM).unwrap();

        // now, we need wrap the result into a closure and replace
        // the dummy node with closure's parameter.

        // validate that the return type is a relation
        // this can be removed after we have proper type checking for all std functions
        let expected = Some(Ty::relation(vec![TyTupleField::Wildcard(None)]));
        self.validate_expr_type(&mut pipeline, expected.as_ref(), &|| {
            Some("pipeline".to_string())
        })?;

        // construct the function back
        let func = Box::new(Func {
            name_hint: None,
            body: Box::new(pipeline),
            return_ty: None,

            args: vec![],
            params: vec![FuncParam {
                name: param_id.to_string(),
                ty: None,
                default_value: None,
            }],
            named_params: vec![],

            env: Default::default(),
        });
        Ok(*expr_of_func(func, span))
    }
}

impl TransformCall {
    pub fn infer_lineage(&self) -> Result<Lineage> {
        use TransformKind::*;

        fn lineage_or_default(expr: &Expr) -> Result<Lineage> {
            expr.lineage.clone().ok_or_else(|| {
                Error::new_simple(format!("expected {expr:?} to have table type"))
                    .with_span(expr.span)
            })
        }

        Ok(match self.kind.as_ref() {
            Select { assigns } => {
                let mut lineage = lineage_or_default(&self.input)?;

                lineage.clear();
                lineage.apply_assigns(assigns, false);
                lineage
            }
            Derive { assigns } => {
                let mut lineage = lineage_or_default(&self.input)?;

                lineage.apply_assigns(assigns, false);
                lineage
            }
            Group { pipeline, by, .. } => {
                let mut lineage = lineage_or_default(&self.input)?;
                lineage.clear();
                lineage.apply_assigns(by, false);

                // pipeline's body is resolved, just use its type
                let Func { body, .. } = pipeline.kind.as_func().unwrap().as_ref();

                let partition_lin = lineage_or_default(body)?;
                lineage.input_refs.extend(partition_lin.input_refs);
                lineage.columns.extend(partition_lin.columns);

                log::debug!(".. type={lineage}");
                lineage
            }
            Window { pipeline, .. } => {
                // pipeline's body is resolved, just use its type
                let Func { body, .. } = pipeline.kind.as_func().unwrap().as_ref();

                lineage_or_default(body)?
            }
            Aggregate { assigns } => {
                let mut lineage = lineage_or_default(&self.input)?;
                lineage.clear();

                lineage.apply_assigns(assigns, false);
                lineage
            }
            Join { with, .. } => {
                let left = lineage_or_default(&self.input)?;
                let right = lineage_or_default(with)?;
                join(left, right)
            }
            Append(bottom) => {
                let top = lineage_or_default(&self.input)?;
                let bottom = lineage_or_default(bottom)?;
                append(top, bottom)?
            }
            Loop(_) => lineage_or_default(&self.input)?,
            Sort { .. } | Filter { .. } | Take { .. } => lineage_or_default(&self.input)?,
        })
    }
}

fn join(mut lhs: Lineage, rhs: Lineage) -> Lineage {
    lhs.columns.extend(rhs.columns);
    lhs.inputs.extend(rhs.inputs);
    lhs.input_refs.extend(rhs.input_refs);
    lhs.shadowed.extend(rhs.shadowed);
    lhs
}

fn append(mut top: Lineage, bottom: Lineage) -> Result<Lineage, Error> {
    if top.columns.len() != bottom.columns.len() {
        return Err(Error::new_simple(
            "cannot append two relations with non-matching number of columns.",
        ))
        .push_hint(format!(
            "top has {} columns, but bottom has {}",
            top.columns.len(),
            bottom.columns.len()
        ));
    }

    // Merge inputs from both relations so lineage can track both sources
    // This is similar to how `join` handles inputs
    top.inputs.extend(bottom.inputs);

    // Merge columns positionally
    // In a union, columns are aligned by position, so column 0 from top
    // and column 0 from bottom become one output column
    let mut columns = Vec::with_capacity(top.columns.len());
    for (t, b) in zip(top.columns, bottom.columns) {
        columns.push(match (t, b) {
            // For All columns, keep the top's input_id but merge except sets
            (
                LineageColumn::All {
                    input_id: input_id_t,
                    except: except_t,
                },
                LineageColumn::All {
                    input_id: _input_id_b,
                    except: except_b,
                },
            ) => {
                // Merge except sets from both tables
                // This preserves exclusion information even when input_ids differ
                // (e.g., "from employees select !{name}" append "from managers select !{salary}")
                let mut except = except_t;
                except.extend(except_b);

                LineageColumn::All {
                    input_id: input_id_t,
                    except,
                }
            }
            (
                LineageColumn::Single {
                    name: name_t,
                    target_id,
                    target_name,
                },
                LineageColumn::Single { name: name_b, .. },
            ) => {
                // For Single columns in a union, we keep the top's target_id
                // Both inputs are now tracked in top.inputs, so lineage can
                // reference either source even though the column only points to one
                match (name_t, name_b) {
                    (None, None) => LineageColumn::Single {
                        name: None,
                        target_id,
                        target_name,
                    },
                    (None, Some(name)) | (Some(name), _) => LineageColumn::Single {
                        name: Some(name),
                        target_id,
                        target_name,
                    },
                }
            }
            (t, b) => return Err(Error::new_simple(format!(
                "cannot match columns `{t:?}` and `{b:?}`"
            ))
            .push_hint(
                "make sure that top and bottom relations of append has the same column layout",
            )),
        });
    }

    top.columns = columns;
    Ok(top)
}

impl Lineage {
    pub fn clear(&mut self) {
        self.prev_columns.clear();
        self.prev_columns.append(&mut self.columns);
    }

    pub fn apply_assigns(&mut self, assigns: &Expr, inline_refs: bool) {
        match &assigns.kind {
            ExprKind::Tuple(fields) => {
                let is_first = self.columns.is_empty();
                for expr in fields {
                    self.apply_assigns(expr, inline_refs);
                }

                // hack for making `x | select { y = this }` work
                if let Some(alias) = assigns.alias.as_ref().filter(|_| is_first) {
                    self.rename_sole_input(alias);
                }
            }
            _ => self.apply_assign(assigns, inline_refs),
        }
    }

    pub fn apply_assign(&mut self, expr: &Expr, inline_refs: bool) {
        // special case: all except
        if let ExprKind::All { within, except } = &expr.kind {
            let mut within_lineage = Lineage::default();
            within_lineage.inputs.extend(self.inputs.clone());
            within_lineage.apply_assigns(within, true);

            let mut except_lineage = Lineage::default();
            except_lineage.inputs.extend(self.inputs.clone());
            except_lineage.apply_assigns(except, true);

            'within: for col in within_lineage.columns {
                match col {
                    LineageColumn::Single {
                        ref name,
                        ref target_id,
                        ref target_name,
                        ..
                    } => {
                        let is_excluded = except_lineage.columns.iter().any(|e| match e {
                            LineageColumn::Single { name: e_name, .. } => name == e_name,

                            LineageColumn::All {
                                input_id: e_iid,
                                except: e_except,
                            } => {
                                target_id == e_iid
                                    && !e_except.contains(target_name.as_ref().unwrap())
                            }
                        });
                        if !is_excluded {
                            self.columns.push(col);
                        }
                    }
                    LineageColumn::All {
                        input_id,
                        mut except,
                    } => {
                        for excluded in &except_lineage.columns {
                            match excluded {
                                LineageColumn::Single {
                                    name: Some(name), ..
                                } => {
                                    // input_id comes from LineageColumn::All in self.columns,
                                    // which should reference valid inputs in self.inputs.
                                    // If this panics, it may indicate a scope issue similar to
                                    // #5280 (join inside group) - see lowering.rs for the fix pattern.
                                    let input = self.find_input(input_id).unwrap();
                                    let ex_input_name = name.iter().next().unwrap();
                                    if ex_input_name == &input.name {
                                        except.insert(name.name.clone());
                                    }
                                }
                                LineageColumn::Single { .. } => {}
                                LineageColumn::All {
                                    input_id: e_iid,
                                    except: e_e,
                                } => {
                                    if *e_iid == input_id {
                                        // The two `All`s match and will erase each other.
                                        // The only remaining columns are those from the first wildcard
                                        // that are not excluded, but are excluded in the second wildcard.
                                        // Same assumption as above - input_id should be valid here.
                                        let input = self.find_input(input_id).unwrap();
                                        let input_name = input.name.clone();
                                        for remaining in e_e.difference(&except).sorted() {
                                            self.columns.push(LineageColumn::Single {
                                                name: Some(Ident {
                                                    path: vec![input_name.clone()],
                                                    name: remaining.clone(),
                                                }),
                                                target_id: input_id,
                                                target_name: Some(remaining.clone()),
                                            })
                                        }
                                        continue 'within;
                                    }
                                }
                            }
                        }
                        // columns that the previous frame didn't include stay excluded
                        except.extend(self.prev_excluded(input_id));
                        self.columns.push(LineageColumn::All { input_id, except });
                    }
                }
            }
            return;
        }

        // special case: include a tuple
        if expr.ty.as_ref().is_some_and(|x| x.kind.is_tuple()) && expr.kind.is_ident() {
            // this ident is a tuple, which means it must point to an input
            let input_id = expr.target_id.unwrap();

            self.columns.push(LineageColumn::All {
                input_id,
                except: Default::default(),
            });
            return;
        }

        // special case: an ref that should be inlined because this node
        // might not exist in the resulting AST
        if let Some(target_id) = expr.target_id.filter(|_| inline_refs) {
            let ident = expr.kind.as_ident().unwrap().clone().pop_front().1.unwrap();
            let input = &self.find_input(target_id);

            self.columns.push(if input.is_some() {
                LineageColumn::Single {
                    target_name: Some(ident.name.clone()),
                    name: Some(ident),
                    target_id,
                }
            } else {
                LineageColumn::Single {
                    target_name: None,
                    name: Some(ident),
                    target_id,
                }
            });
            return;
        }

        // base case: define the expr as a new lineage column
        let (target_id, target_name) = (expr.id.unwrap(), None);

        let alias = expr.alias.as_ref().map(Ident::from_name);
        let input_ref = expr.target_id.filter(|_| alias.is_none());
        if let Some(input_id) = input_ref.and_then(|id| self.input_of_column(id)) {
            self.input_refs.insert(target_id, input_id);
        }
        let name = alias.or_else(|| expr.kind.as_ident()?.clone().pop_front().1);

        // Columns with the same name lose it, unless their input tells them apart
        if let Some(name) = &name {
            for c in &mut self.columns {
                let LineageColumn::Single {
                    name: n,
                    target_id,
                    target_name,
                } = c
                else {
                    continue;
                };
                match n {
                    Some(n) if n.name != name.name => {}
                    Some(n)
                        if n.path != name.path && !n.path.is_empty() && !name.path.is_empty() =>
                    {
                        self.shadowed.insert((*target_id, target_name.clone()));
                    }
                    _ => *n = None,
                }
            }
        }

        self.columns.push(LineageColumn::Single {
            name,
            target_id,
            target_name,
        });
    }

    /// Names of the columns of an input that the previous frame excluded and
    /// doesn't contain as a column of that same input (e.g. a `group` key).
    /// A derived column that only shares the name doesn't count: the input's
    /// column stays excluded.
    fn prev_excluded(&self, input_id: usize) -> HashSet<String> {
        let mut excluded = HashSet::new();
        for col in &self.prev_columns {
            if let LineageColumn::All {
                input_id: iid,
                except,
            } = col
            {
                if *iid == input_id {
                    excluded.extend(except.iter().cloned());
                }
            }
        }
        for col in &self.prev_columns {
            if let LineageColumn::Single {
                name: Some(name),
                target_id,
                ..
            } = col
            {
                if self.input_of_column(*target_id) == Some(input_id) {
                    excluded.remove(&name.name);
                }
            }
        }
        excluded
    }

    /// The name of a column in the relation, as opposed to within the pipeline.
    pub fn relation_column_name(&self, column: &LineageColumn) -> Option<String> {
        let name = column.as_single()?.0.as_ref()?;
        (!self.is_shadowed(column)).then(|| name.name.clone())
    }

    /// Whether `column` lost its short name to a column that is still here.
    pub fn is_shadowed(&self, column: &LineageColumn) -> bool {
        let lost_name = |c: &LineageColumn| {
            c.as_single().is_some_and(|(_, target_id, target_name)| {
                self.shadowed.contains(&(*target_id, target_name.clone()))
            })
        };
        let short_name = |c: &LineageColumn| Some(c.as_single()?.0.as_ref()?.name.clone());
        lost_name(column)
            && (self.columns.iter()).any(|c| !lost_name(c) && short_name(c) == short_name(column))
    }

    pub fn find_input_by_name(&self, input_name: &str) -> Option<&LineageInput> {
        self.inputs.iter().find(|i| i.name == input_name)
    }

    pub fn find_input(&self, input_id: usize) -> Option<&LineageInput> {
        self.inputs.iter().find(|i| i.id == input_id)
    }

    /// Id of the input that the column with this `target_id` comes from.
    /// `None` for columns that are computed.
    pub fn input_of_column(&self, target_id: usize) -> Option<usize> {
        (self.find_input(target_id).map(|i| i.id))
            .or_else(|| self.input_refs.get(&target_id).copied())
    }

    /// Renames the input whose wildcard is in this frame, if the frame contains
    /// nothing but that wildcard and columns under the same name that are computed or come
    /// from another input.
    fn rename_sole_input(&mut self, alias: &str) {
        let Ok(input_id) = (self.columns.iter())
            .filter_map(|c| c.as_all().map(|(input_id, _)| *input_id))
            .exactly_one()
        else {
            return;
        };
        let input = self.find_input(input_id).unwrap();
        let is_of_input = |col: &LineageColumn| match col {
            LineageColumn::All { .. } => true,
            LineageColumn::Single {
                name, target_id, ..
            } => {
                name.as_ref().and_then(|n| n.path.first()) == Some(&input.name)
                    && self.input_of_column(*target_id) != Some(input_id)
            }
        };
        if !self.columns.iter().all(is_of_input) {
            return;
        }

        let input = self.inputs.iter_mut().find(|i| i.id == input_id).unwrap();
        input.name = alias.to_string();
        for col in &mut self.columns {
            if let LineageColumn::Single { name: Some(n), .. } = col {
                n.path = vec![alias.to_string()];
            }
        }
    }

    /// Renames all frame inputs to the given alias.
    pub fn rename(&mut self, alias: String) {
        for input in &mut self.inputs {
            input.name.clone_from(&alias);
        }

        for col in &mut self.columns {
            match col {
                LineageColumn::All { .. } => {}
                LineageColumn::Single {
                    name: Some(name), ..
                } => name.path = vec![alias.clone()],
                _ => {}
            }
        }
    }
}

/// Expects closure's args to be resolved.
/// Note that named args are before positional args, in order of declaration.
///
/// The arity comes from the std declaration, but a user function can declare
/// itself `internal <name>` with any parameters, so a mismatch is a user error.
fn unpack<const P: usize>(
    func_args: Vec<Expr>,
    internal_name: &str,
    span: Option<Span>,
) -> Result<[Expr; P]> {
    func_args.try_into().map_err(|args: Vec<Expr>| {
        Error::new(Reason::Expected {
            who: Some(format!("`internal {internal_name}`")),
            expected: format!("{P} parameters"),
            found: format!("{}", args.len()),
        })
        .with_span(span)
    })
}

mod from_text {
    use super::*;
    use crate::ir::rq::RelationLiteral;

    // TODO: Can we dynamically get the types, like in pandas? We need to put
    // quotes around strings and not around numbers.
    // https://stackoverflow.com/questions/64369887/how-do-i-read-csv-data-without-knowing-the-structure-at-compile-time
    pub fn parse_csv(text: &str) -> Result<RelationLiteral, String> {
        let text = text.trim();
        let mut rdr = csv::Reader::from_reader(text.as_bytes());

        fn parse_header(row: &csv::StringRecord) -> Vec<String> {
            row.into_iter().map(|x| x.to_string()).collect()
        }

        fn parse_row(row: csv::StringRecord) -> Vec<Literal> {
            row.into_iter()
                .map(|x| Literal::String(x.to_string()))
                .collect()
        }

        Ok(RelationLiteral {
            columns: parse_header(rdr.headers().map_err(|e| e.to_string())?),
            rows: rdr
                .records()
                .map(|row_result| row_result.map(parse_row))
                .try_collect()
                .map_err(|e| e.to_string())?,
        })
    }

    type JsonFormat1Row = HashMap<String, serde_json::Value>;

    #[derive(Deserialize)]
    struct JsonFormat2 {
        columns: Vec<String>,
        data: Vec<Vec<serde_json::Value>>,
    }

    fn map_json_primitive(primitive: serde_json::Value) -> Literal {
        use serde_json::Value::*;
        match primitive {
            Null => Literal::Null,
            Bool(bool) => Literal::Boolean(bool),
            Number(number) if number.is_i64() => Literal::Integer(number.as_i64().unwrap()),
            Number(number) if number.is_f64() => Literal::Float(number.as_f64().unwrap()),
            Number(_) => Literal::Null,
            String(string) => Literal::String(string),
            Array(_) => Literal::Null,
            Object(_) => Literal::Null,
        }
    }

    fn object_to_vec(
        mut row_map: HashMap<String, serde_json::Value>,
        columns: &[String],
    ) -> Vec<Literal> {
        columns
            .iter()
            .map(|c| {
                row_map
                    .remove(c)
                    .map(map_json_primitive)
                    .unwrap_or(Literal::Null)
            })
            .collect_vec()
    }

    pub fn parse_json(text: &str) -> Result<RelationLiteral, String> {
        parse_json1(text).or_else(|err1| {
            parse_json2(text)
                .map_err(|err2| format!("While parsing rows: {err1}\nWhile parsing object: {err2}"))
        })
    }

    fn parse_json1(text: &str) -> Result<RelationLiteral, String> {
        let data: Vec<JsonFormat1Row> = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut columns = data
            .first()
            .ok_or("json: no rows")?
            .keys()
            .cloned()
            .collect_vec();

        // JSON object keys are not ordered, so have to apply some order to produce
        // deterministic results
        columns.sort();

        let rows = data
            .into_iter()
            .map(|row_map| object_to_vec(row_map, &columns))
            .collect_vec();
        Ok(RelationLiteral { columns, rows })
    }

    fn parse_json2(text: &str) -> Result<RelationLiteral, String> {
        let JsonFormat2 { columns, data } =
            serde_json::from_str(text).map_err(|x| x.to_string())?;

        // Rows are matched to `columns` by position, so a row of a different
        // length would emit a `UNION ALL` whose branches have different
        // numbers of columns.
        if let Some((index, row)) = data
            .iter()
            .enumerate()
            .find(|(_, row)| row.len() != columns.len())
        {
            return Err(format!(
                "json: row {} has a different number of values ({}) than `columns` ({})",
                index + 1,
                row.len(),
                columns.len()
            ));
        }

        Ok(RelationLiteral {
            columns,
            rows: data
                .into_iter()
                .map(|row| row.into_iter().map(map_json_primitive).collect_vec())
                .collect_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use insta::{assert_snapshot, assert_yaml_snapshot};

    use crate::semantic::test::parse_resolve_and_lower;

    /// The `{columns, data}` JSON form matches each row to `columns` by
    /// position, so a row with too few or too many values has to be rejected,
    /// as the CSV form already does.
    #[test]
    fn test_from_text_json_row_length_mismatch() {
        let short = r#"from_text format:json '{"columns": ["a", "b"], "data": [[1, 2], [3]]}'"#;
        assert_snapshot!(crate::tests::compile(short).unwrap_err(), @"
        Error: While parsing rows: invalid type: map, expected a sequence at line 1 column 0
        While parsing object: json: row 2 has a different number of values (1) than `columns` (2)
        ");

        let long = r#"from_text format:json '{"columns": ["a"], "data": [[1, 2]]}'"#;
        assert_snapshot!(crate::tests::compile(long).unwrap_err(), @"
        Error: While parsing rows: invalid type: map, expected a sequence at line 1 column 0
        While parsing object: json: row 1 has a different number of values (2) than `columns` (1)
        ");
    }

    // `infer_lineage` errors when an input expr has no lineage. The error
    // message must interpolate the expr rather than emitting the literal
    // placeholder `{expr:?}` — the message was built with `new_simple` on a
    // plain string literal, so the placeholder was never substituted.
    #[test]
    fn test_infer_lineage_missing_lineage_message() {
        use crate::ir::pl::{Expr, ExprKind, Literal, TransformCall, TransformKind, WindowFrame};

        // An input with `lineage: None` (e.g. a non-relational expr) drives
        // `lineage_or_default` down its error branch.
        let call = TransformCall {
            input: Box::new(Expr::new(ExprKind::Literal(Literal::Null))),
            kind: Box::new(TransformKind::Select {
                assigns: Box::new(Expr::new(ExprKind::Tuple(vec![]))),
            }),
            partition: None,
            frame: WindowFrame::default(),
            sort: vec![],
        };

        let err = call.infer_lineage().unwrap_err();
        let msg = err.reason.to_string();
        assert!(
            !msg.contains("{expr:?}"),
            "error message should interpolate the expr, got: {msg}"
        );
        assert!(msg.contains("to have table type"), "got: {msg}");
    }

    // The std tuple functions used to `unwrap` their tuple arguments, so a
    // non-tuple argument panicked.
    #[test]
    fn test_tuple_functions_non_tuple_arg() {
        let compile_err = |q: &str| crate::tests::compile(q).unwrap_err().to_string();

        assert_snapshot!(compile_err("from t | derive {x = tuple_map (func a -> a) 5}"), @"
        Error:
           ╭─[ :1:46 ]
           │
         1 │ from t | derive {x = tuple_map (func a -> a) 5}
           │                                              ┬
           │                                              ╰── `tuple_map` expected a tuple, but found `5`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = tuple_reduce std.add 5}"), @"
        Error:
           ╭─[ :1:43 ]
           │
         1 │ from t | derive {x = tuple_reduce std.add 5}
           │                                           ┬
           │                                           ╰── `tuple_reduce` expected a tuple, but found `5`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = tuple_zip {a} 2}"), @"
        Error:
           ╭─[ :1:36 ]
           │
         1 │ from t | derive {x = tuple_zip {a} 2}
           │                                    ┬
           │                                    ╰── `tuple_zip` expected a tuple, but found `2`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = tuple_uniq take:early 5}"), @"
        Error:
           ╭─[ :1:44 ]
           │
         1 │ from t | derive {x = tuple_uniq take:early 5}
           │                                            ┬
           │                                            ╰── `tuple_uniq` expected a tuple, but found `5`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = tuple_reverse 5}"), @"
        Error:
           ╭─[ :1:36 ]
           │
         1 │ from t | derive {x = tuple_reverse 5}
           │                                    ┬
           │                                    ╰── `tuple_reverse` expected a tuple, but found `5`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = std._eq 5}"), @"
        Error:
           ╭─[ :1:30 ]
           │
         1 │ from t | derive {x = std._eq 5}
           │                              ┬
           │                              ╰── `std._eq` expected a tuple, but found `5`
        ───╯
        ");
        assert_snapshot!(compile_err("from t | derive {x = std._eq {1, 2, 3}}"), @"
        Error:
           ╭─[ :1:30 ]
           │
         1 │ from t | derive {x = std._eq {1, 2, 3}}
           │                              ────┬────
           │                                  ╰────── `std._eq` expected a tuple of 2 items, but found a tuple of 3 items
        ───╯
        ");
    }

    // `append` of relations with a different number of columns must produce a
    // graceful error rather than panicking (was `todo!()` in
    // `type_intersection`).
    #[test]
    fn test_append_different_column_count() {
        assert_snapshot!(crate::tests::compile(
            "from a | select {x, y} | append (from b | select {x})"
        )
        .unwrap_err(), @r"
        Error:
           ╭─[ :1:10 ]
           │
         1 │ from a | select {x, y} | append (from b | select {x})
           │          ──────┬──────
           │                ╰──────── cannot combine relations with different numbers of columns
           │
           │ Help: `append` requires both tables to have matching columns
        ───╯
        ");
    }

    // `append` of relations whose columns have incompatible types must also
    // error rather than panic (the catch-all `todo!()` arm).
    #[test]
    fn test_append_incompatible_column_types() {
        assert_snapshot!(crate::tests::compile(
            "from a | select {x = 1} | append (from b | select {x = 1.0})"
        )
        .unwrap_err(), @r"
        Error:
           ╭─[ :1:10 ]
           │
         1 │ from a | select {x = 1} | append (from b | select {x = 1.0})
           │          ───────┬──────
           │                 ╰──────── cannot combine types `int` and `float`
        ───╯
        ");
    }

    #[test]
    fn test_aggregate_positional_arg() {
        // distinct query #292

        assert_yaml_snapshot!(parse_resolve_and_lower("
        from c_invoice
        select invoice_no
        group invoice_no (
            take 1
        )
        ").unwrap(), @"
        def:
          version: ~
          other: {}
        tables:
          - id: 0
            name: ~
            relation:
              kind:
                ExternRef:
                  LocalTable:
                    - c_invoice
              columns:
                - Single: invoice_no
                - Wildcard
        relation:
          kind:
            Pipeline:
              - From:
                  source: 0
                  columns:
                    - - Single: invoice_no
                      - 0
                    - - Wildcard
                      - 1
                  name: c_invoice
                  prefer_cte: true
              - Select:
                  - 0
              - Take:
                  range:
                    start: ~
                    end:
                      kind:
                        Literal:
                          Integer: 1
                      span: ~
                  partition:
                    - 0
                  sort: []
              - Select:
                  - 0
          columns:
            - Single: invoice_no
        ");

        // oops, two arguments #339
        let result = parse_resolve_and_lower(
            "
        from c_invoice
        aggregate average amount
        ",
        );
        assert!(result.is_err());

        // oops, two arguments
        let result = parse_resolve_and_lower(
            "
        from c_invoice
        group issued_at (aggregate average amount)
        ",
        );
        assert!(result.is_err());

        // correct function call
        let ctx = crate::semantic::test::parse_and_resolve(
            "
        from c_invoice
        group issued_at (
            aggregate (average amount)
        )
        ",
        )
        .unwrap();
        let (res, _) = ctx.find_main_rel(&[]).unwrap().clone();
        let expr = res.clone().into_relation_var().unwrap();
        let expr = super::super::test::erase_ids(*expr);

        // Spans from `std.prql` carry source id 0 (`STD_LIB_SOURCE_ID`); user
        // sources start at 1. Filtering them keeps this snapshot stable when the
        // stdlib shifts, without hiding spans from the query under test.
        insta::with_settings!({ filters => vec![(r"\b0:\d+-\d+", "[std]")] }, {
            assert_yaml_snapshot!(expr);
        });
    }

    #[test]
    fn test_transform_sort() {
        assert_yaml_snapshot!(parse_resolve_and_lower("
        from invoices
        sort {issued_at, -amount, +num_of_articles}
        sort issued_at
        sort (-issued_at)
        sort {issued_at}
        sort {-issued_at}
        ").unwrap(), @"
        def:
          version: ~
          other: {}
        tables:
          - id: 0
            name: ~
            relation:
              kind:
                ExternRef:
                  LocalTable:
                    - invoices
              columns:
                - Single: issued_at
                - Single: amount
                - Single: num_of_articles
                - Wildcard
        relation:
          kind:
            Pipeline:
              - From:
                  source: 0
                  columns:
                    - - Single: issued_at
                      - 0
                    - - Single: amount
                      - 1
                    - - Single: num_of_articles
                      - 2
                    - - Wildcard
                      - 3
                  name: invoices
                  prefer_cte: true
              - Sort:
                  - direction: Asc
                    column: 0
                  - direction: Desc
                    column: 1
                  - direction: Asc
                    column: 2
              - Sort:
                  - direction: Asc
                    column: 0
              - Sort:
                  - direction: Desc
                    column: 0
              - Sort:
                  - direction: Asc
                    column: 0
              - Sort:
                  - direction: Desc
                    column: 0
              - Select:
                  - 0
                  - 1
                  - 2
                  - 3
          columns:
            - Single: issued_at
            - Single: amount
            - Single: num_of_articles
            - Wildcard
        ");
    }

    /// Naming a pipeline moves its columns under the new name, next to the
    /// wildcard of its input. The wildcard only covers the input's own columns,
    /// so expanding the relation has to list the derived ones too (#4299).
    #[test]
    fn test_named_pipeline_keeps_derived_columns() {
        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.bigquery
        sales_with_profit = (
            from sales
            derive {profit = sell_price - buy_price}
        )
        join side:left details (this.item_id == that.item_id)
        select !{details.item_id}
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            sell_price - buy_price AS profit
          FROM
            sales
        )
        SELECT
          table_0.*,
          details.* EXCEPT (item_id)
        FROM
          table_0
          LEFT OUTER JOIN details ON table_0.item_id = details.item_id
        ");

        // on the right side of a join
        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.duckdb
        from details
        join x = (from sales | derive {profit = a - b}) (==item_id)
        select !{details.item_id}
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            a - b AS profit
          FROM
            sales
        )
        SELECT
          details.* EXCLUDE (item_id),
          table_0.*
        FROM
          details
          INNER JOIN table_0 ON details.item_id = table_0.item_id
        ");

        assert_snapshot!(crate::tests::compile(r###"
        x = (from sales | derive {profit = a - b})
        group {a} (take 1)
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            a - b AS profit,
            ROW_NUMBER() OVER (
              PARTITION BY
                a) AS _expr_0
          FROM
            sales
        )
        SELECT
          *
        FROM
          table_0
        WHERE
          _expr_0 <= 1
        ");

        assert_snapshot!(crate::tests::compile(r###"
        x = (from sales | derive {profit = a - b})
        select {x.*, z = 1}
        "###).unwrap(), @"
        SELECT
          *,
          a - b AS profit,
          1 AS z
        FROM
          sales
        ");

        // the derived columns move along when the relation is renamed again
        assert_snapshot!(crate::tests::compile(r###"
        x = (from sales | derive {profit = a - b})
        select {y = this}
        derive {z = y.profit + y.c}
        "###).unwrap(), @"
        SELECT
          *,
          a - b AS profit,
          a - b + c AS z
        FROM
          sales
        ");
    }

    /// The columns of a relation that is expanded keep the order of the frame.
    #[test]
    fn test_listed_column_before_wildcard() {
        // the wildcard doesn't repeat `n`
        assert_snapshot!(crate::tests::compile(r###"
        let l = (
          x = (from t | derive {n = c + 1})
          select {n, this.*}
        )
        from l
        filter n > 1
        "###).unwrap(), @"
        WITH
        l AS (
          SELECT
            c + 1 AS n,
            *
          FROM
            t
        )
        SELECT
          *
        FROM
          l
        WHERE
          n > 1
        ");

        assert_snapshot!(crate::tests::compile(r###"
        from t
        join x = (from u | derive {p = d * 2}) (==id)
        select {x.p, x.*}
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            d * 2 AS p
          FROM
            u
        )
        SELECT
          table_0.*
        FROM
          t
          INNER JOIN table_0 ON t.id = table_0.id
        ");
    }

    #[test]
    fn test_listed_column_after_wildcard() {
        assert_snapshot!(crate::tests::compile(r###"
        let l = (
          x = (from t | derive {n = a})
          select {this.*, n}
        )
        from l
        filter n > 10
        "###).unwrap(), @"
        WITH
        l AS (
          SELECT
            *,
            a AS n
          FROM
            t
        )
        SELECT
          *
        FROM
          l
        WHERE
          n > 10
        ");
    }

    #[test]
    fn test_named_pipeline_renamed_beside_join() {
        // `d` comes from another input, but goes by the new name as well
        assert_snapshot!(crate::tests::compile(r###"
        x = (from t | join u (==id) | select {t.*, u.d})
        select {y = this}
        select {y.id, y.d}
        "###).unwrap(), @"
        SELECT
          t.id,
          u.d
        FROM
          t
          INNER JOIN u ON t.id = u.id
        ");
    }

    #[test]
    fn test_named_pipeline_keeps_order() {
        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.duckdb
        x = (from sales | select {p = a * 2, q = 3, this.*})
        join details (==id)
        select !{details.id}
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            a * 2 AS p,
            3 AS q,
            *
          FROM
            sales
        )
        SELECT
          table_0.*,
          details.* EXCLUDE (id)
        FROM
          table_0
          INNER JOIN details ON table_0.id = details.id
        ");

        // `id` is one of the columns that the wildcard covers
        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.duckdb
        x = (from sales | derive {p = a * 2} | group {id} (take 1))
        join details (==id)
        select !{details.id}
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT DISTINCT
            ON (id) *,
            a * 2 AS p
          FROM
            sales
        )
        SELECT
          table_0.*,
          details.* EXCLUDE (id)
        FROM
          table_0
          INNER JOIN details ON table_0.id = details.id
        ");
    }

    /// Only a tuple that holds the relation's wildcard renames the relation.
    #[test]
    fn test_named_tuple_keeps_relation_name() {
        assert_snapshot!(crate::tests::compile(r###"
        x = (from sales | derive {profit = a - b})
        select {!{x.profit}, y = {x.profit}}
        derive {k = x.id}
        "###).unwrap(), @"
        SELECT
          *,
          a - b AS profit,
          id AS k
        FROM
          sales
        ");
    }

    /// A column that only refers to a column of the input is covered by the
    /// input's wildcard, so it isn't listed again. One that overrides it is.
    #[test]
    fn test_named_pipeline_input_columns() {
        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.duckdb
        x = (from sales | group {a} (derive {n = count this}))
        select !{b}
        "###).unwrap(), @"
        SELECT
          * EXCLUDE (b),
          COUNT(*) OVER (
            PARTITION BY
              a) AS n
        FROM
          sales
        ");

        assert_snapshot!(crate::tests::compile(r###"
        prql target:sql.duckdb
        x = (from sales | select !{a} | derive {a = 5})
        select !{b}
        "###).unwrap(), @"
        SELECT
          * EXCLUDE (a, b),
          5 AS a
        FROM
          sales
        ");
    }

    #[test]
    fn test_named_pipeline_that_replaces_a_column() {
        // `x` has a `c` of its own and that of `sales`, but `x.p` is still found
        assert_snapshot!(crate::tests::compile(r###"
        from t
        join x = (from sales | derive {c = c * 3, p = d * 2}) (==id)
        group x.id (aggregate {m = max x.p})
        "###).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            c * 3 AS c,
            d * 2 AS p
          FROM
            sales
        )
        SELECT
          table_0.id,
          MAX(table_0.p) AS m
        FROM
          t
          INNER JOIN table_0 ON t.id = table_0.id
        GROUP BY
          table_0.id
        ");
    }

    #[test]
    fn test_select_same_named_columns_of_two_inputs() {
        let compile = |steps: &str| {
            let query = format!("from t | join u (==id) | select {{t.id, u.id, u.z}} | {steps}");
            crate::tests::compile(&query).unwrap()
        };

        // both columns stay, and their full names refer to them
        assert_snapshot!(compile("select !{u.z}"), @"
        SELECT
          t.id AS _expr_0,
          u.id
        FROM
          t
          INNER JOIN u ON t.id = u.id
        ");
        assert_snapshot!(compile("select {t.id}"), @"
        SELECT
          t.id
        FROM
          t
          INNER JOIN u ON t.id = u.id
        ");
        assert_snapshot!(compile("sort {t.id} | take 2 | filter u.id > 1"), @"
        WITH
        table_0 AS (
          SELECT
            t.id,
            u.id AS _expr_0,
            u.z
          FROM
            t
            INNER JOIN u ON t.id = u.id
          ORDER BY
            t.id
          LIMIT
            2
        )
        SELECT
          id,
          _expr_0,
          z
        FROM
          table_0
        WHERE
          _expr_0 > 1
        ORDER BY
          id
        ");

        // the short name refers to the later one
        assert_snapshot!(compile("filter id > 1"), @"
        SELECT
          t.id AS _expr_0,
          u.id,
          u.z
        FROM
          t
          INNER JOIN u ON t.id = u.id
        WHERE
          u.id > 1
        ");

        // and so does the name in a relation that others read
        assert_snapshot!(crate::tests::compile("
        let j = (from t | join side:left u (==id) | select {t.id, u.id, u.z})
        from j | select {id, z}
        ").unwrap(), @"
        WITH
        j AS (
          SELECT
            t.id AS _expr_0,
            u.id,
            u.z
          FROM
            t
            LEFT OUTER JOIN u ON t.id = u.id
        )
        SELECT
          id,
          z
        FROM
          j
        ");
    }
}
