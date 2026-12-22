use crate::ir::decl::RootModule;
use crate::utils::IdGenerator;

mod expr;
mod flatten;
mod functions;
mod inference;
mod names;
mod static_eval;
mod stmt;
mod transforms;
mod types;

/// Can fold (walk) over AST and for each function call or variable find what they are referencing.
pub struct Resolver<'a> {
    root_mod: &'a mut RootModule,

    current_module_path: Vec<String>,

    default_namespace: Option<String>,

    /// Set while resolving the name of a function call, so an ident that
    /// refers to a function resolves to the function itself rather than being
    /// folded as an expression.
    in_func_call_name: bool,

    /// Set while resolving the name of a pipeline step's call (`select x` in
    /// `from t | select x`). The next `fold_expr` takes it, so it applies to
    /// that call alone and not to its arguments.
    in_pipeline_step: bool,

    /// Aliases declared by the tuples currently being resolved, innermost last.
    ///
    /// Tuple fields are resolved one at a time and each alias is inserted into
    /// the `this` frame so later fields can reference it (`{b = a + 1, c = b * 2}`).
    /// A `this.*` in a later field must not pick those up — the wildcard means the
    /// columns of the relation entering the transform, not the ones this tuple is
    /// in the middle of defining.
    ///
    /// A field that fails to resolve leaves its entry on the stack, since the
    /// first error aborts the whole resolve and drops the resolver.
    in_flight_tuple_aliases: Vec<Vec<String>>,

    pub id: IdGenerator<usize>,
}

impl Resolver<'_> {
    pub fn new(root_mod: &mut RootModule) -> Resolver<'_> {
        Resolver {
            root_mod,
            current_module_path: Vec::new(),
            default_namespace: None,
            in_func_call_name: false,
            in_pipeline_step: false,
            in_flight_tuple_aliases: Vec::new(),
            id: IdGenerator::new(),
        }
    }
}

#[cfg(test)]
pub(super) mod test {
    use insta::{assert_snapshot, assert_yaml_snapshot};
    use itertools::Itertools;

    use crate::ir::pl::{Expr, Lineage, PlFold};
    use crate::{Errors, Result};

    pub fn erase_ids(expr: Expr) -> Expr {
        IdEraser {}.fold_expr(expr).unwrap()
    }

    struct IdEraser {}

    impl PlFold for IdEraser {
        fn fold_expr(&mut self, mut expr: Expr) -> Result<Expr> {
            expr.kind = self.fold_expr_kind(expr.kind)?;
            expr.id = None;
            expr.target_id = None;
            Ok(expr)
        }
    }

    fn parse_and_resolve(query: &str) -> Result<Expr, Errors> {
        let ctx = crate::semantic::test::parse_and_resolve(query)?;
        let (main, _) = ctx.find_main_rel(&[]).unwrap();
        Ok(*main.clone().into_relation_var().unwrap())
    }

    fn resolve_lineage(query: &str) -> Result<Lineage, Errors> {
        Ok(parse_and_resolve(query)?.lineage.unwrap())
    }

    fn resolve_derive(query: &str) -> Result<Vec<Expr>, Errors> {
        let expr = parse_and_resolve(query)?;
        let derive = expr.kind.into_transform_call().unwrap();
        let exprs = derive
            .kind
            .into_derive()
            .unwrap_or_else(|e| panic!("Failed to convert `{e:?}`"))
            .kind
            .into_tuple()
            .unwrap_or_else(|e| panic!("Failed to convert `{e:?}`"));

        let exprs = IdEraser {}.fold_exprs(exprs).unwrap();
        Ok(exprs)
    }

    #[test]
    fn test_variables_1() {
        assert_yaml_snapshot!(resolve_derive(
            r#"
            from employees
            derive {
                gross_salary = salary + payroll_tax,
                gross_cost =   gross_salary + benefits_cost
            }
            "#
        )
        .unwrap());
    }

