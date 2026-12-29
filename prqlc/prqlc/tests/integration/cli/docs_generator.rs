use insta_cmd::assert_cmd_snapshot;

use super::prqlc_command;

#[test]
fn generate_html_docs() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r"
        #! This is the x function.
        let x = arg1 arg2 -> c
        let fn_returns_array = -> <array> array
        let fn_returns_bool = -> <bool> true
        let fn_returns_float = -> <float> float
        let fn_returns_int = -> <int> 0
        let fn_returns_text = -> <text> 'text'

        module foo {}

        type user_id = int
        ";

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc", "--format=html"]).pass_stdin(input), @r##"
        success: true
        exit_code: 0
        ----- stdout -----
        <!doctype html>
        <html lang="en">
          <head>
            <meta charset="utf-8">
            <meta name="viewport" content="width=device-width, initial-scale=1">
            <meta name="keywords" content="prql">
            <meta name="generator" content="prqlc 0.13.15">
            <link href="https://cdn.jsdelivr.net/npm/bootstrap@5.3.2/dist/css/bootstrap.min.css" rel="stylesheet" integrity="sha384-T3c6CoIi6uLrA9TneNEoa7RxnatzjcDSCmG1MXxSR1GAsXEV/Dwwykc2MPK8M2HN" crossorigin="anonymous">
            <title>PRQL Docs</title>
          </head>
          <body>
            <header class="bg-body-tertiary">
              <div class="container">
                <h1>Documentation</h1>
              </div>
            </header>
            <main class="container">
              <h2>Functions</h2>
        <ul>
          <li><a href="#fn-x">x</a></li>
          <li><a href="#fn-fn_returns_array">fn_returns_array</a></li>
          <li><a href="#fn-fn_returns_bool">fn_returns_bool</a></li>
          <li><a href="#fn-fn_returns_float">fn_returns_float</a></li>
          <li><a href="#fn-fn_returns_int">fn_returns_int</a></li>
          <li><a href="#fn-fn_returns_text">fn_returns_text</a></li>
        </ul>

        <h2>Types</h2>
        <ul>
          <li><code>user_id</code> – <code>int</code></li>
        </ul>
        <h2>Modules</h2>
        <ul>
          <li>foo</li>
        </ul>
        <section>
          <h3 id="fn-x">x</h3>
        <div class="ms-3">
          <p> This is the x function.</p>
          <h4 class="h6">Parameters</h4>
          <ul>
            <li><var>arg1</var></li>
            <li><var>arg2</var></li>
          </ul>
        </div>
        </section>
        <section>
          <h3 id="fn-fn_returns_array">fn_returns_array</h3>
        <div class="ms-3">
          <h4 class="h6">Returns</h4>
          <p><code>array</code></p>
        </div>
        </section>
        <section>
          <h3 id="fn-fn_returns_bool">fn_returns_bool</h3>
        <div class="ms-3">
          <h4 class="h6">Returns</h4>
          <p><code>bool</code></p>
        </div>
        </section>
        <section>
          <h3 id="fn-fn_returns_float">fn_returns_float</h3>
        <div class="ms-3">
          <h4 class="h6">Returns</h4>
          <p><code>float</code></p>
        </div>
        </section>
        <section>
          <h3 id="fn-fn_returns_int">fn_returns_int</h3>
        <div class="ms-3">
          <h4 class="h6">Returns</h4>
          <p><code>int</code></p>
        </div>
        </section>
        <section>
          <h3 id="fn-fn_returns_text">fn_returns_text</h3>
        <div class="ms-3">
          <h4 class="h6">Returns</h4>
          <p><code>text</code></p>
        </div>
        </section>

            </main>
            <footer class="container border-top">
              <small class="text-body-secondary">Generated with <a href="https://prql-lang.org/" rel="external" target="_blank">prqlc</a> 0.13.15.</small>
            </footer>
          </body>
        </html>

        ----- stderr -----
        "##);
}

