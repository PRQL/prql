//! Handling of Jinja templates
//!
//! dbt is using the following pipeline: `Jinja+SQL -> SQL -> execution`.
//!
//! To prevent messing up the templates, we have create the following pipeline:
//! ```
//! Jinja+PRQL -> Jinja+SQL -> SQL -> execution
//! ```
//!
//! But because prqlc does not (and should not) know how to handle Jinja,
//! we have to extract the interpolations, replace them something that is valid PRQL,
//! compile the query and inject interpolations back in.
//!
//! Unfortunately, this requires parsing Jinja.

use std::collections::HashMap;

use anyhow::Result;
use minijinja::{
    machinery::{Span, Token as JinjaToken},
    syntax::SyntaxConfig,
};
use prqlc::sql::Dialect;
use regex::Regex;
use sqlparser::tokenizer::{Location, Token, Tokenizer};

const ANCHOR_PREFIX: &str = "_jinja_";
/// Closes an anchor, so text that directly follows an interpolation (such as
/// the digits in `{{ ref('orders') }}2024`) can't merge into its id.
const ANCHOR_SUFFIX: &str = "_";

#[derive(Debug)]
pub enum JinjaBlock<'a> {
    Data(&'a str),
    Interpolation(Vec<(JinjaToken<'a>, Span)>),
}

#[derive(Default)]
pub struct JinjaContext<'a> {
    anchor_map: HashMap<String, &'a str>,
    header: Vec<&'a str>,
}

/// Parse source as Jinja template, extract all interpolations
/// and replace them with anchors.
pub fn pre_process(source: &str) -> Result<(String, JinjaContext<'_>)> {
    let mut blocks = Vec::new();
    let mut current_block = Vec::new();

    for res in minijinja::machinery::tokenize(source, false, SyntaxConfig::default()) {
        let (token, span) = res?;

        if let JinjaToken::TemplateData(data) = token {
            if !current_block.is_empty() {
                blocks.push(JinjaBlock::Interpolation(current_block));
                current_block = Vec::new();
            }
            blocks.push(JinjaBlock::Data(data))
        } else {
            current_block.push((token, span));
        }
    }
    if !current_block.is_empty() {
        blocks.push(JinjaBlock::Interpolation(current_block));
    }

    let mut anchored_source = String::new();
    let mut next_anchor_id = 0;
    let mut context = JinjaContext::default();
    for block in blocks {
        match block {
            JinjaBlock::Data(data) => anchored_source += data,
            JinjaBlock::Interpolation(block) => {
                let (tokens, spans): (Vec<_>, _) = block.into_iter().unzip();

                let source_span = find_span(source, spans);

                if let Some(JinjaToken::Ident("config" | "set")) = tokens.get(1) {
                    context.header.push(source_span);
                } else {
                    let id = format!("{ANCHOR_PREFIX}{next_anchor_id}{ANCHOR_SUFFIX}");
                    next_anchor_id += 1;

                    anchored_source += &id;

                    context.anchor_map.insert(id, source_span);
                }
            }
        }
    }

    Ok((anchored_source, context))
}

fn find_span(source: &str, spans: Vec<Span>) -> &str {
    let start = spans.first().unwrap();
    let end = spans.last().unwrap();

    // Span offsets are byte offsets into `source`, so the slice stays on char
    // boundaries even when `source` contains multi-byte characters.
    &source[start.start_offset as usize..end.end_offset as usize]
}

/// Replace anchors with their values.
///
/// `dialect` is the target the SQL was compiled for. Targets that quote every
/// identifier emit an anchor as `"_jinja_0"`; there the quotes belong to the
/// anchor, not to the template, so they're removed along with it.
pub fn post_process(source: &str, context: JinjaContext, dialect: Option<Dialect>) -> String {
    let mut res = String::new();

    for stmt in context.header {
        res += stmt;
        res += "\n";
    }

    let mut last_index = 0;
    for (start, end, value) in quoted_anchors(source, &context.anchor_map, dialect) {
        res += &replace_anchors(&source[last_index..start], &context.anchor_map);
        res += value;
        last_index = end;
    }
    res += &replace_anchors(&source[last_index..], &context.anchor_map);

    res
}

/// Replace each anchor in `source` with its value, wherever it appears.
fn replace_anchors(source: &str, anchor_map: &HashMap<String, &str>) -> String {
    let re = Regex::new(&format!(r"{ANCHOR_PREFIX}\d+{ANCHOR_SUFFIX}")).unwrap();

    let mut res = String::new();
    let mut last_index = 0;
    for cap in re.find_iter(source) {
        let anchor_id = cap.as_str();

        res += &source[last_index..cap.start()];
        res += anchor_map.get(anchor_id).unwrap_or(&anchor_id);

        last_index = cap.end();
    }
    res += &source[last_index..];
    res
}

/// Byte ranges of quoted identifiers whose entire contents are one anchor,
/// with the value that replaces each, in source order.
///
/// Only targets that quote every identifier (`IdentQuotingStyle::AlwaysQuoted`)
/// produce these. The SQL is tokenized with that target's rules, so quotes
/// inside a string literal or an escaped quote inside a longer identifier are
/// never taken for an anchor's own quotes.
fn quoted_anchors<'a>(
    source: &str,
    anchor_map: &HashMap<String, &'a str>,
    dialect: Option<Dialect>,
) -> Vec<(usize, usize, &'a str)> {
    let tokenizer_dialect: Box<dyn sqlparser::dialect::Dialect> = match dialect {
        Some(Dialect::Snowflake) => Box::new(sqlparser::dialect::SnowflakeDialect),
        Some(Dialect::Oracle) => Box::new(sqlparser::dialect::OracleDialect),
        _ => return Vec::new(),
    };

    // The SQL compiled successfully, but s-strings can hold anything. If it
    // can't be tokenized, fall back to replacing anchors in place.
    let Ok(tokens) = Tokenizer::new(tokenizer_dialect.as_ref(), source).tokenize_with_location()
    else {
        return Vec::new();
    };

    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    // `Location` counts lines and columns from 1, with columns in chars.
    let to_offset = |loc: Location| -> Option<usize> {
        let line_start = *line_starts.get((loc.line as usize).checked_sub(1)?)?;
        let column = (loc.column as usize).checked_sub(1)?;
        let in_line = source[line_start..]
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(source.len() - line_start))
            .nth(column)?;
        Some(line_start + in_line)
    };

    tokens
        .into_iter()
        .filter_map(|t| {
            let Token::Word(word) = &t.token else {
                return None;
            };
            if word.quote_style != Some('"') {
                return None;
            }
            let value = anchor_map.get(&word.value)?;
            let start = to_offset(t.span.start)?;
            let end = to_offset(t.span.end)?;
            // Only take the range if it's exactly the quoted anchor, so a
            // misreported span can't swallow neighbouring text.
            (source.get(start..end)? == format!("\"{}\"", word.value))
                .then_some((start, end, *value))
        })
        .collect()
}