    #[test]
    fn test_non_existent_function() {
        let err = parse_and_resolve(r#"from mytable | filter (myfunc col1)"#).unwrap_err();
        insta::assert_snapshot!(err.0[0].reason.to_string(), @"expected a function, but found `this.mytable.myfunc`");
    }

    #[test]
    fn test_functions_1() {
        assert_yaml_snapshot!(resolve_derive(
            r#"
            let subtract = a b -> a - b

            from employees
            derive {
                net_salary = subtract gross_salary tax
            }
            "#
        )
        .unwrap());
    }

    #[test]
    fn test_functions_nested() {
        assert_yaml_snapshot!(resolve_derive(
            r#"
            let lag_day = x -> s"lag_day_todo({x})"
            let ret = x dividend_return ->  x / (lag_day x) - 1 + dividend_return

            from a
            derive (ret b c)
            "#
        )
        .unwrap());
    }

    #[test]
    fn test_functions_pipeline() {
        // Spans from `std.prql` carry source id 0 (`STD_LIB_SOURCE_ID`); user
        // sources start at 1. Filtering them keeps this snapshot stable when the
        // stdlib shifts, without hiding spans from the query under test.
        insta::with_settings!({ filters => vec![(r"\b0:\d+-\d+", "[std]")] }, {
            assert_yaml_snapshot!(resolve_derive(
                r#"
            from a
            derive one = (foo | sum)
            "#
            )
            .unwrap());

            assert_yaml_snapshot!(resolve_derive(
                r#"
            let plus_one = x -> x + 1
            let plus = x y -> x + y

            from a
            derive {b = (sum foo | plus_one | plus 2)}
            "#
            )
            .unwrap());
        });
    }
    #[test]
    fn test_named_args() {
        assert_yaml_snapshot!(resolve_derive(
            r#"
            let add_one = x to:1 -> x + to

            from foo_table
            derive {
                added = add_one bar to:3,
                added_default = add_one bar
            }
            "#
        )
        .unwrap());
    }

    #[test]
    fn test_frames_and_names() {
        assert_yaml_snapshot!(resolve_lineage(
            r#"
            from orders
            select {customer_no, gross, tax, gross - tax}
            take 20
            "#
        )
        .unwrap());

        assert_yaml_snapshot!(resolve_lineage(
            r#"
            from table_1
            join customers (==customer_no)
            "#
        )
        .unwrap());

        assert_yaml_snapshot!(resolve_lineage(
            r#"
            from e = employees
            join salaries (==emp_no)
            group {e.emp_no, e.gender} (
                aggregate {
                    emp_salary = average salaries.salary
                }
            )
            "#
        )
        .unwrap());
    }

    // Helper function to verify basic lineage structure after append
    fn verify_append_lineage_basics(
        final_lineage: &crate::ir::pl::Lineage,
        expected_inputs: &[&str],
    ) {
        let input_names: Vec<&str> = final_lineage
            .inputs
            .iter()
            .map(|i| i.name.as_str())
            .collect();

        for expected_input in expected_inputs {
            assert!(input_names.contains(expected_input));
            assert!(final_lineage.find_input_by_name(expected_input).is_some());
        }

        assert!(!final_lineage.columns.is_empty());
        for col in &final_lineage.columns {
            match col {
                crate::ir::pl::LineageColumn::Single {
                    name, target_id, ..
                } => {
                    assert!(target_id > &0);
                    assert!(name.is_some());
                }
                crate::ir::pl::LineageColumn::All { .. } => {}
            }
        }
    }

    // Helper function to find source frames by input name
    fn find_source_frames<'a>(
        fc: &'a crate::semantic::reporting::FrameCollector,
        top_input_name: &str,
        bottom_input_name: &str,
    ) -> (
        Option<&'a crate::ir::pl::Lineage>,
        Option<&'a crate::ir::pl::Lineage>,
    ) {
        let mut top_frame = None;
        let mut bottom_frame = None;

        for (_span, frame) in &fc.frames {
            if frame.inputs.len() == 1 {
                let input_name = &frame.inputs[0].name;
                if input_name == top_input_name && top_frame.is_none() {
                    top_frame = Some(frame);
                } else if input_name == bottom_input_name && bottom_frame.is_none() {
                    bottom_frame = Some(frame);
                }
            }
        }

        (top_frame, bottom_frame)
    }