#[test]
fn generate_markdown_docs() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r"
        #! This is the x function.
        let x = arg1 arg2 -> c
        let fn_returns_array = -> <array> array
        let fn_returns_bool = -> <bool> true
        let fn_returns_float = -> <float> float
        let fn_returns_int = -> <int> 0
        let fn_returns_text = -> <text> 'text'

        module foo {}

        type user_id = int
        ";

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc"]).pass_stdin(input), @"
        success: true
        exit_code: 0
        ----- stdout -----
        # Documentation

        ## Functions
        * [x](#x)
        * [fn_returns_array](#fn_returns_array)
        * [fn_returns_bool](#fn_returns_bool)
        * [fn_returns_float](#fn_returns_float)
        * [fn_returns_int](#fn_returns_int)
        * [fn_returns_text](#fn_returns_text)

        ## Types
        * `user_id` – `int`

        ## Modules
        * foo

        ### x
        This is the x function.

        #### Parameters
        * *arg1*
        * *arg2*


        ### fn_returns_array

        #### Returns
        `array`

        ### fn_returns_bool

        #### Returns
        `bool`

        ### fn_returns_float

        #### Returns
        `float`

        ### fn_returns_int

        #### Returns
        `int`

        ### fn_returns_text

        #### Returns
        `text`



        Generated with [prqlc](https://prql-lang.org/) 0.13.15.

        ----- stderr -----
        ");
}

/// A `main` pipeline (or any non-`let` var-def) must not appear in the
/// Functions index, since no detail section / anchor is generated for it.
/// Regression test for the dangling `#fn-main` link.
#[test]
fn generate_docs_excludes_main_pipeline() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r"
        let f = a -> a
        from employees | select {name}
        ";

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc"]).pass_stdin(input), @"
        success: true
        exit_code: 0
        ----- stdout -----
        # Documentation

        ## Functions
        * [f](#f)

        ### f

        #### Parameters
        * *a*




        Generated with [prqlc](https://prql-lang.org/) 0.13.15.

        ----- stderr -----
        ");
}

/// Doc comments are free-form prose and backtick-quoted names are
/// near-arbitrary, so `<`, `>`, `&` and quotes reach the HTML generator
/// verbatim. Before escaping they were interpolated raw, which both mangled
/// ordinary prose like `a < b` and let a doc comment inject arbitrary markup
/// into the generated page. A name is interpolated into the `id` and `href`
/// attributes as well as into element content, so both paths are covered.
#[test]
fn generate_html_docs_escapes_html() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r#"
        #! True when a < b & not c > d <img src="x" onerror='alert(1)'>
        let cmp = a b -> a

        #! A quoted name reaches the id and href attributes.
        let `a<b"c` = x `y>z`:false -> x
        "#;

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc", "--format=html"]).pass_stdin(input), @r##"
        success: true
        exit_code: 0
        ----- stdout -----
        <!doctype html>
        <html lang="en">
          <head>
            <meta charset="utf-8">
            <meta name="viewport" content="width=device-width, initial-scale=1">
            <meta name="keywords" content="prql">
            <meta name="generator" content="prqlc 0.13.15">
            <link href="https://cdn.jsdelivr.net/npm/bootstrap@5.3.2/dist/css/bootstrap.min.css" rel="stylesheet" integrity="sha384-T3c6CoIi6uLrA9TneNEoa7RxnatzjcDSCmG1MXxSR1GAsXEV/Dwwykc2MPK8M2HN" crossorigin="anonymous">
            <title>PRQL Docs</title>
          </head>
          <body>
            <header class="bg-body-tertiary">
              <div class="container">
                <h1>Documentation</h1>
              </div>
            </header>
            <main class="container">
              <h2>Functions</h2>
        <ul>
          <li><a href="#fn-cmp">cmp</a></li>
          <li><a href="#fn-a&lt;b&quot;c">a&lt;b&quot;c</a></li>
        </ul>

        <section>
          <h3 id="fn-cmp">cmp</h3>
        <div class="ms-3">
          <p> True when a &lt; b &amp; not c &gt; d &lt;img src=&quot;x&quot; onerror=&#39;alert(1)&#39;&gt;</p>
          <h4 class="h6">Parameters</h4>
          <ul>
            <li><var>a</var></li>
            <li><var>b</var></li>
          </ul>
        </div>
        </section>
        <section>
          <h3 id="fn-a&lt;b&quot;c">a&lt;b&quot;c</h3>
        <div class="ms-3">
          <p> A quoted name reaches the id and href attributes.</p>
          <h4 class="h6">Parameters</h4>
          <ul>
            <li><var>x</var></li>
          </ul>
          <h4 class="h6">Named parameters</h4>
          <ul>
            <li><var>y&gt;z</var></li>
          </ul>
        </div>
        </section>

            </main>
            <footer class="container border-top">
              <small class="text-body-secondary">Generated with <a href="https://prql-lang.org/" rel="external" target="_blank">prqlc</a> 0.13.15.</small>
            </footer>
          </body>
        </html>

        ----- stderr -----
        "##);
}

/// Only `let`s bound to a function are functions; a Markdown link targets the
/// slug of its heading, not the raw name; and types are written as PRQL rather
/// than as their Rust `Debug` form.
#[test]
fn generate_markdown_docs_non_functions_anchors_and_types() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r"
        let a = 5
        let `my f?` = func x -> x
        let g = -> <{a = int}> {a = 1}
        type t = {a = int}
        type u = {`my col` = int}
        ";

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc"]).pass_stdin(input), @"
    success: true
    exit_code: 0
    ----- stdout -----
    # Documentation

    ## Functions
    * [my f?](#my-f)
    * [g](#g)

    ## Types
    * `t` – `{a = int}`
    * `u` – ``{`my col` = int}``

    ### my f?

    #### Parameters
    * *x*


    ### g

    #### Returns
    `{a = int}`



    Generated with [prqlc](https://prql-lang.org/) 0.13.15.

    ----- stderr -----
    ");
}

/// The HTML generator shares the function predicate and the type rendering.
#[test]
fn generate_html_docs_non_functions_and_types() {
    std::env::set_var("PRQL_VERSION_OVERRIDE", env!("CARGO_PKG_VERSION"));

    let input = r"
        let a = 5
        let f = x -> x
        let g = -> <{a = int}> {a = 1}
        type t = {a = int, b = text}
        ";

    assert_cmd_snapshot!(prqlc_command().args(["experimental", "doc", "--format=html"]).pass_stdin(input), @r##"
    success: true
    exit_code: 0
    ----- stdout -----
    <!doctype html>
    <html lang="en">
      <head>
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <meta name="keywords" content="prql">
        <meta name="generator" content="prqlc 0.13.15">
        <link href="https://cdn.jsdelivr.net/npm/bootstrap@5.3.2/dist/css/bootstrap.min.css" rel="stylesheet" integrity="sha384-T3c6CoIi6uLrA9TneNEoa7RxnatzjcDSCmG1MXxSR1GAsXEV/Dwwykc2MPK8M2HN" crossorigin="anonymous">
        <title>PRQL Docs</title>
      </head>
      <body>
        <header class="bg-body-tertiary">
          <div class="container">
            <h1>Documentation</h1>
          </div>
        </header>
        <main class="container">
          <h2>Functions</h2>
    <ul>
      <li><a href="#fn-f">f</a></li>
      <li><a href="#fn-g">g</a></li>
    </ul>

    <h2>Types</h2>
    <ul>
      <li><code>t</code> – <code>{a = int, b = text}</code></li>
    </ul>
    <section>
      <h3 id="fn-f">f</h3>
    <div class="ms-3">
      <h4 class="h6">Parameters</h4>
      <ul>
        <li><var>x</var></li>
      </ul>
    </div>
    </section>
    <section>
      <h3 id="fn-g">g</h3>
    <div class="ms-3">
      <h4 class="h6">Returns</h4>
      <p><code>{a = int}</code></p>
    </div>
    </section>

        </main>
        <footer class="container border-top">
          <small class="text-body-secondary">Generated with <a href="https://prql-lang.org/" rel="external" target="_blank">prqlc</a> 0.13.15.</small>
        </footer>
      </body>
    </html>

    ----- stderr -----
    "##);
}
