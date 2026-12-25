//! An AST pass after compilation to PQ.
//!
//! Infers and propagates [SqlTransform::Sort]s through pipelines and assigns
//! human-readable names to CTEs and relation variables.

use std::collections::{HashMap, HashSet};

use itertools::Itertools;

use super::anchor::CidRedirector;
use super::ast::*;
use crate::ir::generic::ColumnSort;
use crate::ir::pl::Ident;
use crate::ir::rq::{CId, RelationColumn, RqFold, TId};
use crate::sql::pq::context::{ColumnDecl, RIId};
use crate::sql::Context;
use crate::Result;

type Sorting = Vec<ColumnSort<CId>>;

pub(super) fn postprocess(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    let query = infer_sorts(query, ctx);

    assign_names(query, ctx)
}

/// Pushes sorts down the pipelines and materializes them only where they are needed.
fn infer_sorts(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    let mut s = SortingInference {
        last_sorting: Vec::new(),
        last_sorting_from_distinct_on: false,
        ctes_sorting: HashMap::new(),
        main_relation: false,
        ctx,
    };

    s.fold_sql_query(query).unwrap()
}

struct SortingInference<'a> {
    last_sorting: Sorting,
    /// True if last_sorting originated from DISTINCT ON (used for row selection).
    ///
    /// Per the PRQL spec, `group` resets the order - any `sort` inside a group
    /// is for internal row selection, not output ordering. This flag tracks such
    /// internal sorting so it doesn't propagate past transforms like `join`.
    last_sorting_from_distinct_on: bool,
    ctes_sorting: HashMap<TId, CteSorting>,
    main_relation: bool,
    ctx: &'a mut Context,
}

impl SortingInference<'_> {
    /// Folds a relation whose order is not retained by the pipeline that uses it.
    fn fold_unordered_rel(&mut self, rel: &mut RelationExpr) -> Result<()> {
        match &mut rel.kind {
            RelationExprKind::Ref(tid) => {
                if let Some(cte) = self.ctes_sorting.get(tid) {
                    let sorting = cte.sorting.clone();
                    self.declare_sorting_columns(&sorting, &rel.riid);
                }
            }
            RelationExprKind::SubQuery(sub) => {
                // as with the main relation, its columns must stay as they are
                let main_relation = std::mem::replace(&mut self.main_relation, true);
                let is_sorted = matches!(sub, SqlRelation::AtomicPipeline(pipeline)
                    if pipeline.iter().any(|t| t.is_sort()));
                *sub = self.fold_sql_relation(sub.clone())?;
                self.main_relation = main_relation;

                let sorting = std::mem::take(&mut self.last_sorting);
                if let (true, SqlRelation::AtomicPipeline(pipeline)) = (is_sorted, sub) {
                    pipeline.push(SqlTransform::Sort(sorting));
                }
            }
        }
        Ok(())
    }

    /// Makes sure that each column which a relation is sorted by has a counterpart in the
    /// instance `riid` of that relation, so the sorting can refer to the instance.
    fn declare_sorting_columns(&mut self, sorting: &Sorting, riid: &RIId) {
        let anchor = &mut self.ctx.anchor;
        for ColumnSort { column, .. } in sorting {
            if anchor.relation_instances[riid]
                .cid_redirects
                .contains_key(column)
            {
                continue;
            }

            let col = RelationColumn::Single(anchor.ensure_column_name(*column).cloned());
            let known = (anchor.relation_instances[riid].original_cids.iter())
                .find(|cid| {
                    matches!(&anchor.column_decls[cid],
                        ColumnDecl::RelationColumn(_, _, c) if *c == col)
                })
                .copied();
            let cid = known.unwrap_or_else(|| {
                let cid = anchor.cid.gen();
                let decl = ColumnDecl::RelationColumn(*riid, cid, col);
                anchor.column_decls.insert(cid, decl);
                anchor.ensure_column_name(cid);
                cid
            });
            let instance = anchor.relation_instances.get_mut(riid).unwrap();
            instance.cid_redirects.insert(*column, cid);
            if known.is_none() {
                instance.hidden_cids.push(cid);
            }
        }
    }
}

#[derive(Debug)]
struct CteSorting {
    sorting: Sorting,
    /// True if the CTE's sorting originated from DISTINCT ON (row selection).
    ///
    /// Per the PRQL spec, `group` resets the order. DISTINCT ON sorting is
    /// internal to the group - it determines which row to keep, not output
    /// ordering. This flag ensures such sorting doesn't leak to outer queries.
    from_distinct_on: bool,
}

impl RqFold for SortingInference<'_> {}