    // Helper function to verify column-level lineage for Single columns
    fn verify_single_column_lineage(
        final_lineage: &crate::ir::pl::Lineage,
        fc: &crate::semantic::reporting::FrameCollector,
        top_frame: &crate::ir::pl::Lineage,
        bottom_frame: &crate::ir::pl::Lineage,
    ) {
        assert_eq!(final_lineage.columns.len(), top_frame.columns.len());
        assert_eq!(final_lineage.columns.len(), bottom_frame.columns.len());

        for ((union_col, top_col), bottom_col) in final_lineage
            .columns
            .iter()
            .zip(top_frame.columns.iter())
            .zip(bottom_frame.columns.iter())
        {
            if let (
                crate::ir::pl::LineageColumn::Single { .. },
                crate::ir::pl::LineageColumn::Single {
                    name: top_name,
                    target_id: top_target_id,
                    ..
                },
                crate::ir::pl::LineageColumn::Single {
                    name: bottom_name,
                    target_id: bottom_target_id,
                    ..
                },
            ) = (union_col, top_col, bottom_col)
            {
                if let (Some(top_name), Some(bottom_name)) = (top_name, bottom_name) {
                    assert_eq!(top_name.name, bottom_name.name);
                }

                assert!(fc.nodes.iter().any(|n| n.id == *top_target_id));
                assert!(fc.nodes.iter().any(|n| n.id == *bottom_target_id));
            }
        }

        for col in &final_lineage.columns {
            if let crate::ir::pl::LineageColumn::Single { target_id, .. } = col {
                assert!(fc.nodes.iter().any(|n| n.id == *target_id));
            }
        }
    }

    // Helper function to verify expression graph contains all expected nodes
    fn verify_expression_graph_nodes(
        fc: &crate::semantic::reporting::FrameCollector,
        final_lineage: &crate::ir::pl::Lineage,
        top_frame: &crate::ir::pl::Lineage,
        bottom_frame: &crate::ir::pl::Lineage,
    ) {
        for input in &final_lineage.inputs {
            assert!(fc.nodes.iter().any(|n| n.id == input.id));
        }

        let top_col_target_ids: Vec<usize> = top_frame
            .columns
            .iter()
            .filter_map(|c| match c {
                crate::ir::pl::LineageColumn::Single { target_id, .. } => Some(*target_id),
                _ => None,
            })
            .collect();

        let bottom_col_target_ids: Vec<usize> = bottom_frame
            .columns
            .iter()
            .filter_map(|c| match c {
                crate::ir::pl::LineageColumn::Single { target_id, .. } => Some(*target_id),
                _ => None,
            })
            .collect();

        for target_id in &top_col_target_ids {
            assert!(fc.nodes.iter().any(|n| n.id == *target_id));
        }

        for target_id in &bottom_col_target_ids {
            assert!(fc.nodes.iter().any(|n| n.id == *target_id));
        }
    }

    #[test]
    fn test_append_union_different_tables() {
        // This test verifies that lineage tracking for append/union operations
        // correctly tracks inputs from both tables and shows column-level lineage.
        use crate::internal::pl_to_lineage;

        let query = r#"
        from employees
        select { name, salary }
        append (
            from managers
            select { name, salary }
        )
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        assert_yaml_snapshot!(final_lineage);

        verify_append_lineage_basics(final_lineage, &["employees", "managers"]);

        let (top_frame, bottom_frame) = find_source_frames(&fc, "employees", "managers");
        let top_frame = top_frame.unwrap();
        let bottom_frame = bottom_frame.unwrap();

        verify_single_column_lineage(final_lineage, &fc, top_frame, bottom_frame);

        let employees_input = final_lineage.find_input_by_name("employees").unwrap();
        let managers_input = final_lineage.find_input_by_name("managers").unwrap();

        assert!(final_lineage
            .inputs
            .iter()
            .any(|inp| inp.id == employees_input.id));
        assert!(final_lineage
            .inputs
            .iter()
            .any(|inp| inp.id == managers_input.id));

        verify_expression_graph_nodes(&fc, final_lineage, top_frame, bottom_frame);
    }

    #[test]
    fn test_append_union_same_table_with_exclude() {
        // This test attempts to exercise the All columns path by unioning
        // the same table with itself using select with exclude.
        use crate::internal::pl_to_lineage;

        let query = r#"
        from employees
        select !{name}
        append (
            from employees
            select !{salary}
        )
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        verify_append_lineage_basics(final_lineage, &["employees"]);
    }

