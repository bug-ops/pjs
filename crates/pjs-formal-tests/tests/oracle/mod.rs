//! Oracle process, the operations it shares with Rust, and the comparison loop.

/// Generators of oracle inputs.
pub mod generators;
/// Requirement checks on Rust outputs.
pub mod properties;
/// The Rust side of every operation.
pub mod rust;
/// Fixed inputs run before the random ones.
pub mod witnesses;

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use serde_json::{Value, json};

/// An operation that both sides implement.
#[derive(Debug, Clone, Copy)]
pub enum Op {
    PathRender,
    PathParse,
    ApplySet,
    Skeleton,
    Plan,
    Reconstruct,
    Chunk,
    Frames,
}

impl Op {
    /// The name the oracle knows the operation by.
    pub fn name(self) -> &'static str {
        match self {
            Self::PathRender => "path_render",
            Self::PathParse => "path_parse",
            Self::ApplySet => "apply_set",
            Self::Skeleton => "skeleton",
            Self::Plan => "plan",
            Self::Reconstruct => "reconstruct",
            Self::Chunk => "chunk",
            Self::Frames => "frames",
        }
    }
}

/// The oracle gave no result, which says nothing about whether Rust and the model agree.
#[derive(Debug, thiserror::Error)]
pub enum OracleError {
    #[error("broken pipe to the oracle: {0}")]
    Io(#[from] std::io::Error),
    #[error("the oracle closed its output")]
    Closed,
    #[error("the oracle replied with invalid JSON: {0}")]
    NotJson(#[from] serde_json::Error),
    #[error("expected exactly one JSON value, got {0:?}")]
    NotOneValue(String),
    #[error("the oracle rejected the request: {0}")]
    Rejected(Value),
}

/// Parses exactly one JSON value without `serde_json`'s nesting limit: the tagged form of a
/// document deeper than about 40 objects exceeds it.
pub fn parse_deep(text: &str) -> Result<Value, OracleError> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    let mut values = deserializer.into_iter::<Value>();
    let not_one = || OracleError::NotOneValue(text.to_owned());
    let value = values.next().ok_or_else(not_one)??;
    if text[values.byte_offset()..].trim().is_empty() {
        Ok(value)
    } else {
        Err(not_one())
    }
}

/// A running oracle process, killed when dropped.
pub struct Oracle {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Oracle {
    /// Starts the oracle; a relative `FORMAL_ORACLE` is resolved against the workspace root.
    #[expect(
        clippy::expect_used,
        reason = "test helpers fail the test by panicking"
    )]
    pub fn spawn() -> Self {
        // `join` keeps an absolute override as it is.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(
                std::env::var_os("FORMAL_ORACLE")
                    .map_or_else(|| "formal/.lake/build/bin/oracle".into(), PathBuf::from),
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
    pub fn call(&mut self, op: Op, input: &Value) -> Result<Value, OracleError> {
        let request = json!({ "op": op.name(), "input": input });
        writeln!(self.stdin, "{request}")?;
        self.stdin.flush()?;
        let mut line = String::new();
        if self.stdout.read_line(&mut line)? == 0 {
            return Err(OracleError::Closed);
        }
        let mut reply = parse_deep(&line)?;
        match reply.get_mut("ok") {
            Some(output) => Ok(output.take()),
            None => Err(OracleError::Rejected(reply)),
        }
    }

    /// Runs `op` on both sides and panics unless they agree; returns the Rust output.
    pub fn assert_agrees(&mut self, op: Op, input: &Value) -> Value {
        let expected = self
            .call(op, input)
            .unwrap_or_else(|error| panic!("{}: oracle failed on {input}: {error}", op.name()));
        let output = rust::run(op, input);
        assert_eq!(output, expected, "op {} on input {input}", op.name());
        output
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Which branches the compared cases, witnesses and generated ones, reached, so that a comparison cannot pass vacuously.
#[derive(Default)]
pub struct Coverage(RefCell<BTreeSet<&'static str>>);

impl Coverage {
    /// Records `label` when `reached`.
    pub fn hit(&self, label: &'static str, reached: bool) {
        if reached {
            self.0.borrow_mut().insert(label);
        }
    }

    /// Panics unless every label was recorded.
    pub fn require(&self, labels: &[&str]) {
        let seen = self.0.borrow();
        let missing: Vec<_> = labels.iter().filter(|l| !seen.contains(*l)).collect();
        assert!(missing.is_empty(), "no compared case reached {missing:?}");
    }
}

/// Fails with the shrunk counterexample when Rust and the model disagree on a generated input, or
/// when `verify` rejects the input and the Rust output.
///
/// The `witnesses` are compared and verified first, on every run. They reach each branch a test
/// requires, so the requirement does not depend on the random cases or their number.
///
/// An [`OracleError`] is not a disagreement: it is reported with the first input that hit it, and
/// every later case passes so that proptest does not shrink towards an unrelated input.
pub fn agree(
    op: Op,
    witnesses: &[Value],
    inputs: impl Strategy<Value = Value>,
    verify: impl Fn(&Value, &Value) -> Result<(), TestCaseError>,
) {
    let oracle = RefCell::new(Oracle::spawn());
    let broken: OnceCell<(Value, OracleError)> = OnceCell::new();
    for input in witnesses {
        let output = oracle.borrow_mut().assert_agrees(op, input);
        if let Err(failure) = verify(input, &output) {
            panic!("{}: witness {input} rejected: {failure}", op.name());
        }
    }
    let mut runner = TestRunner::new(Config::default());
    let result = runner.run(&inputs, |input| {
        if broken.get().is_some() {
            return Ok(());
        }
        let reply = oracle.borrow_mut().call(op, &input);
        match reply {
            Ok(expected) => {
                let output = rust::run(op, &input);
                prop_assert_eq!(&output, &expected, "op {} on input {}", op.name(), input);
                verify(&input, &output)?;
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