impl PqFold for SortingInference<'_> {
    fn fold_sql_query(&mut self, query: SqlQuery) -> Result<SqlQuery> {
        let mut ctes = Vec::with_capacity(query.ctes.len());

        for cte in query.ctes {
            log::debug!("infer_sorts: {0:?}", cte.tid);

            let cte = self.fold_cte(cte)?;

            // store sorting to be used later in From references
            let sorting = std::mem::take(&mut self.last_sorting);
            log::debug!("--- sorting {sorting:?}");
            let sorting = CteSorting {
                sorting,
                from_distinct_on: self.last_sorting_from_distinct_on,
            };
            self.last_sorting_from_distinct_on = false;
            self.ctes_sorting.insert(cte.tid, sorting);

            ctes.push(cte);
        }

        // fold main_relation
        log::debug!("infer_sorts: main relation");
        self.main_relation = true;
        let mut main_relation = self.fold_sql_relation(query.main_relation)?;
        log::debug!("--== last_sorting {0:?}", self.last_sorting);
        let last_sorting = std::mem::take(&mut self.last_sorting);

        // push a sort at the back of the main pipeline
        if let SqlRelation::AtomicPipeline(pipeline) = &mut main_relation {
            pipeline.push(SqlTransform::Sort(last_sorting));
        }

        Ok(SqlQuery {
            ctes,
            main_relation,
        })
    }
}

impl PqMapper<RelationExpr, RelationExpr, (), ()> for SortingInference<'_> {
    fn fold_rel(&mut self, rel: RelationExpr) -> Result<RelationExpr> {
        Ok(rel)
    }

    fn fold_super(&mut self, sup: ()) -> Result<()> {
        Ok(sup)
    }

    fn fold_sql_transforms(
        &mut self,
        transforms: Vec<SqlTransform<RelationExpr, ()>>,
    ) -> Result<Vec<SqlTransform<RelationExpr, ()>>> {
        let mut sorting = Vec::new();
        // Track whether sorting originated from DISTINCT ON (internal row selection).
        // Per PRQL spec, `group` resets order - internal sorts don't define output order.
        let mut sorting_from_distinct_on = false;

        let mut result = Vec::with_capacity(transforms.len() + 1);

        for mut transform in transforms {
            // the order of these relations isn't used, but the columns are there
            if let SqlTransform::Join { with: rel, .. }
            | SqlTransform::Union { bottom: rel, .. }
            | SqlTransform::Except { bottom: rel, .. }
            | SqlTransform::Intersect { bottom: rel, .. } = &mut transform
            {
                self.fold_unordered_rel(rel)?;
            }

            match transform {
                SqlTransform::From(mut expr) => {
                    match expr.kind {
                        RelationExprKind::Ref(ref tid) => {
                            // infer sorting from referenced pipeline
                            if let Some(cte_sorting) = self.ctes_sorting.get(tid) {
                                sorting.clone_from(&cte_sorting.sorting);
                                sorting_from_distinct_on = cte_sorting.from_distinct_on;
                            } else {
                                sorting.clear();
                                sorting_from_distinct_on = false;
                            };
                        }
                        RelationExprKind::SubQuery(rel) => {
                            let rel = self.fold_sql_relation(rel)?;

                            // infer sorting from sub-query
                            sorting = std::mem::take(&mut self.last_sorting);
                            sorting_from_distinct_on = self.last_sorting_from_distinct_on;

                            expr.kind = RelationExprKind::SubQuery(rel);
                        }
                    }
                    self.declare_sorting_columns(&sorting, &expr.riid);
                    sorting =
                        CidRedirector::redirect_sorts(sorting, &expr.riid, &mut self.ctx.anchor);
                    transform = SqlTransform::From(expr);
                }

                // just store sorting and don't emit Sort
                SqlTransform::Sort(expr) => {
                    sorting.clone_from(&expr);
                    // A new explicit Sort clears the DISTINCT ON flag - this is a
                    // user-requested ordering, not an internal DISTINCT ON sort.
                    sorting_from_distinct_on = false;
                    continue;
                }

                // clear sorting
                SqlTransform::Distinct | SqlTransform::Aggregate { .. } => {
                    sorting.clear();
                    sorting_from_distinct_on = false;
                }

                // Per PRQL spec: `group` resets order, `join` retains left's order.
                // DISTINCT ON sorting is internal to the group (for row selection),
                // so it must not propagate past joins. Explicit user sorts are preserved.
                // See issue #4633.
                SqlTransform::Join { .. } if sorting_from_distinct_on => {
                    sorting.clear();
                    sorting_from_distinct_on = false;
                }

                // emit Sort before Take
                SqlTransform::Take(ref take) => {
                    // For simple takes (no partition), the sort may be embedded in the Take
                    // struct from RQ lowering (sort | take -> Take { sort: [...] }).
                    // Use the embedded sort if present, otherwise use accumulated sorting.
                    //
                    // Invariant: For simple takes, only one of take.sort or sorting should
                    // be non-empty, never both. RQ lowering merges `sort | take` into a
                    // single Take with embedded sort, while explicit SqlTransform::Sort
                    // only appears when sort is not immediately followed by take.
                    let sort_to_emit = if take.partition.is_empty() && !take.sort.is_empty() {
                        take.sort.clone()
                    } else {
                        sorting.clone()
                    };
                    result.push(SqlTransform::Sort(sort_to_emit));
                }

                SqlTransform::DistinctOn(_) => {
                    // DISTINCT ON uses sorting for row selection within the group.
                    // Mark it so this internal sorting doesn't leak to outer queries.
                    // Note: ROW_NUMBER (used for take > 1 or non-Postgres) doesn't have
                    // this issue because its sorting is embedded in the window function.
                    sorting_from_distinct_on = true;
                    result.push(SqlTransform::Sort(sorting.clone()));
                }

                // Rows of the bottom relation have only the columns of the SELECT,
                // so the result cannot be ordered by anything else.
                SqlTransform::Union { .. }
                | SqlTransform::Except { .. }
                | SqlTransform::Intersect { .. } => {
                    let select = result
                        .iter()
                        .find_map(|t| t.as_select())
                        .expect("a set operation to follow a SELECT");
                    let visible = (sorting.iter())
                        .take_while(|s| select.contains(&s.column))
                        .count();
                    sorting.truncate(visible);
                }
                _ => {}
            }
            result.push(transform)
        }
        log::debug!("-- relation sorting {sorting:?}");

        if !self.main_relation {
            // if this is a CTE, make sure that its SELECT includes the
            // columns from the sort
            let select = result.iter_mut().find_map(|x| x.as_select_mut()).unwrap();
            for column_sort in &sorting {
                let cid = column_sort.column;
                let is_selected = select.contains(&cid);
                if !is_selected {
                    log::debug!("adding {cid:?} to {select:?}");
                    let anchor = &mut self.ctx.anchor;
                    let name = anchor.ensure_column_name(cid).cloned();
                    let is_taken = select.iter().any(|c| {
                        let named = anchor.ensure_column_name(*c);
                        named.is_some() && named == name.as_ref()
                    });
                    if is_taken {
                        let name = anchor.col_name.gen();
                        anchor.column_names.insert(cid, name);
                    }
                    select.push(cid);
                }
            }
        }

        // remember sorting for this pipeline
        self.last_sorting = sorting;
        self.last_sorting_from_distinct_on = sorting_from_distinct_on;

        Ok(result)
    }
}