    #[test]
    fn test_append_union_all_columns_same_input() {
        // Appending two relations whose `All` columns come from the same input
        // merges their except sets.
        use crate::ir::pl::{
            Expr, ExprKind, Lineage, LineageColumn, LineageInput, TransformCall, TransformKind,
        };
        use std::collections::HashSet;

        let input = LineageInput {
            id: 100,
            name: "employees".to_string(),
            table: crate::ir::pl::Ident {
                path: vec!["default_db".to_string()],
                name: "employees".to_string(),
            },
        };

        let mut top_lineage = Lineage::default();
        top_lineage.inputs.push(input.clone());
        top_lineage.columns.push(LineageColumn::All {
            input_id: 100,
            except: {
                let mut set = HashSet::new();
                set.insert("name".to_string());
                set
            },
        });

        let mut bottom_lineage = Lineage::default();
        bottom_lineage.inputs.push(input.clone());
        bottom_lineage.columns.push(LineageColumn::All {
            input_id: 100,
            except: {
                let mut set = HashSet::new();
                set.insert("salary".to_string());
                set
            },
        });

        let mut top_expr = Expr::new(ExprKind::Ident(crate::ir::pl::Ident::from_name("top")));
        top_expr.lineage = Some(top_lineage);

        let mut bottom_expr = Expr::new(ExprKind::Ident(crate::ir::pl::Ident::from_name("bottom")));
        bottom_expr.lineage = Some(bottom_lineage);

        let transform_call = TransformCall {
            kind: Box::new(TransformKind::Append(Box::new(bottom_expr))),
            input: Box::new(top_expr),
            partition: None,
            frame: crate::ir::pl::WindowFrame::default(),
            sort: Vec::new(),
        };

        let result = transform_call.infer_lineage().unwrap();

        match &result.columns[0] {
            LineageColumn::All { input_id, except } => {
                assert_eq!(*input_id, 100);
                assert!(except.contains("name"));
                assert!(except.contains("salary"));
            }
            _ => panic!("Expected All column"),
        }
    }

    #[test]
    fn test_cte_lineage_traces_to_source_table() {
        // This test verifies that simple CTEs trace lineage back to
        // the underlying source table instead of showing the CTE name.
        use crate::internal::pl_to_lineage;

        let query = r#"
        let employees_usa = (from employees | filter country == "USA")
        from employees_usa
        select {name, salary}
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        assert_eq!(
            final_lineage.inputs.len(),
            1,
            "Simple CTE should have 1 input, got {:?}",
            final_lineage.inputs
        );

        let input = &final_lineage.inputs[0];
        assert_eq!(
            input.name, "employees_usa",
            "Input name should be the CTE alias"
        );
        assert_eq!(
            input.table.name, "employees",
            "Table should trace back to source table 'employees', got {:?}",
            input.table
        );
    }

    #[test]
    fn test_direct_table_lineage_uses_table_itself() {
        // This test verifies that direct table references (non-CTEs)
        // use the table itself as the lineage input, exercising the
        // fallback path in lineage_of_table_decl.
        use crate::internal::pl_to_lineage;

        let query = r#"
        from employees
        select {name, salary}
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        assert_eq!(
            final_lineage.inputs.len(),
            1,
            "Direct table should have 1 input"
        );

        let input = &final_lineage.inputs[0];
        assert_eq!(
            input.table.name, "employees",
            "Table should be 'employees' directly"
        );
    }

    #[test]
    fn test_cte_lineage_with_union_traces_to_all_source_tables() {
        // This test verifies that CTEs with UNIONs trace lineage
        // back to ALL underlying source tables.
        use crate::internal::pl_to_lineage;

        let query = r#"
        let combined = (
            from employees
            select {name, dept}
            append (
                from contractors
                select {name, dept}
            )
        )
        from combined
        select {name}
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        // Should have inputs from both employees and contractors
        assert_eq!(
            final_lineage.inputs.len(),
            2,
            "CTE with UNION should have 2 inputs, got {:?}",
            final_lineage.inputs
        );

        let tables: Vec<_> = final_lineage
            .inputs
            .iter()
            .map(|inp| inp.table.name.as_str())
            .collect();

        assert!(
            tables.contains(&"employees"),
            "Should contain employees table, got {:?}",
            tables
        );
        assert!(
            tables.contains(&"contractors"),
            "Should contain contractors table, got {:?}",
            tables
        );
    }

