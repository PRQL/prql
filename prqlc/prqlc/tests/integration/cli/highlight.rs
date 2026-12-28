use insta_cmd::assert_cmd_snapshot;

use super::prqlc_command;

#[test]
fn highlight() {
    // (Colors don't show because they're disabled; we could have a test
    // that forces them to show?)
    assert_cmd_snapshot!(prqlc_command().args(["experimental", "highlight"]).pass_stdin(r#"
        from tracks
        filter artist == "Bob Marley"                 # Each line transforms the previous result
        aggregate {                                   # `aggregate` reduces each column to a value
          plays    = sum plays,
          longest  = max length,
          shortest = min length,                      # Trailing commas are allowed
        }

        "#), @r#"
        success: true
        exit_code: 0
        ----- stdout -----

                from tracks
                filter artist == "Bob Marley"                 # Each line transforms the previous result
                aggregate {                                   # `aggregate` reduces each column to a value
                  plays    = sum plays,
                  longest  = max length,
                  shortest = min length,                      # Trailing commas are allowed
                }


        ----- stderr -----
        "#);
}

/// The whitespace around `..` is part of the range token's span, and it
/// decides whether the range binds — `take 1..5` compiles, `take 1 .. 5`
/// doesn't — so highlighting has to preserve it rather than print a bare
/// `..`.
///
/// The final line is the one lossy case: when both sides are unbound the
/// span records the total width but not how it splits, so asymmetric
/// spacing is re-centred. The width and the binding still round-trip.
#[test]
fn highlight_range_whitespace() {
    assert_cmd_snapshot!(prqlc_command().args(["experimental", "highlight"]).pass_stdin(r#"from x
take 1..5
take 1 .. 5
take 1   ..5
take 1..   5
take 1  ..  5
take 1    ..  5
"#), @r"
        success: true
        exit_code: 0
        ----- stdout -----
        from x
        take 1..5
        take 1 .. 5
        take 1   ..5
        take 1..   5
        take 1  ..  5
        take 1   ..   5

        ----- stderr -----
        ");
}

/// A param's `$` is what makes it a param — `take $1` and `take 1` are
/// different programs — so highlighting has to keep it.
#[test]
fn highlight_param() {
    assert_cmd_snapshot!(prqlc_command().args(["experimental", "highlight"]).pass_stdin(r#"from x
filter id == $1
take $limit
"#), @"
        success: true
        exit_code: 0
        ----- stdout -----
        from x
        filter id == $1
        take $limit

        ----- stderr -----
        ");
}

/// The lexer drops a quoted ident's backticks; `from my tbl` isn't the
/// program that was highlighted.
#[test]
fn highlight_quoted_ident() {
    assert_cmd_snapshot!(prqlc_command().args(["experimental", "highlight"]).pass_stdin(r#"from `my tbl`
select {`a b`, `x.y`, c, `ééé`, café}
"#), @"
        success: true
        exit_code: 0
        ----- stdout -----
        from `my tbl`
        select {`a b`, `x.y`, c, `ééé`, café}

        ----- stderr -----
        ");
}