/// Makes sure all relation instances have assigned names. Tries to infer from table references.
fn assign_names(query: SqlQuery, ctx: &mut Context) -> SqlQuery {
    // generate CTE names, make sure they don't clash
    let decls = ctx.anchor.table_decls.values_mut();
    let mut names = HashSet::new();
    for decl in decls.sorted_by_key(|d| d.id.get()) {
        while decl.name.is_none() || names.contains(decl.name.as_ref().unwrap()) {
            decl.name = Some(Ident::from_name(ctx.anchor.table_name.gen()));
        }
        names.insert(decl.name.clone().unwrap());
    }

    // generate relation variable names
    RelVarNameAssigner {
        ctx,
        relation_instance_names: Default::default(),
    }
    .fold_sql_query(query)
    .unwrap()
}

struct RelVarNameAssigner<'a> {
    relation_instance_names: HashSet<String>,

    ctx: &'a mut Context,
}

impl RqFold for RelVarNameAssigner<'_> {}

impl PqFold for RelVarNameAssigner<'_> {
    fn fold_sql_relation(&mut self, relation: SqlRelation) -> Result<SqlRelation> {
        // only fold AtomicPipelines
        Ok(match relation {
            SqlRelation::AtomicPipeline(pipeline) => {
                // save outer names, so they are not affected by the inner pipeline
                // (this matters for loop, where you have nested pipelines)
                let outer_names = std::mem::take(&mut self.relation_instance_names);

                let res = self.fold_sql_transforms(pipeline)?;

                self.relation_instance_names = outer_names;
                SqlRelation::AtomicPipeline(res)
            }
            _ => relation,
        })
    }
}

impl PqMapper<RelationExpr, RelationExpr, (), ()> for RelVarNameAssigner<'_> {
    fn fold_rel(&mut self, mut rel: RelationExpr) -> Result<RelationExpr> {
        // normal fold
        rel.kind = match rel.kind {
            RelationExprKind::Ref(tid) => RelationExprKind::Ref(tid),
            RelationExprKind::SubQuery(sub) => {
                RelationExprKind::SubQuery(self.fold_sql_relation(sub)?)
            }
        };

        // make sure that table_ref has a name
        let riid = &rel.riid;
        let instance = self.ctx.anchor.relation_instances.get_mut(riid).unwrap();
        let name = &mut instance.table_ref.name;

        if name.is_none() {
            // it does not

            // infer from table name
            *name = match &rel.kind {
                RelationExprKind::Ref(tid) => {
                    let table_decl = &self.ctx.anchor.table_decls[tid];
                    table_decl.name.as_ref().map(|i| i.name.clone())
                }
                _ => None,
            };
        }

        // make sure it is not already present in current query
        while name
            .as_ref()
            .is_none_or(|n| self.relation_instance_names.contains(n))
        {
            *name = Some(self.ctx.anchor.table_name.gen());
        }

        // mark name as used
        self.relation_instance_names.insert(name.clone().unwrap());

        Ok(rel)
    }

    fn fold_super(&mut self, sup: ()) -> Result<()> {
        Ok(sup)
    }
}
