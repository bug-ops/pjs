//! Differential test: the Rust implementation against the Lean reference model.
//!
//! The Lean oracle (`formal/.lake/build/bin/oracle`, built by `lake build` in `formal/`) reads
//! one JSON request per line and answers `{"ok": <output>}` or `{"error": "<message>"}`. The
//! tests are ignored by default, so `cargo test` needs no Lean toolchain; run them with
//! `--ignored`. `FORMAL_ORACLE` overrides the binary path and `PROPTEST_CASES` the case count.

mod common;

use std::cell::{OnceCell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use common::{SPECIAL_KEYS, arb_path};
use pjs_formal_tests::{path_from_json, path_to_json};
use pjson_rs_domain::{JsonPath, PathSegment};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use serde_json::{Value, json};

/// Inputs on which Rust and the model once disagreed: `(op, JSON input)`, kept forever.
const REGRESSIONS: &[(Op, &str)] = &[];

/// An operation that both sides implement.
#[derive(Debug, Clone, Copy)]
enum Op {
    PathRender,
    PathParse,
}

impl Op {
    /// The name the oracle knows the operation by.
    fn name(self) -> &'static str {
        match self {
            Self::PathRender => "path_render",
            Self::PathParse => "path_parse",
        }
    }
}

/// The oracle gave no result, which says nothing about whether Rust and the model agree.
#[derive(Debug, thiserror::Error)]
enum OracleError {
    #[error("broken pipe to the oracle: {0}")]
    Io(#[from] std::io::Error),
    #[error("the oracle closed its output")]
    Closed,
    #[error("the oracle replied with invalid JSON: {0}")]
    NotJson(#[from] serde_json::Error),
    #[error("the oracle rejected the request: {0}")]
    Rejected(Value),
}

/// A running oracle process, killed when dropped.
struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Oracle {
    #[expect(
        clippy::expect_used,
        reason = "test helpers fail the test by panicking"
    )]
    fn spawn() -> Self {
        let path = std::env::var_os("FORMAL_ORACLE").map_or_else(
            || {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../formal/.lake/build/bin/oracle")
            },
            PathBuf::from,
        );
        let mut child = Command::new(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|err| {
                panic!(
                    "cannot start the Lean oracle at {}: {err}; run `lake build` in formal/",
                    path.display()
                )
            });
        let stdin = child.stdin.take().expect("oracle stdin is piped");
        let stdout = BufReader::new(child.stdout.take().expect("oracle stdout is piped"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    /// Runs `op` on the model.
    fn call(&mut self, op: Op, input: &Value) -> Result<Value, OracleError> {
        let request = json!({ "op": op.name(), "input": input });
        writeln!(self.stdin, "{request}")?;
        self.stdin.flush()?;
        let mut line = String::new();
        if self.stdout.read_line(&mut line)? == 0 {
            return Err(OracleError::Closed);
        }
        let mut reply: Value = serde_json::from_str(&line)?;
        match reply.get_mut("ok") {
            Some(output) => Ok(output.take()),
            None => Err(OracleError::Rejected(reply)),
        }
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs `op` on the Rust implementation, with the oracle's JSON input and output shapes.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn rust(op: Op, input: &Value) -> Value {
    match op {
        Op::PathRender => {
            let path = path_from_json(input).expect("input is a segment array");
            json!(path.to_string())
        }
        Op::PathParse => match input
            .as_str()
            .expect("input is a string")
            .parse::<JsonPath>()
        {
            Ok(path) => path_to_json(&path),
            Err(_) => json!({ "err": "invalid_path" }),
        },
    }
}

/// Fails with the shrunk counterexample when Rust and the model disagree on a generated input.
///
/// An [`OracleError`] is not a disagreement: it is reported with the first input that hit it, and
/// every later case passes so that proptest does not shrink towards an unrelated input.
fn agree(op: Op, inputs: impl Strategy<Value = Value>) {
    let oracle = RefCell::new(Oracle::spawn());
    let broken: OnceCell<(Value, OracleError)> = OnceCell::new();
    let mut runner = TestRunner::new(Config::default());
    let result = runner.run(&inputs, |input| {
        if broken.get().is_some() {
            return Ok(());
        }
        let reply = oracle.borrow_mut().call(op, &input);
        match reply {
            Ok(expected) => {
                prop_assert_eq!(
                    rust(op, &input),
                    expected,
                    "op {} on input {}",
                    op.name(),
                    input
                );
            }
            Err(error) => {
                // Cannot be occupied: the check above returns first.
                let _ = broken.set((input, error));
            }
        }
        Ok(())
    });
    // A mismatch found before the oracle failed (while shrinking) takes precedence.
    if let Err(failure) = result {
        panic!("{}: Rust and the Lean model disagree: {failure}", op.name());
    }
    if let Some((input, error)) = broken.into_inner() {
        panic!("{}: oracle failed on input {input}: {error}", op.name());
    }
}

/// Pieces of the path grammar and near misses, so both accepted and rejected texts are frequent.
fn arb_fragment() -> impl Strategy<Value = String> {
    const GRAMMAR: &[&str] = &[
        "$",
        ".",
        "[",
        "]",
        "[\"",
        "\"]",
        "\"",
        "\\",
        "\\\"",
        "\\\\",
        "\\n",
        "\\b",
        "\\f",
        "\\t",
        "\\r",
        "\\u0008",
        "\\u000c",
        "\\/",
        "\\u",
        "\\u0000",
        "\\u001f",
        "\\u001F",
        "\\u0041",
        "\\u000a",
        "\\ud800",
        "a",
        "x1",
        " ",
        "0",
        "1",
        "007",
        "-1",
        "+1",
        "[0]",
        "[18446744073709551615]",
        "[18446744073709551616]",
        "[99999999999999999999999999]",
    ];
    prop_oneof![
        4 => prop::sample::select(GRAMMAR).prop_map(str::to_owned),
        1 => prop::sample::select(SPECIAL_KEYS).prop_map(str::to_owned),
        1 => any::<char>().prop_map(String::from),
    ]
}

fn arb_path_text() -> impl Strategy<Value = String> {
    let fragments = || prop::collection::vec(arb_fragment(), 0..8).prop_map(|f| f.concat());
    prop_oneof![
        any::<String>(),
        fragments(),
        fragments().prop_map(|tail| format!("${tail}")),
        arb_path().prop_map(|path| path.to_string()),
        (arb_path(), arb_fragment(), any::<prop::sample::Index>()).prop_map(
            |(path, fragment, at)| {
                let mut text = path.to_string();
                let cuts: Vec<usize> = text
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain([text.len()])
                    .collect();
                text.insert_str(*at.get(&cuts), &fragment);
                text
            }
        ),
    ]
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_render_agrees_with_the_model() {
    agree(
        Op::PathRender,
        arb_path().prop_map(|path| path_to_json(&path)),
    );
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_parse_agrees_with_the_model() {
    agree(Op::PathParse, arb_path_text().prop_map(Value::from));
}

/// Every row of the FR-042-011 escape table, and each spelling that is not its canonical one.
#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_escapes_agree_with_the_model() {
    let mut oracle = Oracle::spawn();
    let mut check = |op: Op, input: Value| {
        let expected = oracle.call(op, &input).expect("the oracle answers");
        assert_eq!(rust(op, &input), expected, "op {op:?} on input {input}");
    };
    for c in '\0'..='\u{7f}' {
        // The leading `.` makes the key non-plain, so it is written quoted and escaped.
        let path = JsonPath::from_segments([PathSegment::Key(format!(".{c}"))]);
        check(Op::PathRender, path_to_json(&path));
        check(Op::PathParse, json!(path.to_string()));
        for literal in [
            format!("{c}"),
            format!("\\{c}"),
            format!("\\u{:04x}", u32::from(c)),
            format!("\\u{:04X}", u32::from(c)),
        ] {
            check(Op::PathParse, json!(format!("$[\".{literal}\"]")));
        }
    }
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_regressions_agree_with_the_model() {
    let mut oracle = Oracle::spawn();
    for &(op, input) in REGRESSIONS {
        let input: Value = serde_json::from_str(input).expect("regression input is JSON");
        let expected = oracle.call(op, &input).expect("the oracle answers");
        assert_eq!(rust(op, &input), expected, "op {op:?} on input {input}");
    }
}