#[cfg(test)]
mod test {
    use insta::assert_snapshot;
    use prqlc::sql::Dialect;
    use strum::IntoEnumIterator;

    use super::{post_process, pre_process, Span};

    #[test]
    fn test_find_span() {
        let text = "line 1\n  {{ foo }} line 2";

        assert_eq!(
            super::find_span(
                text,
                vec![
                    Span {
                        start_line: 2,
                        start_col: 2,
                        start_offset: 9,
                        end_line: 2,
                        end_col: 4,
                        end_offset: 11
                    },
                    Span {
                        start_line: 2,
                        start_col: 9,
                        start_offset: 16,
                        end_line: 2,
                        end_col: 11,
                        end_offset: 18
                    }
                ]
            ),
            "{{ foo }}"
        );
    }

    #[test]
    fn test_interpolation_at_line_start() {
        // An interpolation in the first column must capture only itself, not
        // everything from the start of the file.
        let src = "from a\n{{ foo }}\nfrom b = {{ bar }}";
        let (pre_proc_text, ctx) = pre_process(src).unwrap();
        insta::assert_yaml_snapshot!(pre_proc_text, @r#""from a\n_jinja_0_\nfrom b = _jinja_1_""#);
        insta::assert_yaml_snapshot!(ctx.anchor_map["_jinja_0_"], @r#""{{ foo }}""#);
        insta::assert_yaml_snapshot!(ctx.anchor_map["_jinja_1_"], @r#""{{ bar }}""#);
        let post_proc_text = post_process(&pre_proc_text, ctx, None);
        insta::assert_snapshot!(post_proc_text, @"
        from a
        {{ foo }}
        from b = {{ bar }}
        ");
    }

    #[test]
    fn test_pre_process() {
        let src = r###"from in_process = {{ source('salesforce', 'in_process') }}"###;
        let (pre_proc_text, ctx) = pre_process(src).unwrap();
        insta::assert_yaml_snapshot!(pre_proc_text, @"from in_process = _jinja_0_");
        insta::assert_yaml_snapshot!(ctx.anchor_map["_jinja_0_"], @r#""{{ source('salesforce', 'in_process') }}""#);
    }

    #[test]
    fn test_post_process() {
        let src = r###"from in_process = {{ source('salesforce', 'in_process') }}"###;
        let (pre_proc_text, ctx) = pre_process(src).unwrap();
        let post_proc_text = post_process(&pre_proc_text, ctx, None);
        insta::assert_yaml_snapshot!(post_proc_text, @r#""from in_process = {{ source('salesforce', 'in_process') }}""#);
    }

    #[test]
    fn test_non_ascii_before_interpolation() {
        // Non-ASCII bytes before an interpolation must not cause a panic or a
        // corrupted span. `é` is two bytes but one char, so a char-indexed
        // slice would land mid-character.
        let src = r###"from café = {{ source('salesforce', 'in_process') }}"###;
        let (pre_proc_text, ctx) = pre_process(src).unwrap();
        insta::assert_yaml_snapshot!(pre_proc_text, @"from café = _jinja_0_");
        insta::assert_yaml_snapshot!(ctx.anchor_map["_jinja_0_"], @r#""{{ source('salesforce', 'in_process') }}""#);
    }

    fn compile_with_jinja(src: &str, opt: &prqlc::Options) -> String {
        let (prql, ctx) = pre_process(src).unwrap();
        let sql = prqlc::compile(&prql, opt).unwrap();
        let dialect = crate::cli::watch::target_dialect(&prql, opt);
        post_process(&sql, ctx, dialect)
    }

    fn opts() -> prqlc::Options {
        prqlc::Options::default().no_signature()
    }

    /// `post_process` on hand-written SQL, with `_jinja_0_` standing for
    /// `{{ var('n') }}`.
    fn post_process_one(sql: &str, dialect: Dialect) -> String {
        let (_, ctx) = pre_process("{{ var('n') }}").unwrap();
        post_process(sql, ctx, Some(dialect))
    }

    #[test]
    fn test_interpolation_followed_by_digits() {
        assert_snapshot!(compile_with_jinja("from {{ ref('orders') }}2024", &opts()), @"
        SELECT
          *
        FROM
          {{ ref('orders') }}2024
        ");
    }

    #[test]
    fn test_interpolation_not_quoted_on_snowflake() {
        let src =
            "prql target:sql.snowflake\nfrom {{ ref('orders') }}\nfilter amount > {{ var('min') }}";
        assert_snapshot!(compile_with_jinja(src, &opts()), @r#"
        SELECT
          *
        FROM
          {{ ref('orders') }}
        WHERE
          "amount" > {{ var('min') }}
        "#);
    }

    #[test]
    fn test_interpolation_not_quoted_on_oracle() {
        let src =
            "prql target:sql.oracle\nfrom {{ ref('orders') }}\nfilter amount > {{ var('min') }}";
        assert_snapshot!(compile_with_jinja(src, &opts()), @r#"
        SELECT
          *
        FROM
          {{ ref('orders') }}
        WHERE
          "amount" > {{ var('min') }}
        "#);
    }

    #[test]
    fn test_target_from_options() {
        let opt = opts().with_target(prqlc::Target::Sql(Some(Dialect::Snowflake)));
        assert_snapshot!(compile_with_jinja("from {{ ref('orders') }}", &opt), @"
        SELECT
          *
        FROM
          {{ ref('orders') }}
        ");
    }

    /// No target leaves an interpolation inside identifier quotes.
    #[test]
    fn test_no_dialect_quotes_interpolation() {
        for dialect in Dialect::iter() {
            let src = format!("prql target:sql.{dialect}\nfrom {{{{ ref('orders') }}}}");
            let sql = compile_with_jinja(&src, &opts());
            assert!(
                sql.contains("FROM\n  {{ ref('orders') }}"),
                "{dialect}: {sql}"
            );
        }
    }

    #[test]
    fn test_quotes_in_string_literal_kept() {
        let src = r#"prql target:sql.snowflake
from t
select {x = s"""'"{{ var('n') }}"'""", y = {{ var('y') }}}"#;
        assert_snapshot!(compile_with_jinja(src, &opts()), @r#"
        SELECT
          '"{{ var('n') }}"' AS "x",
          {{ var('y') }} AS "y"
        FROM
          "t"
        "#);
    }

    #[test]
    fn test_snowflake_literals_kept() {
        // Backslash-escaped quote in a literal, a dollar-quoted literal, and
        // an identifier holding more than the anchor.
        assert_snapshot!(post_process_one(
            r#"SELECT 'it\'s "_jinja_0_"' AS a, $$"_jinja_0_"$$ AS b, "_jinja_0_""suffix" AS c, "_jinja_0_" AS d FROM t"#,
            Dialect::Snowflake,
        ), @r#"SELECT 'it\'s "{{ var('n') }}"' AS a, $$"{{ var('n') }}"$$ AS b, "{{ var('n') }}""suffix" AS c, {{ var('n') }} AS d FROM t"#);
    }

    #[test]
    fn test_oracle_literals_kept() {
        assert_snapshot!(post_process_one(
            r#"SELECT 'it''s "_jinja_0_"' AS a, q'["_jinja_0_"]' AS b, "_jinja_0_" AS c FROM t"#,
            Dialect::Oracle,
        ), @r#"SELECT 'it''s "{{ var('n') }}"' AS a, q'["{{ var('n') }}"]' AS b, {{ var('n') }} AS c FROM t"#);
    }

    #[test]
    fn test_non_ascii_before_quoted_anchor() {
        assert_snapshot!(post_process_one(
            "SELECT 'café'\n  , \"_jinja_0_\" AS d FROM t",
            Dialect::Snowflake,
        ), @"
        SELECT 'café'
          , {{ var('n') }} AS d FROM t
        ");
    }

    #[test]
    fn test_config_interpolation() {
        let src = r###"{{ config(materialized = "table") }}\nfrom in_process = {{ source('salesforce', 'in_process') }}"###;
        let (pre_proc_text, ctx) = pre_process(src).unwrap();
        insta::assert_yaml_snapshot!(ctx.header, @r#"- "{{ config(materialized = \"table\") }}""#);
        let post_proc_text = post_process(&pre_proc_text, ctx, None);
        insta::assert_yaml_snapshot!(post_proc_text, @r#""{{ config(materialized = \"table\") }}\n\\nfrom in_process = {{ source('salesforce', 'in_process') }}""#);
    }
}
