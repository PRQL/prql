use std::collections::HashMap;

use crate::ir::pl::{
    fold_column_sorts, fold_transform_kind, ColumnSort, Expr, ExprKind, PlFold, TransformCall,
    TransformKind, WindowFrame,
};
use crate::Result;

/// Flattens group and window [TransformCall]s into a single pipeline.
/// Sets partition, window and sort of [TransformCall].
#[derive(Default, Debug)]
pub struct Flattener {
    /// Sort affects downstream transforms in a pipeline.
    /// Because transform pipelines are represented by nested [TransformCall]s,
    /// affected transforms are all ancestor nodes of sort [TransformCall].
    /// This means that this field has to be set after folding inner table,
    /// so it's passed to parent call of `fold_transform_call`
    sort: Vec<ColumnSort>,

    sort_undone: bool,

    /// Group affects transforms in it's inner pipeline.
    /// This means that this field has to be set before folding inner pipeline,
    /// and restored to the enclosing partition after the folding.
    partition: Option<Box<Expr>>,

    /// Window affects transforms in it's inner pipeline.
    /// This means that this field has to be set before folding inner pipeline,
    /// and restored to the enclosing frame after the folding.
    window: WindowFrame,

    /// Window and group contain Closures in their inner pipelines.
    /// These closures have form similar to this function:
    /// ```prql
    /// let closure = tbl_chunk -> (derive ... (sort ... (tbl_chunk)))
    /// ```
    /// To flatten a window or group, we need to replace group/window transform
    /// with their closure's body and replace `tbl_chunk` with pipeline
    /// preceding the group/window transform.
    ///
    /// That's what `replace_map` is for.
    replace_map: HashMap<usize, Expr>,
}

impl Flattener {
    pub fn fold(expr: Expr) -> Expr {
        let mut f = Flattener::default();
        f.fold_expr(expr).unwrap()
    }
}

impl PlFold for Flattener {
    fn fold_expr(&mut self, mut expr: Expr) -> Result<Expr> {
        if let Some(target) = &expr.target_id {
            if let Some(replacement) = self.replace_map.remove(target) {
                return Ok(replacement);
            }
        }

        expr.kind = match expr.kind {
            ExprKind::TransformCall(t) => {
                log::debug!("flattening {}", (*t.kind).as_ref());

                let (input, kind) = match *t.kind {
                    TransformKind::Sort { by } => {
                        // fold
                        let by = fold_column_sorts(self, by)?;
                        let input = self.fold_expr(*t.input)?;

                        self.sort.clone_from(&by);

                        if self.sort_undone {
                            return Ok(input);
                        } else {
                            (input, TransformKind::Sort { by })
                        }
                    }
                    TransformKind::Group { by, pipeline } => {
                        let sort_undone = self.sort_undone;
                        // Only reset the order if there's an actual partition. An
                        // empty group {} keeps the order (#5100), both for the final
                        // query and for window functions inside and after it.
                        let keeps_order =
                            matches!(by.kind, ExprKind::Tuple(ref fields) if fields.is_empty());
                        if !keeps_order {
                            self.sort_undone = true;
                        }

                        let input = self.fold_expr(*t.input)?;
                        let input_id = input.id;

                        let pipeline = pipeline.kind.into_func().unwrap();

                        let table_param = &pipeline.params[0];
                        let param_id = table_param.name.parse::<usize>().unwrap();

                        self.replace_map.insert(param_id, input);
                        // A nested group partitions each of the outer group's
                        // partitions further. Restore the outer partition
                        // afterwards, for the rest of the outer pipeline.
                        let prev_partition = self.partition.clone();
                        self.partition = Some(match &prev_partition {
                            Some(outer) => {
                                Box::new(Expr::new(ExprKind::Tuple(vec![*outer.clone(), *by])))
                            }
                            None => by,
                        });
                        if !keeps_order {
                            self.sort.clear();
                        }

                        let pipeline = self.fold_expr(*pipeline.body)?;

                        self.replace_map.remove(&param_id);
                        let partition = std::mem::replace(&mut self.partition, prev_partition);
                        if !keeps_order {
                            self.sort.clear();
                        }
                        self.sort_undone = sort_undone;

                        if pipeline.id != input_id {
                            return Ok(Expr {
                                ty: expr.ty,
                                lineage: expr.lineage,
                                ..pipeline
                            });
                        }

                        // No transform of the group's pipeline survived (e.g. a lone sort
                        // was dropped), so the body folded back to the group's input and
                        // nothing carries the partition. The `by` columns would then never
                        // be lowered, yet the group's lineage — and every later transform —
                        // references them. Keep them declared with an empty derive that
                        // carries the partition.
                        expr.kind = ExprKind::TransformCall(TransformCall {
                            input: Box::new(pipeline),
                            kind: Box::new(TransformKind::Derive {
                                assigns: Box::new(Expr::new(ExprKind::Tuple(vec![]))),
                            }),
                            partition,
                            frame: self.window.clone(),
                            sort: vec![],
                        });
                        return Ok(expr);
                    }
                    TransformKind::Window {
                        kind,
                        range,
                        pipeline,
                    } => {
                        let tbl = self.fold_expr(*t.input)?;
                        let pipeline = pipeline.kind.into_func().unwrap();

                        let table_param = &pipeline.params[0];
                        let param_id = table_param.name.parse::<usize>().unwrap();

                        self.replace_map.insert(param_id, tbl);
                        // Restore the enclosing frame afterwards, so a nested
                        // `window` doesn't reset the outer one.
                        let prev_window =
                            std::mem::replace(&mut self.window, WindowFrame { kind, range });

                        let pipeline = self.fold_expr(*pipeline.body)?;

                        self.window = prev_window;
                        self.replace_map.remove(&param_id);

                        return Ok(Expr {
                            ty: expr.ty,
                            lineage: expr.lineage,
                            ..pipeline
                        });
                    }
                    kind => {
                        let input = self.fold_expr(*t.input)?;

                        // The relation of a join or append is a pipeline of its own, so
                        // the partition, frame and sort of the outer pipeline don't
                        // apply to it, nor its own to the outer pipeline. Per the PRQL
                        // spec, a join retains the order of the left (input) side.
                        let kind = if matches!(
                            kind,
                            TransformKind::Join { .. } | TransformKind::Append(_)
                        ) {
                            let partition = self.partition.take();
                            let window = std::mem::take(&mut self.window);
                            let sort = std::mem::take(&mut self.sort);

                            let kind = fold_transform_kind(self, kind)?;

                            self.partition = partition;
                            self.window = window;
                            self.sort = sort;
                            kind
                        } else {
                            fold_transform_kind(self, kind)?
                        };

                        (input, kind)
                    }
                };

                // In case we're appending or joining another pipeline, we do not want to apply the
                // sub-pipeline's sort, as it may result in column lookup errors. Without this, we
                // would try to join on `album_id` in the outer pipeline of the following query, but
                // the column does not exist
                //
                // from artists
                // join side:left (
                //   from albums
                //   sort {`album_id`}
                //   derive {`album_name` = `name`}
                //   select {`artist_id`, `album_name`}
                // ) (this.id == that.artist_id)
                let sort = if matches!(kind, TransformKind::Join { .. } | TransformKind::Append(_))
                {
                    vec![]
                } else {
                    self.sort.clone()
                };

                // An aggregate leaves one row per partition, so the earlier order
                // doesn't carry past it; its sort columns may not even exist anymore.
                if matches!(kind, TransformKind::Aggregate { .. }) {
                    self.sort.clear();
                }

                ExprKind::TransformCall(TransformCall {
                    input: Box::new(input),
                    kind: Box::new(kind),
                    partition: self.partition.clone(),
                    frame: self.window.clone(),
                    sort,
                })
            }
            kind => self.fold_expr_kind(kind)?,
        };
        Ok(expr)
    }
}

