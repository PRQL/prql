use chumsky::Parser;
use insta::assert_debug_snapshot;
use insta::assert_snapshot;

use crate::lexer::lr::{Literal, TokenKind, Tokens, ValueAndUnit};
use crate::lexer::{lex_source, lex_source_recovery, lexer, literal, quoted_string};

#[test]
fn line_wrap() {
    fn test_line_wrap_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_eq!(
        format!(
            "{}",
            TokenKind::LineWrap(vec![TokenKind::Comment(" a comment".to_string())])
        ),
        r#"
\ # a comment
"#
    );

    // Basic line wrap test
    assert_debug_snapshot!(test_line_wrap_tokens(r"5 +
    \ 3 "), @"
    Tokens(
        [
            0..1: Literal(Integer(5)),
            2..3: Control('+'),
            3..9: LineWrap([]),
            10..11: Literal(Integer(3)),
        ],
    )
    ");

    // Comments in line wrap test
    assert_debug_snapshot!(test_line_wrap_tokens(r"5 +
# comment
   # comment with whitespace
  \ 3 "), @r#"
    Tokens(
        [
            0..1: Literal(Integer(5)),
            2..3: Control('+'),
            3..46: LineWrap([Comment(" comment"), Comment(" comment with whitespace")]),
            47..48: Literal(Integer(3)),
        ],
    )
    "#);
}

#[test]
fn numbers() {
    fn test_number_parsing(input: &str, expected: Literal) {
        assert_eq!(literal().parse(input).output().unwrap(), &expected);
    }

    // Binary notation
    test_number_parsing("0b1111000011110000", Literal::Integer(61680));
    test_number_parsing("0b_1111000011110000", Literal::Integer(61680));

    // Hexadecimal notation
    test_number_parsing("0xff", Literal::Integer(255));
    test_number_parsing("0x_deadbeef", Literal::Integer(3735928559));

    // Octal notation
    test_number_parsing("0o777", Literal::Integer(511));

    // Underscores between digits
    test_number_parsing("0b1111_0000", Literal::Integer(0b1111_0000));
    test_number_parsing(
        "0b_1111_0000_1111_0000",
        Literal::Integer(0b1111_0000_1111_0000),
    );
    test_number_parsing("0xdead_beef", Literal::Integer(0xdead_beef));
    test_number_parsing("0o17_7", Literal::Integer(0o177));

    // Every digit is read, up to the largest i64
    test_number_parsing("0xffffffffffff1", Literal::Integer(0xffffffffffff1));
    test_number_parsing("0x7fffffffffffffff", Literal::Integer(i64::MAX));
    test_number_parsing("0o7777777777777", Literal::Integer(0o7777777777777));
    test_number_parsing(
        "0b111111111111111111111111111111111",
        Literal::Integer(0b111111111111111111111111111111111),
    );
}

#[test]
fn digit_separators() {
    // A `_` is accepted only between two digits, in every kind of number
    let lexes = |input: &str| literal().parse(input).into_result().unwrap();
    assert_eq!(lexes("1_000"), Literal::Integer(1000));
    assert_eq!(lexes("1_000.000_5"), Literal::Float(1000.0005));
    assert_eq!(
        lexes("1_000days"),
        Literal::ValueAndUnit(ValueAndUnit {
            n: 1000,
            unit: "days".to_string()
        })
    );
    assert_eq!(lexes("0xf_f"), Literal::Integer(255));
    // One `_` straight after a prefix is also accepted
    assert_eq!(lexes("0x_ff"), Literal::Integer(255));
    assert_eq!(lexes("0b_1_0"), Literal::Integer(2));

    // Trailing, doubled or misplaced underscores are lexer errors rather than
    // a number followed by an identifier
    let rejected = [
        "0xff_",
        "0xf__f",
        "0x__ff",
        "0x_",
        "0b1_",
        "0o7__7",
        "1__000",
        "1_",
        "1_.5",
        "1._5",
        "1.5_",
        "1__000days",
        "1_days",
    ];
    let found = rejected
        .iter()
        .map(|input| {
            let errors = lex_source(input).unwrap_err();
            format!("{input}: {:?}", errors[0].reason)
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_snapshot!(found, @r#"
    0xff_: Unexpected { found: "'ff_'" }
    0xf__f: Unexpected { found: "'f__f'" }
    0x__ff: Unexpected { found: "'__ff'" }
    0x_: Unexpected { found: "'_'" }
    0b1_: Unexpected { found: "'1_'" }
    0o7__7: Unexpected { found: "'7__7'" }
    1__000: Unexpected { found: "'1__000'" }
    1_: Unexpected { found: "'1_'" }
    1_.5: Unexpected { found: "'1_.5'" }
    1._5: Unexpected { found: "'1._5'" }
    1.5_: Unexpected { found: "'1.5_'" }
    1__000days: Unexpected { found: "'1__000days'" }
    1_days: Unexpected { found: "'1_days'" }
    "#);
}

#[test]
fn decimal_numbers_out_of_range() {
    // An interval too large for an i64, or a float that overflows to
    // infinity, is an error rather than a different value.
    let found = |input: &str| {
        lex_source(input)
            .unwrap_err()
            .into_iter()
            .map(|e| format!("{:?} at {:?}", e.reason, e.span))
            .collect::<Vec<_>>()
    };
    assert_debug_snapshot!(found("99999999999999999999days"), @r#"
    [
        "Unexpected { found: \"'99999999999999999999days'\" } at Some(0:0-24)",
    ]
    "#);
    assert_debug_snapshot!(found("1e400"), @r#"
    [
        "Unexpected { found: \"'1e400'\" } at Some(0:0-5)",
    ]
    "#);

    // The largest values that fit still lex
    let lexes = |input: &str| literal().parse(input).into_result().unwrap();
    assert_eq!(lexes("9223372036854775807"), Literal::Integer(i64::MAX));
    assert_eq!(lexes("1e308"), Literal::Float(1e308));
    assert_eq!(lexes("99999999999999999999.0"), Literal::Float(1e20));
    // A whole number too large for an i64 falls back to a float
    assert_eq!(lexes("99999999999999999999"), Literal::Float(1e20));
    assert_eq!(
        lexes("9223372036854775807days"),
        Literal::ValueAndUnit(ValueAndUnit {
            n: i64::MAX,
            unit: "days".to_string()
        })
    );
}

#[test]
fn numbers_out_of_range() {
    // A literal too large for an i64 is an error, not some other number.
    assert_debug_snapshot!(lex_source("0x8000000000000000").unwrap_err(), @r#"
    [
        Error {
            kind: Error,
            span: Some(
                0:2-18,
            ),
            reason: Unexpected {
                found: "'8000000000000000'",
            },
            hints: [],
            code: None,
        },
    ]
    "#);
}

#[test]
fn debug_display() {
    fn test_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_debug_snapshot!(test_tokens("5 + 3"), @"
    Tokens(
        [
            0..1: Literal(Integer(5)),
            2..3: Control('+'),
            4..5: Literal(Integer(3)),
        ],
    )
    ");
}

#[test]
fn comment() {
    // The format rendering test can be shared since it's independent of Chumsky
    assert_snapshot!(TokenKind::Comment(" This is a single-line comment".to_string()), 
                    @"# This is a single-line comment");

    // For the parser test, we use a unified function
    fn test_comment_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_debug_snapshot!(test_comment_tokens("# comment\n# second line"), @r#"
    Tokens(
        [
            0..9: Comment(" comment"),
            9..10: NewLine,
            10..23: Comment(" second line"),
        ],
    )
    "#);
}

#[test]
fn doc_comment() {
    // Unified function to test doccomment tokens
    fn test_doc_comment_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_debug_snapshot!(test_doc_comment_tokens("#! docs"), @r#"
    Tokens(
        [
            0..7: DocComment(" docs"),
        ],
    )
    "#);
}

#[test]
fn quotes() {
    fn test_basic_string(input: &str, escaped: bool, expected_str: &str) {
        let parse_result = quoted_string(escaped).parse(input);
        if let Some(result) = parse_result.output() {
            assert_eq!(result, expected_str);
        } else {
            panic!("Failed to parse string: {:?}", input);
        }
    }

    test_basic_string(r#"'aoeu'"#, false, "aoeu");
    test_basic_string(r#"''"#, true, "");
    test_basic_string(r#""hello""#, true, "hello");
    test_basic_string(r#""hello\nworld""#, true, "hello\nworld");

    // Test escaped quotes
    let basic_escaped = r#""hello\\""#; // Test just a backslash escape
    test_basic_string(basic_escaped, true, "hello\\");

    // Triple-quoted string tests
    test_basic_string(r#"'''aoeu'''"#, false, "aoeu");
    test_basic_string(r#""""aoeu""""#, true, "aoeu");

    // Add more tests for our implementation
    test_basic_string(r#""hello world""#, true, "hello world");

    // Hex and unicode escapes
    test_basic_string(r#""\x41""#, true, "A");
    test_basic_string(r#""\u{41}""#, true, "A");
    test_basic_string(r#""\u{1F600}""#, true, "\u{1F600}");

    // Malformed hex and unicode escapes keep their text, like an unknown escape
    // does, rather than dropping or inventing characters
    test_basic_string(r#""\x4g""#, true, "x4g");
    test_basic_string(r#""\x""#, true, "x");
    test_basic_string(r#""\u{}z""#, true, "u{}z");
    test_basic_string(r#""\u{41""#, true, "u{41");
    test_basic_string(r#""\u{41 }""#, true, "u{41 }");
    test_basic_string(r#""\u{1234567}""#, true, "u{1234567}");
    test_basic_string(r#""\u{110000}""#, true, "u{110000}");
    test_basic_string(r#""\u{D800}""#, true, "u{D800}");
}

#[test]
fn interpolated_strings() {
    // Helper function to test interpolated string tokens
    fn test_interpolation_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    // Test s-string and f-string with regular quotes
    assert_debug_snapshot!(test_interpolation_tokens(r#"s"Hello {name}""#), @r#"
    Tokens(
        [
            0..15: Interpolation('s', "Hello {name}", SourceShifts([])),
        ],
    )
    "#);

    // Test s-string with triple quotes (important for multi-line SQL in s-strings)
    assert_debug_snapshot!(test_interpolation_tokens(r#"s"""SELECT * FROM table WHERE id = {id}""" "#), @r#"
    Tokens(
        [
            0..42: Interpolation('s', "SELECT * FROM table WHERE id = {id}", SourceShifts([(0, 2)])),
        ],
    )
    "#);

    // Test s-string with escaped quotes (issue #5494 regression)
    assert_debug_snapshot!(test_interpolation_tokens(r#"s"SELECT \"col1 foo\"""#), @r#"
    Tokens(
        [
            0..22: Interpolation('s', "SELECT \"col1 foo\"", SourceShifts([(8, 1), (17, 1)])),
        ],
    )
    "#);

    // Escapes of different lengths inside triple quotes
    assert_debug_snapshot!(test_interpolation_tokens(r#"f"""\t\u{1F600}é\é{x}""""#), @r#"
    Tokens(
        [
            0..26: Interpolation('f', "\t😀éé{x}", SourceShifts([(0, 2), (1, 1), (2, 8), (4, 1)])),
        ],
    )
    "#);
}

#[test]
fn timestamp_tests() {
    // Helper function to test tokens with timestamps
    fn test_timestamp_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    // Test timestamp with timezone format -08:00 (with colon)
    assert_debug_snapshot!(test_timestamp_tokens("@2020-01-01T13:19:55-08:00"), @r#"
    Tokens(
        [
            0..26: Literal(Timestamp("2020-01-01T13:19:55-0800")),
        ],
    )
    "#);

    // Test timestamp with timezone format Z
    assert_debug_snapshot!(test_timestamp_tokens("@2020-01-02T21:19:55Z"), @r#"
    Tokens(
        [
            0..21: Literal(Timestamp("2020-01-02T21:19:55Z")),
        ],
    )
    "#);
}

#[test]
fn range() {
    fn test_range_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_debug_snapshot!(test_range_tokens("1..2"), @"
    Tokens(
        [
            0..1: Literal(Integer(1)),
            1..3: Range { bind_left: true, bind_right: true },
            3..4: Literal(Integer(2)),
        ],
    )
    ");

    assert_debug_snapshot!(test_range_tokens("..2"), @"
    Tokens(
        [
            0..2: Range { bind_left: true, bind_right: true },
            2..3: Literal(Integer(2)),
        ],
    )
    ");

    assert_debug_snapshot!(test_range_tokens("1.."), @"
    Tokens(
        [
            0..1: Literal(Integer(1)),
            1..3: Range { bind_left: true, bind_right: true },
        ],
    )
    ");

    let result = test_range_tokens("in ..5");

    // Just verify we have 3 tokens, with the right types and values
    assert_eq!(result.0.len(), 3);

    // Check token types
    assert!(matches!(result.0[0].kind, TokenKind::Ident(ref s) if s == "in"));
    assert!(matches!(result.0[1].kind, TokenKind::Range { .. }));
    assert!(matches!(
        result.0[2].kind,
        TokenKind::Literal(Literal::Integer(5))
    ));
}

#[test]
fn test_lex_source() {
    assert_debug_snapshot!(lex_source("5 + 3"), @"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..1: Literal(Integer(5)),
                2..3: Control('+'),
                4..5: Literal(Integer(3)),
            ],
        ),
    )
    ");

    let result = lex_source("^");
    assert!(result.is_err());
}

#[test]
fn test_annotation_tokens() {
    // Test basic annotation token
    let result = lex_source("@{binding_strength=1}");
    assert_debug_snapshot!(result, @r#"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..1: Annotate,
                1..2: Control('{'),
                2..18: Ident("binding_strength"),
                18..19: Control('='),
                19..20: Literal(Integer(1)),
                20..21: Control('}'),
            ],
        ),
    )
    "#);

    // Test multi-line annotation
    let result = lex_source(
        r#"
        @{binding_strength=1}
        let add = a b -> a + b
        "#,
    );
    assert_debug_snapshot!(result, @r#"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..1: NewLine,
                9..10: Annotate,
                10..11: Control('{'),
                11..27: Ident("binding_strength"),
                27..28: Control('='),
                28..29: Literal(Integer(1)),
                29..30: Control('}'),
                30..31: NewLine,
                39..42: Keyword("let"),
                43..46: Ident("add"),
                47..48: Control('='),
                49..50: Ident("a"),
                51..52: Ident("b"),
                53..55: ArrowThin,
                56..57: Ident("a"),
                58..59: Control('+'),
                60..61: Ident("b"),
                61..62: NewLine,
            ],
        ),
    )
    "#);
}

#[test]
fn test_issue_triple_quoted_with_double_quote() {
    // A triple-quoted string whose body contains both quote characters: the
    // lone `"` is content, and only the closing triple ends the literal.
    let input = r#""""
''
Canada
"

""""#;
    let result = lex_source(input);
    assert_debug_snapshot!(result, @r#"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..20: Literal(String("\n''\nCanada\n\"\n\n")),
            ],
        ),
    )
    "#);
}

#[test]
fn test_single_curly_quote() {
    // A curly quote isn't a string delimiter, so it's rejected outright — and
    // the span covers the one character, not its three UTF-8 bytes.
    let input = "’"; // U+2019 RIGHT SINGLE QUOTATION MARK

    let result = lex_source(input);

    assert_debug_snapshot!(result, @r#"
    Err(
        [
            Error {
                kind: Error,
                span: Some(
                    0:0-1,
                ),
                reason: Unexpected {
                    found: "'’'",
                },
                hints: [],
                code: None,
            },
        ],
    )
    "#);
}

#[test]
fn test_mississippi_curly_quotes() {
    // Test error reporting for curly quotes (U+2019)
    // This is the Mississippi test case from integration tests
    // NOTE: The quotes in this string are U+2019 RIGHT SINGLE QUOTATION MARK (curly quotes),
    // not U+0027 APOSTROPHE. Make sure your editor preserves them!
    let input = "Mississippi has four S’s and four I’s.";

    let result = lex_source(input);

    assert_debug_snapshot!(result, @r#"
    Err(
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
        ],
    )
    "#);
}

#[test]
fn test_interpolation_empty() {
    // An f-string opened but never closed: the error is reported at the end of
    // input rather than at the interpolation's `{`.
    let input = r#"from x | select f"{}"#;

    let result = lex_source(input);

    assert_debug_snapshot!(result, @r#"
    Err(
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
        ],
    )
    "#);
}

#[test]
fn raw_string_delimiters() {
    fn test_raw_string_tokens(input: &str) -> Tokens {
        Tokens(lexer().parse(input).output().unwrap().to_vec())
    }

    assert_debug_snapshot!(test_raw_string_tokens(r#"r"\n""#), @r#"
    Tokens(
        [
            0..5: Literal(RawString("\\n")),
        ],
    )
    "#);

    // The other quote character is content, not a delimiter.
    assert_debug_snapshot!(test_raw_string_tokens(r#"r"it's""#), @r#"
    Tokens(
        [
            0..7: Literal(RawString("it's")),
        ],
    )
    "#);
    assert_debug_snapshot!(test_raw_string_tokens(r#"r'say "hi"'"#), @r#"
    Tokens(
        [
            0..11: Literal(RawString("say \"hi\"")),
        ],
    )
    "#);

    // A closing quote that doesn't match the opening one doesn't close the
    // string, so these are unterminated rather than valid raw strings.
    assert_debug_snapshot!(lex_source(r#"r"hello'"#), @r#"
    Err(
        [
            Error {
                kind: Error,
                span: Some(
                    0:8-8,
                ),
                reason: Unexpected {
                    found: "end of input",
                },
                hints: [],
                code: None,
            },
        ],
    )
    "#);
    assert_debug_snapshot!(lex_source(r#"r'hello""#), @r#"
    Err(
        [
            Error {
                kind: Error,
                span: Some(
                    0:8-8,
                ),
                reason: Unexpected {
                    found: "end of input",
                },
                hints: [],
                code: None,
            },
        ],
    )
    "#);
}

/// `RESERVED_LITERALS` is hand-written next to `boolean()` / `null()`, so pin
/// it to what the lexer actually does: each entry must lex as a `Literal`
/// rather than an `Ident`, which is what makes it need backticks in codegen.
#[test]
fn test_reserved_literals_lex_as_literals() {
    for word in crate::lexer::RESERVED_LITERALS {
        let tokens = lexer().parse(word).output().unwrap().to_vec();
        assert!(
            matches!(tokens[0].kind, TokenKind::Literal(_)),
            "`{word}` lexed as {:?}, expected a Literal",
            tokens[0].kind
        );
    }
}

/// `lex_source_recovery` is the entry point `prqlc`'s parser uses, and the only
/// one that threads a `source_id` — hence the `1:` on the span below, where
/// `lex_source` hard-codes `0:`. Despite the name it doesn't resume after an
/// error, so the tokens come back as `None` rather than as the prefix it had
/// already lexed. Previously this function was called from two tests only to
/// print its output, so nothing asserted on it.
#[test]
fn recovery_returns_no_tokens_on_error() {
    let (tokens, errors) = lex_source_recovery("Mississippi has four S’s.", 1);

    assert_debug_snapshot!(tokens, @"None");
    assert_debug_snapshot!(errors, @r#"
    [
        Error {
            kind: Error,
            span: Some(
                1:22-23,
            ),
            reason: Unexpected {
                found: "'’'",
            },
            hints: [],
            code: None,
        },
    ]
    "#);
}

#[test]
fn test_lex_source_non_ascii_spans() {
    // Spans count chars, not bytes, so a multi-byte char doesn't shift the
    // spans of the tokens after it.
    assert_debug_snapshot!(lex_source("# é\nx 'ü' y"), @r#"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..3: Comment(" é"),
                3..4: NewLine,
                4..5: Ident("x"),
                6..9: Literal(String("ü")),
                10..11: Ident("y"),
            ],
        ),
    )
    "#);
}

#[test]
fn test_lex_param() {
    assert_debug_snapshot!(lex_source("$1 $foo_bar $a.b"), @r#"
    Ok(
        Tokens(
            [
                0..0: Start,
                0..2: Param("1"),
                3..11: Param("foo_bar"),
                12..16: Param("a.b"),
            ],
        ),
    )
    "#);
    // A `$` with no name after it isn't a parameter.
    assert_debug_snapshot!(lex_source("$"), @r#"
    Err(
        [
            Error {
                kind: Error,
                span: Some(
                    0:1-1,
                ),
                reason: Unexpected {
                    found: "end of input",
                },
                hints: [],
                code: None,
            },
        ],
    )
    "#);
}