    #[test]
    fn test_infer_column_through_joined_cte() {
        // #6557: only the second table of the join has a wildcard, so `zz`
        // must be inferred through the CTE to `y`, not charged to `x`.
        let query = r#"
        module default_db {
            let x <[{a = int}]>
            let y <[{a = int, ..}]>
        }
        let t = (from x | join y (==a))
        from t | select {zz}
        "#;
        assert_snapshot!(crate::tests::compile(query).unwrap(), @"
        WITH
        t AS (
          SELECT
            x.a,
            y.*
          FROM
            x
            INNER JOIN y ON x.a = y.a
        )
        SELECT
          zz
        FROM
          t
        ");
    }

    #[test]
    fn test_nested_cte_lineage_traces_to_source_tables() {
        use crate::internal::pl_to_lineage;

        let query = r#"
        let t = (
            from employees
            join departments (==dept_id)
            select {employees.salary, departments.name}
        )
        let u = (from t | filter salary > 0)
        from u
        select {name}
        "#;

        let pl = crate::prql_to_pl(query).unwrap();
        let fc = pl_to_lineage(pl).unwrap();
        let final_lineage = &fc.frames.last().unwrap().1;

        let inputs = final_lineage
            .inputs
            .iter()
            .map(|inp| format!("{} -> {}", inp.name, inp.table))
            .join(", ");
        assert_snapshot!(inputs, @"u -> default_db.employees, u -> default_db.departments");
    }

    #[test]
    fn test_let_value_referenced_twice() {
        // Each reference to a `let` value is its own column; both used to share
        // the declaration's id, so only the last one reached the SQL.
        assert_snapshot!(crate::tests::compile(r#"
        let x = 5
        from t
        select {a = x, b = x}
        "#).unwrap(), @"
        SELECT
          5 AS a,
          5 AS b
        FROM
          t
        ");

        assert_snapshot!(crate::tests::compile(r#"
        let x = 5
        from t
        derive {a = x}
        derive {b = x}
        "#).unwrap(), @"
        SELECT
          *,
          5 AS a,
          5 AS b
        FROM
          t
        ");
    }

    #[test]
    fn test_let_value_reuses_column() {
        // A later transform reuses the column that already holds a `let` value,
        // rather than evaluating it again after the aggregation removed its
        // inputs.
        assert_snapshot!(crate::tests::compile(r#"
        let day = s"date(ts)"
        from t
        group {day} (aggregate {n = count this})
        sort day
        "#).unwrap(), @"
        SELECT
          date(ts) AS _expr_0,
          COUNT(*) AS n
        FROM
          t
        GROUP BY
          date(ts)
        ORDER BY
          _expr_0
        ");

        assert_snapshot!(crate::tests::compile(r#"
        let total = s"SUM(v)"
        from t
        group {g} (aggregate {a = total})
        sort {-total}
        "#).unwrap(), @"
        SELECT
          g,
          SUM(v) AS a
        FROM
          t
        GROUP BY
          g
        ORDER BY
          a DESC
        ");

        assert_snapshot!(crate::tests::compile(r#"
        let rnd = s"RANDOM()"
        from t
        derive {a = rnd}
        sort rnd
        "#).unwrap(), @"
        SELECT
          *,
          RANDOM() AS a
        FROM
          t
        ORDER BY
          a
        ");

        // Selecting or deriving from a `let` group key after the aggregation
        // refers to the grouped column too.
        assert_snapshot!(crate::tests::compile(r#"
        let day = s"date(ts)"
        from t
        group {day} (aggregate {n = count this})
        select {day, n}
        "#).unwrap(), @"
        SELECT
          date(ts),
          COUNT(*) AS n
        FROM
          t
        GROUP BY
          date(ts)
        ");

        assert_snapshot!(crate::tests::compile(r#"
        let day = s"date(ts)"
        from t
        group {day} (aggregate {n = count this})
        derive {d = day}
        "#).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            date(ts) AS _expr_0,
            COUNT(*) AS n
          FROM
            t
          GROUP BY
            date(ts)
        )
        SELECT
          _expr_0,
          n,
          _expr_0 AS d
        FROM
          table_0
        ");

        // ...while two output columns from one value stay two columns.
        assert_snapshot!(crate::tests::compile(r#"
        let x = 5
        from t
        group {g} (aggregate {k = x})
        derive {m = x}
        sort x
        "#).unwrap(), @"
        WITH
        table_0 AS (
          SELECT
            g,
            5 AS k
          FROM
            t
          GROUP BY
            g
        )
        SELECT
          g,
          k,
          k AS m
        FROM
          table_0
        ORDER BY
          k
        ");
    }

    #[test]
    fn test_let_value_nested_reference_evaluates_again() {
        // A reference nested in a larger expression (arithmetic, a filter, a
        // `take` range, a join condition) evaluates the value again rather
        // than reading an earlier column, which may no longer hold it.
        let cases = [
            // After an `append`, rows from `u` hold 99 in `a`.
            r#"
            let x = 2
            from t
            select {id, a = x}
            append (from u | select {id, a = 99})
            select {id, z = id * x}
            "#,
            // A `loop` changes the column on each step.
            r#"
            let x = 1
            from_text format:json '{"columns": ["n"], "data": [[1]]}'
            select {n, a = x}
            loop (filter n < 4 | select {n = n + 1, a = a + 1})
            select {n, z = n + x}
            "#,
            // After a right join, `a` is null on rows without a match in `t`.
            r#"
            let x = 3
            from t
            derive {a = x}
            join side:right u2 = u (this.id == that.id)
            filter u2.v > x
            "#,
            r#"
            let z = null
            from t
            derive {a = z}
            filter v != z
            "#,
            // Aggregations inside a window, and filters on an aggregated value.
            r#"
            let total = (sum s"v")
            from t
            group {g} (aggregate {a = total})
            derive {h = total / 2}
            "#,
            r#"
            let total = (sum s"v")
            from t
            group {g} (aggregate {a = total})
            filter total > 6
            "#,
            r#"
            let rn = row_number s"id"
            from t
            derive {r = rn}
            filter rn == 1
            "#,
            // A `take` range still sees the literal.
            r#"
            let n = 2
            from t
            derive {a = n}
            sort id
            take n..3
            "#,
        ];
        let out = cases
            .iter()
            .map(|q| crate::tests::compile(q).unwrap_or_else(|e| format!("Error: {e}")))
            .join("\n---\n");
        assert_snapshot!(out, @"
        WITH
        table_1 AS (
          SELECT
            id
          FROM
            t
          UNION ALL
          SELECT
            id
          FROM
            u
        )
        SELECT
          id,
          id * 2 AS z
        FROM
          table_1

        ---
        WITH
        RECURSIVE table_0 AS (
          SELECT
            1 AS n),
        table_1 AS (
          SELECT
            n,
            1 AS _expr_0
          FROM
            table_0
          UNION ALL
          SELECT
            n + 1,
            _expr_0 + 1
          FROM
            table_1
          WHERE
            n < 4
        )
        SELECT
          n,
          n + 1 AS z
        FROM
          table_1 AS table_2

        ---
        WITH
        table_0 AS (
          SELECT
            *,
            3 AS a
          FROM
            t
        )
        SELECT
          table_0.*,
          u2.*
        FROM
          table_0
          RIGHT OUTER JOIN u AS u2 ON table_0.id = u2.id
        WHERE
          u2.v > 3

        ---
        WITH
        table_0 AS (
          SELECT
            *,
            NULL AS a
          FROM
            t
        )
        SELECT
          *
        FROM
          table_0
        WHERE
          v IS NOT NULL

        ---
        WITH
        table_0 AS (
          SELECT
            g,
            COALESCE(SUM(v), 0) AS a
          FROM
            t
          GROUP BY
            g
        )
        SELECT
          g,
          a,
          a / 2 AS h
        FROM
          table_0

        ---
        SELECT
          g,
          COALESCE(SUM(v), 0) AS a
        FROM
          t
        GROUP BY
          g
        HAVING
          COALESCE(SUM(v), 0) > 6

        ---
        WITH
        table_0 AS (
          SELECT
            *,
            ROW_NUMBER() OVER () AS r
          FROM
            t
        )
        SELECT
          *
        FROM
          table_0
        WHERE
          r = 1

        ---
        SELECT
          *,
          2 AS a
        FROM
          t
        ORDER BY
          id
        LIMIT
          2 OFFSET 1
        ");
    }
}
