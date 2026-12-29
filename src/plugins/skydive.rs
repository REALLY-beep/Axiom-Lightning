//! Skydive for Lightning. A sequence is data, not a source of executable code.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub fn run(steps: &[Value], mut dispatch: impl FnMut(&Value) -> Result<Value>) -> Result<Value> {
    ensure!((1..=16).contains(&steps.len()), "Expected 1–16 steps");
    for step in steps {
        ensure!(
            matches!(
                step["action"].as_str(),
                Some(
                    "tabs"
                        | "activate"
                        | "close"
                        | "open"
                        | "inspect"
                        | "click"
                        | "type"
                        | "wait"
                        | "downloads"
                )
            ),
            "Unsupported step"
        );
    }
    let mut results = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let value = dispatch(step).with_context(|| {
            format!(
                "Skydive step {} failed. Earlier steps were not rolled back",
                i + 1
            )
        })?;
        results.push(value);
    }
    Ok(json!({"steps":results}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_recursion_before_start_and_stops_on_error() {
        let mut n = 0;
        let mut call = |_: &Value| {
            n += 1;
            anyhow::bail!("denied")
        };
        let inspect = json!({"action":"inspect"});
        assert!(run(&[inspect.clone(), json!({"action":"run"})], &mut call).is_err());
        assert!(run(&vec![inspect.clone(); 17], &mut call).is_err());
        assert!(run(&[inspect.clone(), inspect], &mut call).is_err());
        assert_eq!(n, 1);
    }
}
