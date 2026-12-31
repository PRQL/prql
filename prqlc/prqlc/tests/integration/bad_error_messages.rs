//! Record bad error messages here which we should improve.
//!
//! Some of these will be good issues for new contributors, or for more
//! experienced contributors who would like a quick issue to fix:
//! - Find where the error is being raised now, generally just search for a part
//!   of the message.
//! - Add `dbg` macros to the code to see what's going on.
//! - Write a better message / find a better place to raise a message.
//! - Run `cargo insta test --accept`, and move the test out of this file into
//!   `error_messages.rs`. If it's only partially solved, add a TODO and
//!   make a call for where it should go.
//!
//! Adding bad error messages here is also a welcome contribution. Probably
//! one-issue-per-error-message is not a good way of managing them — there would
//! be a huge number of issues, and it would be difficult to see what's current.
//! So instead, add the error message as a test here.

use insta::assert_snapshot;

use super::sql::compile;

#[test]
fn test_bad_error_messages() {
    assert_snapshot!(compile(r###"
    from film
    group
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     group
       │     ──┬──
       │       ╰──── main expected type `relation`, but found type `func transform relation -> relation`
       │
       │ Help: Argument might be missing to function std.group?
       │
       │ Note: Type `relation` expands to `[{..}]`
    ───╯
    ");

    // Really complicated error message for something so fundamental
    assert_snapshot!(compile(r###"
    select tracks
    from artists
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:5 ]
       │
     3 │     from artists
       │     ──────┬─────
       │           ╰─────── expected a function, but found `default_db.artists`
    ───╯
    ");
}

#[test]
fn interpolation_end() {
    use insta::assert_debug_snapshot;

    // This test demonstrates error reporting for an unclosed f-string: `f"{}` (no closing quote).
    // The input ends at position 20 after the `}`, so the closing quote is missing at position 20.
    //
    // The lexer correctly reports the error at position 20 (end of input) with `found: ""`.
    // The parser reports the error at position 21 (character position in line 1) with "unexpected".

    let source = r#"from x | select f"{}"#;

    // LEXER output (for comparison with parser output below):
    assert_debug_snapshot!(prqlc_parser::lexer::lex_source(source).unwrap_err(), @r#"
    [
        Error {
            kind: Error,
            span: Some(
                0:20-20,
            ),
            reason: Unexpected {
                found: "end of input",
            },
            hints: [],
            code: None,
        },
    ]
    "#);

    // PARSER output (full compilation error):
    assert_snapshot!(compile(source).unwrap_err(), @r#"
    Error:
       ╭─[ :1:21 ]
       │
     1 │ from x | select f"{}
       │                     │
       │                     ╰─ unexpected end of input
    ───╯
    "#);
}

// See also sql::test_type_error_placement
#[test]
fn misplaced_type_error() {
    // This one should point at `foo` in `select (... foo)`
    // (preferably in addition to the error that is currently generated)
    assert_snapshot!(compile(r###"
    let foo = 123
    from t
    select (true && foo)
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:15 ]
       │
     2 │     let foo = 123
       │               ─┬─
       │                ╰─── function std.and, param `right` expected type `bool`, but found type `int`
    ───╯
    ");
}

#[test]
fn test_hint_missing_args() {
    assert_snapshot!(compile(r###"
    from film
    select {film_id, lag film_id}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:22 ]
       │
     3 │     select {film_id, lag film_id}
       │                      ─────┬─────
       │                           ╰─────── unexpected `(func offset <int> column <array> -> internal std.lag) film_id`
       │
       │ Help: this is probably a 'bad type' error (we are working on that)
    ───╯
    ")
}

#[test]
fn test_relation_literal_contains_literals() {
    assert_snapshot!(compile(r###"
    [{a=(1+1)}]
    "###).unwrap_err(), @"
    Error:
       ╭─[ :2:9 ]
       │
     2 │     [{a=(1+1)}]
       │         ──┬──
       │           ╰──── relation literal expected literals, but found ``(std.add ...)``
    ───╯
    ")
}

#[test]
fn nested_groups() {
    // Nested `group` gives a very abstract & internally-focused error message
    assert_snapshot!(compile(r###"
    from invoices
    select {inv = this}
    join item = invoice_items (==invoice_id)

    group { inv.billing_city } (

      group { item.name } (
        aggregate {
          ct1 = count inv.name,
        }
      )
    )
    "###).unwrap_err(), @"
    Error:
        ╭─[ :9:9 ]
        │
      9 │ ╭─▶         aggregate {
        ┆ ┆
     11 │ ├─▶         }
        │ │
        │ ╰─────────────── internal compiler error; tracked at https://github.com/PRQL/prql/issues/3870
    ────╯
    ");
}

#[test]
fn just_std() {
    assert_snapshot!(compile(r###"
    std
    "###).unwrap_err(), @"
    Error:
       ╭─[ :1:1 ]
       │
     1 │ ╭─▶
     2 │ ├─▶     std
       │ │
       │ ╰───────────── internal compiler error; tracked at https://github.com/PRQL/prql/issues/4474
    ───╯
    ");
}

#[test]
fn interpolation_span_after_escapes_or_triple_quotes() {
    // The label should point at `foo`, but the interpolation's spans are
    // computed from the decoded string at a fixed `+ 2` offset from the token,
    // so each escape sequence shifts it one column left and triple quotes two.
    // https://github.com/PRQL/prql/issues/6396
    assert_snapshot!(compile(r#"
    from t
    select {x}
    derive {y = f"\t\t\t\t{foo}"}
    "#).unwrap_err(), @r#"
    Error:
       ╭─[ :4:24 ]
       │
     4 │     derive {y = f"\t\t\t\t{foo}"}
       │                        ─┬─
       │                         ╰─── Unknown name `foo`
       │
       │ Help: available columns: t.x
    ───╯
    "#);

    assert_snapshot!(compile(r#"
    from t
    select {x}
    derive {y = s"""aaaa{foo}"""}
    "#).unwrap_err(), @r#"
    Error:
       ╭─[ :4:24 ]
       │
     4 │     derive {y = s"""aaaa{foo}"""}
       │                        ─┬─
       │                         ╰─── Unknown name `foo`
       │
       │ Help: available columns: t.x
    ───╯
    "#);
}

#[test]
fn test_aliased_tuple_to_noresolve_param() {
    // `as` and `date.diff` take their tuple argument unresolved, so its aliased
    // fields have no id to bring into scope; this used to panic.
    // The error is better than the panic, but doesn't say what's wrong.
    assert_snapshot!(compile(r###"
    from t
    derive {x = (a | as {b = int})}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:25 ]
       │
     3 │     derive {x = (a | as {b = int})}
       │                         ────┬────
       │                             ╰────── table instance cannot be referenced directly
       │
       │ Help: column name might be missing?
    ───╯
    ");

    assert_snapshot!(compile(r###"
    from t
    derive {x = (date.diff {d = 1} a b)}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:28 ]
       │
     3 │     derive {x = (date.diff {d = 1} a b)}
       │                            ───┬───
       │                               ╰───── table instance cannot be referenced directly
       │
       │ Help: column name might be missing?
    ───╯
    ");
}

#[test]
fn internal_binary_operator_with_wrong_param_count() {
    // These previously panicked (#6791); the message should name the expected
    // number of arguments rather than blame the dialect.
    assert_snapshot!(compile(r###"
    let f = a -> internal std.and
    from t | derive {y = (f 1)}
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:26 ]
       │
     3 │     from t | derive {y = (f 1)}
       │                          ──┬──
       │                            ╰──── operator std.and is not supported for dialect generic
    ───╯
    ");

    assert_snapshot!(compile(r###"
    let g = a -> internal std.gte
    from t | filter (g x) && x <= 5
    "###).unwrap_err(), @"
    Error:
       ╭─[ :3:22 ]
       │
     3 │     from t | filter (g x) && x <= 5
       │                      ─┬─
       │                       ╰─── operator std.gte is not supported for dialect generic
    ───╯
    ");
}
