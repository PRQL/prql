use chumsky::input::{SliceInput, ValueInput};
use chumsky::prelude::*;

use crate::error::{Error, WithErrorInfo};
use crate::lexer::lr::SourceShifts;
use crate::parser::pr::*;
use crate::span::Span;

/// Parses the content of an interpolated string, whose token is at `token_span`
pub(crate) fn parse(
    string: String,
    token_span: Span,
    shifts: &SourceShifts,
) -> Result<Vec<InterpolateItem>, Vec<Error>> {
    let res = interpolated_parser().parse(string.as_str());

    let (output, errors) = res.into_output_errors();

    // chumsky's spans are byte offsets into the decoded content, but the rest of
    // the compiler counts chars in the source.
    let to_source = |byte_idx: usize| {
        token_span.start + shifts.source_offset(string[..byte_idx].chars().count())
    };

    if !errors.is_empty() {
        return Err(errors
            .into_iter()
            .map(|e| {
                // Adjust span to be relative to the source
                let span = Span {
                    start: to_source(e.span().start),
                    end: to_source(e.span().end),
                    source_id: token_span.source_id,
                };

                // Convert Rich error to our Error format
                // Custom error formatting for consistent user experience across all PRQL errors.
                // Chumsky's default format varies between versions and doesn't match our
                // "{label} expected {X}, but found {Y}" pattern used elsewhere.
                let message = {
                    // Get the label from contexts (most specific one)
                    let label = e.contexts().last().map(|(pat, _)| pat.to_string());

                    // Build expected list
                    let expected: Vec<_> = e.expected().map(|e| format!("{e}")).collect();
                    let expected_str = match expected.len() {
                        0 => String::new(),
                        1 => expected[0].clone(),
                        2 => format!("{} or {}", expected[0], expected[1]),
                        _ => format!(
                            "{}, or {}",
                            expected[..expected.len() - 1].join(", "),
                            expected.last().unwrap()
                        ),
                    };

                    // Format the found token consistently: quote actual tokens, but not "end of input"
                    let found = if let Some(f) = e.found() {
                        format!("\"{}\"", f)
                    } else {
                        "end of input".to_string()
                    };

                    if let Some(label) = label {
                        if expected_str.is_empty() {
                            format!("unexpected {found}")
                        } else {
                            format!("{label} expected {expected_str}, but found {found}")
                        }
                    } else if expected_str.is_empty() {
                        format!("unexpected {found}")
                    } else {
                        format!("expected {expected_str}, but found {found}")
                    }
                };

                WithErrorInfo::with_span(Error::new_simple(message), Some(span))
            })
            .collect());
    }

    // Adjust spans in the output to be relative to the source
    let adjusted_output = output
        .unwrap_or_default()
        .into_iter()
        .map(|item| match item {
            InterpolateItem::Expr { expr, format } => {
                let adjusted_expr = Box::new(Expr {
                    span: expr.span.map(|s| Span {
                        start: to_source(s.start),
                        end: to_source(s.end),
                        source_id: token_span.source_id,
                    }),
                    ..(*expr)
                });
                InterpolateItem::Expr {
                    expr: adjusted_expr,
                    format,
                }
            }
            InterpolateItem::String(s) => InterpolateItem::String(s),
        })
        .collect();

    Ok(adjusted_output)
}

fn interpolated_parser<'a, I>(
) -> impl Parser<'a, I, Vec<InterpolateItem>, extra::Err<Rich<'a, char, SimpleSpan>>>
where
    I: ValueInput<'a, Token = char, Span = SimpleSpan> + SliceInput<'a, Slice = &'a str>,
{
    let expr = interpolate_ident_part()
        .separated_by(just('.'))
        .at_least(1)
        .collect()
        .map(Ident::from_path)
        .map(ExprKind::Ident)
        .map_with(|kind, extra| {
            // Convert SimpleSpan to our Span type (will be adjusted in parse() function)
            let simple_span: SimpleSpan = extra.span();
            let span = Span {
                start: simple_span.start,
                end: simple_span.end,
                source_id: 0,
            };
            ExprKind::into_expr(kind, span)
        })
        .map(Box::new)
        .labelled("interpolated string variable")
        .then(
            just(':')
                .ignore_then(none_of('}').repeated().collect::<String>())
                .or_not(),
        )
        .delimited_by(just('{'), just('}'))
        .map(|(expr, format)| InterpolateItem::Expr { expr, format });

    // Convert double braces to single braces, and fail on any single braces.
    let string = just("{{")
        .to('{')
        .or(just("}}").to('}'))
        .or(none_of("{}"))
        .repeated()
        .at_least(1)
        .collect::<String>()
        .map(InterpolateItem::String);

    expr.or(string).repeated().collect().then_ignore(end())
}

pub(crate) fn interpolate_ident_part<'a, I>(
) -> impl Parser<'a, I, String, extra::Err<Rich<'a, char, SimpleSpan>>> + Clone
where
    I: ValueInput<'a, Token = char, Span = SimpleSpan> + SliceInput<'a, Slice = &'a str>,
{
    let plain = any()
        .filter(|c: &char| c.is_alphabetic() || *c == '_')
        .then(
            any()
                .filter(|c: &char| c.is_alphanumeric() || *c == '_')
                .repeated(),
        )
        .to_slice()
        .map(|s: &str| s.to_string())
        .labelled("interpolated string");

    let backticks = none_of('`')
        .repeated()
        .to_slice()
        .map(|s: &str| s.to_string())
        .delimited_by(just('`'), just('`'));

    plain.or(backticks.labelled("interp:backticks"))
}

#[test]
fn parse_interpolate() {
    use insta::assert_debug_snapshot;
    let token_span = Span::new(0, 0..0);

    assert_debug_snapshot!(
        parse("concat({a})".to_string(), token_span, &SourceShifts::default()).unwrap(),
    @r#"
    [
        String(
            "concat(",
        ),
        Expr {
            expr: Expr {
                kind: Ident(
                    [
                        "a",
                    ],
                ),
                span: Some(
                    0:10-11,
                ),
                alias: None,
                doc_comment: None,
            },
            format: None,
        },
        String(
            ")",
        ),
    ]
    "#);

    assert_debug_snapshot!(
        parse("print('{{hello}}')".to_string(), token_span, &SourceShifts::default()).unwrap(),
    @r#"
    [
        String(
            "print('{hello}')",
        ),
    ]
    "#);

    assert_debug_snapshot!(
        parse("concat('{{', a, '}}')".to_string(), token_span, &SourceShifts::default()).unwrap(),
    @r#"
    [
        String(
            "concat('{', a, '}')",
        ),
    ]
    "#);

    assert_debug_snapshot!(
        parse("concat('{{', {a}, '}}')".to_string(), token_span, &SourceShifts::default()).unwrap(),
    @r#"
    [
        String(
            "concat('{', ",
        ),
        Expr {
            expr: Expr {
                kind: Ident(
                    [
                        "a",
                    ],
                ),
                span: Some(
                    0:16-17,
                ),
                alias: None,
                doc_comment: None,
            },
            format: None,
        },
        String(
            ", '}')",
        ),
    ]
    "#);
}
