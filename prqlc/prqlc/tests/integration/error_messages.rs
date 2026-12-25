//! Test error messages. As of 2023-03, this can hopefully be expanded significantly.
//! It's also fine to put errors by the things that they're testing.
//! See also [bad_error_messages.rs](bad_error_messages.rs) for error
//! messages which need to be improved.
use insta::assert_snapshot;

use super::sql::compile;

#[test]
fn test_errors() {
    assert_snapshot!(compile(r###"
    let addadd = a b -> a + b

    from x
    derive y = (addadd 4 5 6)
    "###).unwrap_err(),
        @"
    Error:
       ╭─[ :5:17 ]
       │
     5 │     derive y = (addadd 4 5 6)
       │                 ──────┬─────
       │                       ╰─────── Too many arguments to function `addadd`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from a select b
    "###).unwrap_err(),
        @"
    Error:
       ╭─[ :2:5 ]
       │
     2 │     from a select b
       │     ───────┬───────
       │            ╰───────── Too many arguments to function `from`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from x
    select a
    select b
    "###).unwrap_err(),
        @"
    Error:
       ╭─[ :4:12 ]
       │
     4 │     select b
       │            ┬
       │            ╰── Unknown name `b`
       │
       │ Help: available columns: x.a
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from employees
    take 1.8
    "###).unwrap_err(),
        @"
    Error:
       ╭─[ :3:10 ]
       │
     3 │     take 1.8
       │          ─┬─
       │           ╰─── `take` expected int or range, but found 1.8
    ───╯
    ");

    // LEXER output for Mississippi test (curly quotes are U+2019):
    use insta::assert_debug_snapshot;
    let mississippi = "Mississippi has four S’s and four I’s.";
    assert_debug_snapshot!(prqlc_parser::lexer::lex_source(mississippi).unwrap_err(), @r#"
    [
        Error {
            kind: Error,
            span: Some(
                0:22-23,
            ),
            reason: Unexpected {
                found: "'’'",
            },
            hints: [],
            code: None,
        },
    ]
    "#);

    // PARSER output (full compilation error):
    assert_snapshot!(compile(mississippi).unwrap_err(), @"
    Error:
       ╭─[ :1:23 ]
       │
     1 │ Mississippi has four S’s and four I’s.
       │                       ┬
       │                       ╰── unexpected '’'
    ───╯
    ");

    assert_snapshot!(compile("Answer: T-H-A-T!").unwrap_err(), @"
    Error:
       ╭─[ :1:16 ]
       │
     1 │ Answer: T-H-A-T!
       │                ┬
       │                ╰── expected something else, but found !
    ───╯
    ");
}

#[test]
fn test_union_all_sqlite() {
    // TODO: `SQLiteDialect` would be better as `sql.sqlite` or `sqlite`.
    assert_snapshot!(compile(r###"
    prql target:sql.sqlite

    from film
    remove film2
    "###).unwrap_err(), @"
    Error: The dialect SQLiteDialect does not support EXCEPT ALL
    ↳ Hint: providing more column information will allow the query to be translated to an anti-join.
    ")
}

#[test]
fn test_regex_dialect() {
    assert_snapshot!(compile(r###"
    prql target:sql.mssql
    from foo
    filter bar ~= 'love'
    "###).unwrap_err(), @"
    Error:
       ╭─[ :4:12 ]
       │
     4 │     filter bar ~= 'love'
       │            ──────┬──────
       │                  ╰──────── operator std.regex_search is not supported for dialect mssql
    ───╯
    ")
}

#[test]
fn test_bad_function_type() {
    assert_snapshot!(compile(r###"
    from tracks
    group foo (take)
    "###,
    )
    .unwrap_err(), @"
    Error:
       ╭─[ :3:16 ]
       │
     3 │     group foo (take)
       │                ──┬─
       │                  ╰─── function std.group, param `pipeline` expected type `transform`, but found type `func ? relation -> relation`
       │
       │ Help: Type `transform` expands to `func relation -> relation`
    ───╯
    ");
}

#[test]
#[ignore]
// FIXME: This would be nice to catch those errors again
// See https://github.com/PRQL/prql/issues/3127#issuecomment-1849032396
fn test_basic_type_checking() {
    assert_snapshot!(compile(r#"
    from foo
    select (a && b) + c
    "#)
    .unwrap_err(), @r###"
    Error:
       ╭─[:3:13]
       │
     3 │     select (a && b) + c
       │             ───┬──
       │                ╰──── function std.add, param `left` expected type `int || float || timestamp || date`, but found type `bool`
    ───╯
    "###);
}

#[test]
fn test_ambiguous() {
    assert_snapshot!(compile(r#"
    from a
    derive date = x
    select date
    "#)
    .unwrap_err(), @"
    Error:
       ╭─[ :4:12 ]
       │
     4 │     select date
       │            ──┬─
       │              ╰─── Ambiguous name
       │
       │ Help: could be any of: std.date, std.types.date, this.date
       │
       │ Note: available columns: date
    ───╯
    ");
}

#[test]
fn test_ambiguous_join() {
    assert_snapshot!(compile(r#"
    from a
    select x
    join (from b | select {x}) true
    select x
    "#)
    .unwrap_err(), @"
    Error:
       ╭─[ :5:12 ]
       │
     5 │     select x
       │            ┬
       │            ╰── Ambiguous name
       │
       │ Help: could be any of: a.x, b.x
       │
       │ Note: available columns: a.x, b.x
    ───╯
    ");
}

#[test]
fn test_ambiguous_inference() {
    assert_snapshot!(compile(r#"
    from a
    join b(==b_id)
    select x
    "#)
    .unwrap_err(), @"
    Error:
       ╭─[ :4:12 ]
       │
     4 │     select x
       │            ┬
       │            ╰── Ambiguous name
       │
       │ Help: could be any of: a.x, b.x
    ───╯
    ");
}

#[test]
fn date_to_text_generic() {
    assert_snapshot!(compile(r#"
  [{d = @2021-01-01}]
  derive {
    d_str = (d | date.to_text "%Y/%m/%d")
  }"#).unwrap_err(), @r#"
    Error:
       ╭─[ :4:31 ]
       │
     4 │     d_str = (d | date.to_text "%Y/%m/%d")
       │                               ─────┬────
       │                                    ╰────── Date formatting requires a dialect
    ───╯
    "#);
}

#[test]
fn date_to_text_with_column_format() {
    assert_snapshot!(compile(r#"
  from dates_to_display
  select {my_date, my_format}
  select {std.date.to_text my_date my_format}
  "#).unwrap_err(), @"
    Error:
       ╭─[ :4:11 ]
       │
     4 │   select {std.date.to_text my_date my_format}
       │           ─────────────────┬────────────────
       │                            ╰────────────────── `std.date.to_text` only supports a string literal as format
    ───╯
    ");
}

#[test]
fn date_trunc_with_column_unit() {
    assert_snapshot!(compile(r#"
  from dates_to_display
  select {my_date, my_unit}
  select {std.date.trunc my_unit my_date}
  "#).unwrap_err(), @"
    Error:
       ╭─[ :4:11 ]
       │
     4 │   select {std.date.trunc my_unit my_date}
       │           ───────────────┬──────────────
       │                          ╰──────────────── `std.date.trunc` only supports a string literal as unit
    ───╯
    ");
}

#[test]
fn date_to_text_unsupported_chrono_item() {
    assert_snapshot!(compile(r#"
    prql target:sql.duckdb

    from [{d = @2021-01-01}]
    derive {
      d_str = (d | date.to_text "%_j")
    }"#).unwrap_err(), @r#"
    Error:
       ╭─[ :6:33 ]
       │
     6 │       d_str = (d | date.to_text "%_j")
       │                                 ──┬──
       │                                   ╰──── PRQL doesn't support this format specifier
    ───╯
    "#);
}

#[test]
fn available_columns() {
    assert_snapshot!(compile(r#"
    from invoices
    select foo
    select bar
    "#).unwrap_err(), @"
    Error:
       ╭─[ :4:12 ]
       │
     4 │     select bar
       │            ─┬─
       │             ╰─── Unknown name `bar`
       │
       │ Help: available columns: invoices.foo
    ───╯
    ");
}

#[test]
fn empty_interpolations() {
    assert_snapshot!(compile(r#"from x | select f"{}" "#).unwrap_err(), @r#"
    Error:
       ╭─[ :1:20 ]
       │
     1 │ from x | select f"{}"
       │                    ┬
       │                    ╰── expected interpolated string variable or '{', but found "}"
    ───╯
    "#);
}

#[test]
fn no_query_entered() {
    // Empty query
    assert_snapshot!(compile("").unwrap_err(), @"[E0001] Error: No PRQL query entered");

    // Comment-only query
    assert_snapshot!(compile("# just a comment").unwrap_err(), @"[E0001] Error: No PRQL query entered");
}

#[test]
fn query_must_begin_with_from() {
    // Query with declaration but no 'from'
    assert_snapshot!(compile("let x = 5").unwrap_err(), @"
    [E0001] Error: PRQL queries must begin with 'from'
    ↳ Hint: A query must start with a 'from' statement to define the main pipeline
    ");

    // Query with multiple declarations but no pipeline
    assert_snapshot!(compile(r#"
    let x = 5
    let y = 10
    "#).unwrap_err(), @"
    [E0001] Error: PRQL queries must begin with 'from'
    ↳ Hint: A query must start with a 'from' statement to define the main pipeline
    ");
}

#[test]
fn negative_number_in_transform() {
    // Negative numbers need to be wrapped in parentheses when used in transforms
    assert_snapshot!(compile(r###"
    from artists
    sort -name
    "###).unwrap_err(), @"
    Error: expected a pipeline that resolves to a table, but found `internal std.sub`
    ↳ Hint: wrap negative numbers in parentheses, e.g. `sort (-column_name)`
    ");

    assert_snapshot!(compile(r###"
    from pets
    take -10
    "###).unwrap_err(), @"
    Error: expected a pipeline that resolves to a table, but found `internal std.sub`
    ↳ Hint: wrap negative numbers in parentheses, e.g. `sort (-column_name)`
    ");

    assert_snapshot!(compile(r###"
  from tbl
  group id (
    sort -val
  )
  "###).unwrap_err(), @"
    Error: expected a pipeline that resolves to a table, but found `internal std.sub`
    ↳ Hint: wrap negative numbers in parentheses, e.g. `sort (-column_name)`
    ");
}

#[test]
fn empty_tuple_or_array_from() {
    assert_snapshot!(compile(r###"
    from {}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:10 ]
       │
     2 │     from {}
       │          ─┬
       │           ╰── expected a table or query, but found an empty tuple `{}`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from []
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:10 ]
       │
     2 │     from []
       │          ─┬
       │           ╰── expected a table or query, but found an empty array `[]`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from {}
    select a
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:10 ]
       │
     2 │     from {}
       │          ─┬
       │           ╰── expected a table or query, but found an empty tuple `{}`
    ───╯
    ");
}

#[test]
fn non_relation_transform_input() {
    // A literal in a transform's relation position previously gave a
    // location-less internal compiler error (#4317)
    assert_snapshot!(compile(r###"
    5 | select a
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:5 ]
       │
     2 │     5 | select a
       │     ┬
       │     ╰── expected a table or query, but found `5`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from t
    derive x 5
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     derive x 5
       │     ─────┬────
       │          ╰────── Too many arguments to function `derive`
       │
       │ Help: the pipeline supplies the relation, so an argument might be extra
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from t
    take 1 "a"
    "###).unwrap_err(), @r#"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     take 1 "a"
       │     ─────┬────
       │          ╰────── Too many arguments to function `take`
       │
       │ Help: the pipeline supplies the relation, so an argument might be extra
    ───╯
    "#);

    assert_snapshot!(compile(r###"
    from foo
    select lower "mooo"
    "###).unwrap_err(), @r#"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     select lower "mooo"
       │     ─────────┬─────────
       │              ╰─────────── Too many arguments to function `select`
       │
       │ Help: the pipeline supplies the relation, so an argument might be extra
    ───╯
    "#);
}

#[test]
fn window_rows_expects_range() {
    // Issue #5601: window with invalid rows parameter should produce error, not panic
    assert_snapshot!(compile(r###"
    from t
    group sid (window rows:2 (sid))
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:28 ]
       │
     3 │     group sid (window rows:2 (sid))
       │                            ┬
       │                            ╰── parameter `rows` expected a range, but found 2
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from t
    group sid (window range:2 (sid))
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:29 ]
       │
     3 │     group sid (window range:2 (sid))
       │                             ┬
       │                             ╰── parameter `range` expected a range, but found 2
    ───╯
    ");
}

#[test]
fn bare_lambda_expression() {
    // Issue #4280: A bare lambda expression like `x -> y` should produce
    // a clear error, not a confusing internal message.
    assert_snapshot!(compile(r###"
    x -> y
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:5 ]
       │
     2 │     x -> y
       │     ───┬──
       │        ╰──── expected a table, but found a function
    ───╯
    ");
}

#[test]
fn enum_type_1() {
    assert_snapshot!(compile(r#"
    enum Status { Paid = "paid", Unpaid = "unpaid" }
    from invoices | filter status = Status.Canceled
    "#).unwrap_err(), @"
    Error:
       ╭─[ :3:37 ]
       │
     3 │     from invoices | filter status = Status.Canceled
       │                                     ───────┬───────
       │                                            ╰───────── Unknown name `Status.Canceled`
    ───╯
    ");
}

#[test]
fn enum_type_2() {
    assert_snapshot!(compile(r###"
    enum InvoiceStatus { Paid = 0, Unpaid = 1, Canceled = 2 }

    let filter_status = func status <InvoiceStatus> tbl <relation> -> (
        filter (this.status == _param.status) tbl
    )

    from invoices
    filter_status 1
    "###).unwrap_err(), @"
    Error:
       ╭─[ :9:19 ]
       │
     9 │     filter_status 1
       │                   ┬
       │                   ╰── function filter_status, param `status` expected type `InvoiceStatus`, but found type `int`
       │
       │ Help: Type `InvoiceStatus` expands to `enum {Paid = 0, Unpaid = 1, Canceled = 2}`
    ───╯
    ");
}

/// An `enum` builds a module and so used to take a different insertion path
/// than every other statement kind, which meant it replaced a name that was
/// already declared instead of reporting the collision.
///
/// Only the direction where the `enum` comes second is covered — a `module`
/// declared after an `enum` (or after another `module`) still overwrites
/// silently, since `fold_module_def_stmt` keeps its own `Module::insert`; #6166
/// tracks that.
#[test]
fn enum_duplicate_of_existing_declaration() {
    assert_snapshot!(compile(r###"
    let Status = 5
    enum Status { Paid = 0 }
    from invoices
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:19 ]
       │
     2 │ ╭─▶     let Status = 5
     3 │ ├─▶     enum Status { Paid = 0 }
       │ │
       │ ╰────────────────────────────────── duplicate declarations of Status
    ───╯
    ");

    assert_snapshot!(compile(r###"
    module m { let a = 5 }
    enum m { Paid = 0 }
    from invoices
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:27 ]
       │
     2 │ ╭─▶     module m { let a = 5 }
     3 │ ├─▶     enum m { Paid = 0 }
       │ │
       │ ╰───────────────────────────── duplicate declarations of m
    ───╯
    ");

    assert_snapshot!(compile(r###"
    enum Status { Paid = 0 }
    enum Status { Unpaid = 1 }
    from invoices
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:29 ]
       │
     2 │ ╭─▶     enum Status { Paid = 0 }
     3 │ ├─▶     enum Status { Unpaid = 1 }
       │ │
       │ ╰──────────────────────────────────── duplicate declarations of Status
    ───╯
    ");
}

/// The enum's members become entries in a map, so a repeated name — or one that
/// collides with the `_self` entry holding the type itself — used to leave only
/// the last value with no diagnostic.
#[test]
fn enum_duplicate_member() {
    assert_snapshot!(compile(r###"
    enum Status { Paid = 0, Paid = 1 }
    from invoices
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:36 ]
       │
     2 │     enum Status { Paid = 0, Paid = 1 }
       │                                    ┬
       │                                    ╰── duplicate declarations of Status.Paid
    ───╯
    ");

    assert_snapshot!(compile(r###"
    enum Status { _self = 0, Paid = 1 }
    from invoices
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:27 ]
       │
     2 │     enum Status { _self = 0, Paid = 1 }
       │                           ┬
       │                           ╰── `_self` is a reserved name and cannot be an enum member
    ───╯
    ");
}

#[test]
fn append_by_wrong() {
    assert_snapshot!(compile(r###"
    from foo
    append by:bar baz
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:15 ]
       │
     3 │     append by:bar baz
       │               ─┬─
       │                ╰─── Ambiguous name
       │
       │ Help: could be any of: that.baz.bar, this.foo.bar
       │
       │ Note: perhaps you meant one of: position, name
    ───╯
    ");
}

#[test]
fn tuple_uniq_take_wrong() {
    assert_snapshot!(compile(r###"
    from foo
    select (tuple_uniq take:bar this)
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:29 ]
       │
     3 │     select (tuple_uniq take:bar this)
       │                             ─┬─
       │                              ╰─── `take` expected early or late, but found `this.foo.bar`
    ───╯
    ");
}

/// The other three transforms that resolve a parameter to a literal report the
/// parameter name the same way. An s-string reaches the cast without being a
/// literal, which is the path that produces these.
#[test]
fn transform_param_not_a_literal() {
    assert_snapshot!(compile(r###"
    from x
    join y (==id) side:s"left"
    "###).unwrap_err(), @r#"
    Error:
       ╭─[ :3:24 ]
       │
     3 │     join y (==id) side:s"left"
       │                        ───┬───
       │                           ╰───── `side` expected inner, left, right or full, but found `s"left"`
    ───╯
    "#);

    assert_snapshot!(compile(r###"
    from foo
    append by:s"name" baz
    "###).unwrap_err(), @r#"
    Error:
       ╭─[ :3:15 ]
       │
     3 │     append by:s"name" baz
       │               ───┬───
       │                  ╰───── `by` expected position or name, but found `s"name"`
    ───╯
    "#);

    assert_snapshot!(compile(r###"
    from_text format:s"csv" "a,b"
    "###).unwrap_err(), @r#"
    Error:
       ╭─[ :2:22 ]
       │
     2 │     from_text format:s"csv" "a,b"
       │                      ───┬──
       │                         ╰──── `format` expected csv or json, but found `s"csv"`
    ───╯
    "#);
}

#[test]
fn append_by_name_wildcard() {
    assert_snapshot!(compile(r"from foo | append by:name (from bar)").unwrap_err(), @"
    Error:
       ╭─[ :1:1 ]
       │
     1 │ from foo | append by:name (from bar)
       │ ────┬───
       │     ╰───── top input to append by:name must have all columns defined
       │
       │ Help: try adding a select earlier in the pipeline
    ───╯
    ");
}

#[test]
fn append_by_name_unnamed() {
    assert_snapshot!(compile(r###"
    from foo
    select {x, y}
    append by:name (from bar | select {x, y+3})
    "###).unwrap_err(), @"
    Error:
       ╭─[ :4:32 ]
       │
     4 │     append by:name (from bar | select {x, y+3})
       │                                ───────┬───────
       │                                       ╰───────── bottom input to append by:name must not have any unnamed columns
    ───╯
    ");
}

#[test]
fn missing_argument_hint_without_function_name() {
    // The hint's fallback branch (no name hint on the function type) shouldn't
    // end up with a doubled `?`.
    assert_snapshot!(compile(r"from x | select (std.not)").unwrap_err(), @"
    Error:
       ╭─[ :1:10 ]
       │
     1 │ from x | select (std.not)
       │          ────────┬───────
       │                  ╰───────── main expected type `relation`, but found type `func ? -> ?`
       │
       │ Help: Argument might be missing in this function call?
       │
       │ Note: Type `relation` expands to `[{..}]`
    ───╯
    ");
}

#[test]
fn not_with_extra_args() {
    // A tuple argument to `std.not` is column-exclusion syntax, but only when
    // it's the sole argument — extra args used to panic on `exactly_one`.
    assert_snapshot!(compile(r"from x | select (std.not {a} b)").unwrap_err(), @"
    Error:
       ╭─[ :1:18 ]
       │
     1 │ from x | select (std.not {a} b)
       │                  ──────┬──────
       │                        ╰──────── Too many arguments to function `not`
    ───╯
    ");
    assert_snapshot!(compile(r"from x | select (std.not {a} {b})").unwrap_err(), @"
    Error:
       ╭─[ :1:18 ]
       │
     1 │ from x | select (std.not {a} {b})
       │                  ───────┬───────
       │                         ╰───────── Too many arguments to function `not`
    ───╯
    ");
}

#[test]
fn unknown_named_arg() {
    // A named argument that no parameter matches names the function and points
    // at the call site.
    assert_snapshot!(compile(r"from x | select (std.not {a} b:1)").unwrap_err(), @"
    Error:
       ╭─[ :1:18 ]
       │
     1 │ from x | select (std.not {a} b:1)
       │                  ───────┬───────
       │                         ╰───────── unknown named argument `b` to function `not`
    ───╯
    ");
    assert_snapshot!(compile(r"from x | select (std.not b:1)").unwrap_err(), @"
    Error:
       ╭─[ :1:18 ]
       │
     1 │ from x | select (std.not b:1)
       │                  ─────┬─────
       │                       ╰─────── unknown named argument `b` to function `not`
    ───╯
    ");
    assert_snapshot!(compile(r"from x | take 1 b:2").unwrap_err(), @"
    Error:
       ╭─[ :1:10 ]
       │
     1 │ from x | take 1 b:2
       │          ─────┬────
       │               ╰────── unknown named argument `b` to function `take`
    ───╯
    ");
}

#[test]
fn test_error_after_non_ascii() {
    // Multi-byte chars before an error mustn't shift its label, or push the
    // span past the end of the source.
    assert_snapshot!(compile(r#"
    from t
    derive {x = "éééééééééé"}
    select {x, foo.bar.baz}
    "#).unwrap_err(), @"
    Error:
       ╭─[ :4:16 ]
       │
     4 │     select {x, foo.bar.baz}
       │                ─────┬─────
       │                     ╰─────── Unknown name `foo.bar.baz`
       │
       │ Help: available columns: x
    ───╯
    ");

    assert_snapshot!(compile(r#"
    # café
    from t
    select {foo.bar.baz}
    "#).unwrap_err(), @"
    Error:
       ╭─[ :4:13 ]
       │
     4 │     select {foo.bar.baz}
       │             ─────┬─────
       │                  ╰─────── Unknown name `foo.bar.baz`
    ───╯
    ");

    assert_snapshot!(compile(r#"
    from t
    derive {x = f"éééé{foo.}"}
    "#).unwrap_err(), @r#"
    Error:
       ╭─[ :3:28 ]
       │
     3 │     derive {x = f"éééé{foo.}"}
       │                            ┬
       │                            ╰── expected interpolated string or interp:backticks, but found "}"
    ───╯
    "#);
}

// https://github.com/PRQL/prql/issues/4474
#[test]
fn module_as_relation() {
    assert_snapshot!(compile("
    from `math`
    select c
    ").unwrap_err(), @"
    Error:
       ╭─[ :2:10 ]
       │
     2 │     from `math`
       │          ───┬──
       │             ╰──── expected a table or query, but found module `std.math`
       │
       │ Help: a table of that name can be declared with `let t = default_db.math`
    ───╯
    ");

    assert_snapshot!(compile("
    from employees
    join m=math (==id)
    ").unwrap_err(), @"
    Error:
       ╭─[ :3:12 ]
       │
     3 │     join m=math (==id)
       │            ──┬─
       │              ╰─── expected a table or query, but found module `std.math`
       │
       │ Help: a table of that name can be declared with `let t = default_db.math`
    ───╯
    ");

    assert_snapshot!(compile("
    module foo { let a = 5 }
    from employees | append foo
    ").unwrap_err(), @"
    Error:
       ╭─[ :3:29 ]
       │
     3 │     from employees | append foo
       │                             ─┬─
       │                              ╰─── expected a table or query, but found module `foo`
       │
       │ Help: a table of that name can be declared with `let t = default_db.foo`
    ───╯
    ");

    // Through a variable
    assert_snapshot!(compile("
    let x = std.math
    from x
    ").unwrap_err(), @"
    Error:
       ╭─[ :2:13 ]
       │
     2 │     let x = std.math
       │             ────┬───
       │                 ╰───── expected a table or query, but found module `std.math`
       │
       │ Help: a table of that name can be declared with `let t = default_db.math`
    ───╯
    ");

    assert_snapshot!(compile("
    from employees
    join this (==id)
    ").unwrap_err(), @"
    Error:
       ╭─[ :3:10 ]
       │
     3 │     join this (==id)
       │          ──┬─
       │            ╰─── expected a table or query, but found `this`
    ───╯
    ");

    // Unused, so not an error
    assert_snapshot!(compile("
    let unused = (from math | take 3)
    from employees
    ").unwrap(), @"
    SELECT
      *
    FROM
      employees
    ");

    // As the hint suggests
    assert_snapshot!(compile("
    let t = default_db.math
    from employees
    join t (==id)
    select {employees.id, t.c}
    ").unwrap(), @"
    WITH
    t AS (
      SELECT
        *
      FROM
        math
    )
    SELECT
      employees.id,
      t.c
    FROM
      employees
      INNER JOIN t ON employees.id = t.id
    ");
}

#[test]
fn table_and_schema_of_the_same_name() {
    assert_snapshot!(compile("
    from sales
    join sales.orders (==id)
    ").unwrap_err(), @"
    Error:
       ╭─[ :2:10 ]
       │
     2 │     from sales
       │          ──┬──
       │            ╰──── `sales` is used as both a table and a schema, which isn't supported
    ───╯
    ");

    assert_snapshot!(compile("
    from sales.orders
    join sales (==id)
    ").unwrap_err(), @"
    Error:
       ╭─[ :3:19 ]
       │
     3 │     join sales (==id)
       │                   ─┬
       │                    ╰── `sales` is used as both a table and a schema, which isn't supported
       │
       │ Help: available columns: orders.id, sales.id
    ───╯
    ");

    assert_snapshot!(compile("
    from sales.orders
    join sales true
    ").unwrap_err(), @"
    Error:
       ╭─[ :3:10 ]
       │
     3 │     join sales true
       │          ──┬──
       │            ╰──── `sales` is used as both a table and a schema, which isn't supported
    ───╯
    ");

    // The schema's use alone is fine, whether or not the table is declared
    assert_snapshot!(compile("
    let orders = (from sales.orders)
    let totals = (from sales | aggregate {n = count this})
    from orders
    ").unwrap(), @"
    WITH
    orders AS (
      SELECT
        *
      FROM
        sales.orders
    )
    SELECT
      *
    FROM
      orders
    ");
}

#[test]
fn test_relation_literal_invalid_shape() {
    // Previously panicked in lowering on an unnamed column.
    assert_snapshot!(compile(r###"
    from [{1}]
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:5 ]
       │
     2 │     from [{1}]
       │     ─────┬────
       │          ╰────── relation literal columns require names
    ───╯
    ");

    // Previously panicked in lowering on a row that isn't a tuple.
    assert_snapshot!(compile(r###"
    from [{a = 1}, 3]
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:20 ]
       │
     2 │     from [{a = 1}, 3]
       │                    ┬
       │                    ╰── relation literal expected tuples, but found `3`
    ───╯
    ");
}

#[test]
fn test_exclude_non_identifier() {
    // Previously dropped silently, compiling to `SELECT a, b, c FROM t`.
    assert_snapshot!(compile(r###"
    from t
    select {a, b, c}
    select !{a + 1}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :4:14 ]
       │
     4 │     select !{a + 1}
       │              ──┬──
       │                ╰──── columns to exclude must be referenced by name
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from t
    select {a, b, c}
    select !{a, 3}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :4:17 ]
       │
     4 │     select !{a, 3}
       │                 ┬
       │                 ╰── columns to exclude must be referenced by name
    ───╯
    ");
}

#[test]
fn test_tuple_type_unpack_not_last() {
    assert_snapshot!(compile(r###"
    type t = {a = int, ..text, b = int}
    from x
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:26 ]
       │
     2 │     type t = {a = int, ..text, b = int}
       │                          ──┬─
       │                            ╰─── unpacking must come after all other fields
    ───╯
    ");

    assert_snapshot!(compile(r###"
    type t = {.., a = int}
    from x
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:14 ]
       │
     2 │     type t = {.., a = int}
       │              ──────┬──────
       │                    ╰──────── unpacking must come after all other fields
    ───╯
    ");
}

#[test]
fn test_type_annotation_errors_have_spans() {
    // An unknown name in a type annotation, and a name that isn't a type
    assert_snapshot!(compile(r###"
    let x <zzz> = 1
    from t
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:12 ]
       │
     2 │     let x <zzz> = 1
       │            ─┬─
       │             ╰─── Unknown name `zzz`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    let y = 1
    let x <y> = 1
    from t
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:12 ]
       │
     3 │     let x <y> = 1
       │            ┬
       │            ╰── expected a type, but found Expr: 1
    ───╯
    ");

    // `that` resolves to a module that only exists while the annotation is
    // being resolved
    assert_snapshot!(compile(r###"
    let x <that> = 1
    from t
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:12 ]
       │
     2 │     let x <that> = 1
       │            ──┬─
       │              ╰─── expected a type, but found Module(Module { names: {} })
    ───╯
    ");

    assert_snapshot!(compile(r###"
    type a = zzz
    from t
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:14 ]
       │
     2 │     type a = zzz
       │              ─┬─
       │               ╰─── Unknown name `zzz`
    ───╯
    ");
}

#[test]
fn test_aliased_function_call_without_parentheses() {
    // `x = sum salary` passes `x = sum` and `salary` as separate arguments,
    // so `salary` lands in the relation param (#648)
    assert_snapshot!(compile(r###"
    from employees
    select x = sum salary
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     select x = sum salary
       │     ──────────┬──────────
       │               ╰──────────── Too many arguments to function `select`
       │
       │ Help: `x = sum` and `salary` are separate arguments; parentheses might be missing: `x = (sum salary)`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from employees
    select a b
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     select a b
       │     ─────┬────
       │          ╰────── Too many arguments to function `select`
       │
       │ Help: the pipeline supplies the relation, so an argument might be extra
    ───╯
    ");
    assert_snapshot!(compile(r#"
    let f = country -> country == "Canada"

    from employees
    filter f location
    "#).unwrap_err(), @"
    Error:
       ╭─[ :5:5 ]
       │
     5 │     filter f location
       │     ────────┬────────
       │             ╰────────── Too many arguments to function `filter`
       │
       │ Help: `f` and `location` are separate arguments; parentheses might be missing: `(f location)`
    ───╯
    ");
}

#[test]
fn select_with_extra_fstr() {
    assert_snapshot!(compile(r#"
    from foo
    select lower f"{x}/{y}"
    "#).unwrap_err(), @r#"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     select lower f"{x}/{y}"
       │     ───────────┬───────────
       │                ╰───────────── Too many arguments to function `select`
       │
       │ Help: the pipeline supplies the relation, so an argument might be extra
    ───╯
    "#);
}

#[test]
fn test_non_transform_applied_to_relation() {
    // `filter foo | in 5..10` pipes the relation into `in` (#648)
    assert_snapshot!(compile(r###"
    from employees
    filter foo | in 5..10
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:18 ]
       │
     3 │     filter foo | in 5..10
       │                  ────┬───
       │                      ╰───── the main pipeline must produce a relation, but this step produces a value
       │
       │ Help: a function that isn't a transform was applied to a relation; a pipeline inside a transform argument requires parentheses, e.g. `filter (x | in 5..10)`
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from employees
    filter foo | in 5..10
    select a
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:18 ]
       │
     3 │     filter foo | in 5..10
       │                  ────┬───
       │                      ╰───── expected a table or query, but found ``(std.and ...)``
       │
       │ Help: a function that isn't a transform was applied to a relation; a pipeline inside a transform argument requires parentheses, e.g. `filter (x | in 5..10)`
    ───╯
    ");
}