#[cfg(test)]
mod tests {
    use insta::assert_snapshot;

    #[test]
    fn test_nested_window_restores_outer_frame() {
        // `c` is computed after the inner `window` closes, so it should use the
        // outer `rows:0..1` frame rather than an unbounded one.
        let query = r#"
        from t
        window rows:0..1 (
          window rows:-3..0 (derive {a = sum b})
          derive {c = sum d}
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          SUM(b) OVER (ROWS BETWEEN 3 PRECEDING AND CURRENT ROW) AS a,
          SUM(d) OVER (
            ROWS BETWEEN CURRENT ROW
            AND 1 FOLLOWING
          ) AS c
        FROM
          t
        ");
    }

    #[test]
    fn test_empty_group_keeps_sort_for_windows() {
        // `group {}` keeps the earlier order, so window functions inside and
        // after it are ordered by `x`, matching the final `ORDER BY` (#6588).
        let query = r#"
        from t
        sort x
        group {} (derive {q = row_number this})
        derive {r = row_number this}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          ROW_NUMBER() OVER (
            ORDER BY
              x) AS q,
          ROW_NUMBER() OVER (
            ORDER BY
              x) AS r
        FROM
          t
        ORDER BY
          x
        ");

        // A sort inside `group {}` carries on after it.
        let query = r#"
        from t
        group {} (sort y)
        derive {r = row_number this}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          ROW_NUMBER() OVER (
            ORDER BY
              y) AS r
        FROM
          t
        ORDER BY
          y
        ");

        // A non-empty partition still resets the order.
        let query = r#"
        from t
        sort x
        group {a} (derive {q = row_number this})
        derive {r = row_number this}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          ROW_NUMBER() OVER (
            PARTITION BY
              a) AS q,
          ROW_NUMBER() OVER () AS r
        FROM
          t
        ");
    }

    #[test]
    fn test_aggregate_drops_sort_for_windows() {
        // The aggregate removes `x`, so later window functions can't order by it.
        let query = r#"
        from t
        sort x
        group {} (aggregate {c = count this})
        derive {r = row_number this}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            COUNT(*) AS c
          FROM
            t
        )
        SELECT
          c,
          ROW_NUMBER() OVER () AS r
        FROM
          table_0
        ");

        let query = r#"
        from t
        sort x
        aggregate {c = count this}
        derive {r = row_number this}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            COUNT(*) AS c
          FROM
            t
        )
        SELECT
          c,
          ROW_NUMBER() OVER () AS r
        FROM
          table_0
        ");
    }

    #[test]
    fn test_nested_group_aggregate() {
        // https://github.com/PRQL/prql/issues/3870
        let query = r#"
        from inv = invoices
        join item = invoice_items (==invoice_id)
        group {inv.billing_city} (
          group {item.name} (
            aggregate {ct1 = count inv.name}
          )
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          inv.billing_city,
          item.name,
          COUNT(*) AS ct1
        FROM
          invoices AS inv
          INNER JOIN invoice_items AS item ON inv.invoice_id = item.invoice_id
        GROUP BY
          inv.billing_city,
          item.name
        ");
    }

    #[test]
    fn test_nested_group_take() {
        // https://github.com/PRQL/prql/issues/4137
        let query = r#"
        from df = [
          {a = 1, b = 3},
          {a = 9, b = 4},
          {a = 1, b = 3},
          {a = 2, b = 3},
        ]
        group a (
          group df.* (
            take 1
          )
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            1 AS a,
            3 AS b
          UNION ALL
          SELECT
            9 AS a,
            4 AS b
          UNION ALL
          SELECT
            1 AS a,
            3 AS b
          UNION ALL
          SELECT
            2 AS a,
            3 AS b
        )
        SELECT DISTINCT
          a,
          b
        FROM
          table_0
        ");
    }

    #[test]
    fn test_nested_group_restores_outer_partition() {
        // `y` is partitioned by both keys, and `z`, computed after the inner
        // `group` closes, by the outer key alone.
        let query = r#"
        from t
        group a (
          group b (derive {y = sum d})
          derive {z = sum d}
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *,
          SUM(d) OVER (
            PARTITION BY
              a, b) AS y,
          SUM(d) OVER (
            PARTITION BY
              a) AS z
        FROM
          t
        ");

        // An aggregate of an aggregate.
        let query = r#"
        from t
        group a (
          group b (aggregate {n = sum d})
          aggregate {m = max n}
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            a,
            COALESCE(SUM(d), 0) AS _expr_0
          FROM
            t
          GROUP BY
            a,
            b
        )
        SELECT
          a,
          MAX(_expr_0) AS m
        FROM
          table_0
        GROUP BY
          a
        ");

        // The inner group's sort is dropped, but its key is still lowered.
        let query = r#"
        from t
        group a (group b (sort c))
        take 1
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        SELECT
          *
        FROM
          t
        LIMIT
          1
        ");
    }

    #[test]
    fn test_joined_relation_is_independent() {
        // The outer sort doesn't order the joined relation.
        let query = r#"
        from t
        sort c
        join (from u | take 1) (==a)
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *
          FROM
            u
          LIMIT
            1
        )
        SELECT
          t.*,
          table_0.*
        FROM
          t
          INNER JOIN table_0 ON t.a = table_0.a
        ORDER BY
          t.c
        ");

        // Nor does the outer window frame apply to it.
        let query = r#"
        from t
        window rolling:2 (
          join (from u | derive {r = sum e}) (==a)
          derive {s = sum t.d}
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            *,
            SUM(e) OVER () AS r
          FROM
            u
        )
        SELECT
          t.*,
          table_0.*,
          SUM(t.d) OVER (ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s
        FROM
          t
          INNER JOIN table_0 ON t.a = table_0.a
        ");

        // Nor does the outer partition, with or without a group of its own.
        let query = r#"
        from t
        group a (
          take 5
          join (from u | aggregate {m = max e}) true
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_2 AS (
          SELECT
            *,
            ROW_NUMBER() OVER (
              PARTITION BY
                a) AS _expr_0
          FROM
            t
        ),
        table_1 AS (
          SELECT
            *
          FROM
            table_2
          WHERE
            _expr_0 <= 5
        ),
        table_0 AS (
          SELECT
            MAX(e) AS m
          FROM
            u
        )
        SELECT
          table_1.*,
          table_0.m
        FROM
          table_1
          INNER JOIN table_0 ON true
        ");

        let query = r#"
        from t
        group a (
          take 5
          join (from u | group b (aggregate {m = max e})) (==b)
        )
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        table_2 AS (
          SELECT
            *,
            ROW_NUMBER() OVER (
              PARTITION BY
                a) AS _expr_0
          FROM
            t
        ),
        table_1 AS (
          SELECT
            *
          FROM
            table_2
          WHERE
            _expr_0 <= 5
        ),
        table_0 AS (
          SELECT
            b,
            MAX(e) AS m
          FROM
            u
          GROUP BY
            b
        )
        SELECT
          table_1.*,
          table_0.b,
          table_0.m
        FROM
          table_1
          INNER JOIN table_0 ON table_1.b = table_0.b
        ");
    }
}
