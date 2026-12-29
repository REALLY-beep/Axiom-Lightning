//! CLI and newline-delimited MCP share the same host command format.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
};

const LIMIT: usize = 64 * 1024;
const USAGE: &str = "agent --session NAME <tabs [list] | activate N | close N | open URL | inspect [--interactive] | click @N | type @N TEXT | wait --text TEXT [--timeout-ms N] | screenshot [PATH] | downloads [list] | log | stop | run JSON_ARRAY | mcp>";

pub fn run(args: &[String], mut call: impl FnMut(Value) -> Result<Value>) -> Result<()> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["mcp"] => return serve(io::stdin().lock(), io::stdout().lock(), call),
        ["--help" | "-h" | "help"] => return Ok(writeln!(io::stdout().lock(), "{USAGE}")?),
        _ => {}
    }
    let mut result = call(parse_cli(&args)?)?;
    if let ["screenshot", path] = args.as_slice() {
        result = save_png(path, &result)?;
    }
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(())
}

fn save_png(path: &str, result: &Value) -> Result<Value> {
    let data = STANDARD.decode(result["png"].as_str().context("Missing PNG data")?)?;
    ensure!(data.starts_with(b"\x89PNG\r\n\x1a\n"), "Invalid PNG data");
    File::create_new(path)
        .with_context(|| format!("Cannot create {path}"))?
        .write_all(&data)?;
    Ok(json!({"path":path, "bytes":data.len()}))
}

fn parse_cli(args: &[&str]) -> Result<Value> {
    let params = match args {
        ["tabs" | "downloads" | "inspect" | "screenshot" | "log" | "stop"]
        | ["tabs" | "downloads", "list"]
        | ["inspect", "--interactive"]
        | ["screenshot", _] => json!({}),
        ["open", url] => json!({"url":url}),
        ["activate" | "close", tab] => json!({"tab":tab.parse::<u64>()?}),
        ["click", target] => json!({"ref":target}),
        ["type", target, text] => json!({"ref":target, "text":text}),
        ["wait", "--text", text] => json!({"text":text}),
        ["wait", "--text", text, "--timeout-ms", ms] => {
            json!({"text":text, "timeout_ms":ms.parse::<u64>()?})
        }
        ["run", steps] => json!({"steps":serde_json::from_str::<Value>(steps)?}),
        _ => bail!("{USAGE}"),
    };
    command(args[0], params)
}

// Each tool declares its allowed properties. Only timeout_ms is optional.
const TOOLS: &[(&str, &str, &[&str])] = &[
    ("tabs", "List tabs in this session.", &[]),
    ("activate", "Activate a tab by its ID.", &["tab"]),
    ("close", "Close a tab by its ID.", &["tab"]),
    ("open", "Open a URL in this session.", &["url"]),
    (
        "inspect",
        "List interactive elements and their references.",
        &[],
    ),
    ("click", "Click an element from inspect.", &["ref"]),
    (
        "type",
        "Enter text in an element from inspect.",
        &["ref", "text"],
    ),
    ("wait", "Wait for page text.", &["text", "timeout_ms"]),
    ("screenshot", "Capture the active tab as PNG.", &[]),
    ("downloads", "List downloads in this session.", &[]),
    ("log", "Read this session's action log.", &[]),
    ("stop", "Stop this isolated session.", &[]),
    (
        "run",
        "Run 1–16 Skydive steps. Each has an action and its arguments. Click and type can use an exact accessible name instead of ref.",
        &["steps"],
    ),
];

const STEPS: &[&str] = &[
    "open",
    "inspect",
    "click",
    "type",
    "wait",
    "tabs",
    "activate",
    "close",
    "downloads",
];

fn tools() -> Vec<Value> {
    TOOLS.iter()
        .filter(|(name, _, _)| *name != "run" || cfg!(feature = "skydive"))
        .map(|&(name, description, keys)| {
            json!({"name":name,"description":description,"inputSchema":schema(keys, None)})
        })
        .collect()
}

fn schema(keys: &[&str], step: Option<&str>) -> Value {
    let mut properties = json!({});
    let mut required = Vec::new();
    if let Some(name) = step {
        properties["action"] = json!({"type":"string","const":name});
        required.push("action");
    }
    for &key in keys {
        if key != "timeout_ms" {
            required.push(key);
        }
        properties[key] = match key {
            "tab" => json!({"type":"integer","minimum":0}),
            "ref" => json!({"type":"string","pattern":"^@[0-9]+$"}),
            "name" => json!({"type":"string","minLength":1}),
            "timeout_ms" => json!({"type":"integer","minimum":1,"maximum":30000,"default":5000}),
            "steps" => {
                let mut variants = Vec::new();
                for &(action, _, args) in TOOLS {
                    if STEPS.contains(&action) {
                        variants.push(schema(args, Some(action)));
                        if let Some(index) = args.iter().position(|&k| k == "ref") {
                            let mut named = args.to_vec();
                            named[index] = "name";
                            variants.push(schema(&named, Some(action)));
                        }
                    }
                }
                json!({"type":"array","minItems":1,"maxItems":16,"items":{"oneOf":variants}})
            }
            _ => json!({"type":"string"}),
        };
    }
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn command(action: &str, mut args: Value) -> Result<Value> {
    ensure!(
        args.is_object() && args.get("action").is_none(),
        "Invalid arguments"
    );
    args["action"] = json!(action);
    validate(&mut args, false)?;
    ensure!(
        serde_json::to_vec(&args)?.len() <= LIMIT,
        "Command exceeds 64 KiB"
    );
    Ok(args)
}

pub(super) fn validate(args: &mut Value, step: bool) -> Result<()> {
    let action = args["action"].as_str().context("Expected an action")?;
    ensure!(
        action != "run" || cfg!(feature = "skydive"),
        "Skydive not installed"
    );
    ensure!(!step || STEPS.contains(&action), "Unsupported step");
    let &(_, _, keys) = TOOLS
        .iter()
        .find(|t| t.0 == action)
        .context("Unknown tool")?;
    let named = step && matches!(action, "click" | "type") && args.get("name").is_some();
    if action == "wait" && args.get("timeout_ms").is_none() {
        args["timeout_ms"] = json!(5000);
    }
    let fields = args.as_object_mut().context("Expected an object")?;
    ensure!(
        fields.len() == keys.len() + 1,
        "Unexpected or missing arguments"
    );
    for &key in keys {
        let key = if key == "ref" && named { "name" } else { key };
        let value = fields
            .get_mut(key)
            .with_context(|| format!("Missing {key}"))?;
        let valid = match key {
            "tab" => value.is_u64(),
            "name" => value.as_str().is_some_and(|s| !s.is_empty()),
            "timeout_ms" => matches!(value.as_u64(), Some(1..=30000)),
            "ref" => value
                .as_str()
                .and_then(|s| s.strip_prefix('@'))
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())),
            "steps" => {
                let steps = value
                    .as_array_mut()
                    .context("Expected a JSON array of steps")?;
                ensure!((1..=16).contains(&steps.len()), "Expected 1–16 steps");
                for (index, step) in steps.iter_mut().enumerate() {
                    validate(step, true).with_context(|| format!("Step {}", index + 1))?;
                }
                true
            }
            _ => value.is_string(),
        };
        ensure!(valid, "Invalid {key}");
    }
    Ok(())
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn reply(request: Value, call: &mut impl FnMut(Value) -> Result<Value>) -> Option<Value> {
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return Some(rpc_error(&Value::Null, -32600, "Invalid request"));
    }
    // Never dispatch tools from notifications, including malformed ones.
    let id = request.get("id")?;
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(rpc_error(&Value::Null, -32600, "Invalid request ID"));
    }
    if request.get("params").is_some_and(|v| !v.is_object()) {
        return Some(rpc_error(id, -32602, "Expected params object"));
    }
    let params = &request["params"];
    let result = match request["method"].as_str()? {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| matches!(*v, "2024-11-05" | "2025-03-26" | "2025-06-18"))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":{"name":"axiom-lightning","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools()}),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(rpc_error(id, -32602, "Missing tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let command = match command(name, args) {
                Ok(command) => command,
                Err(e) => return Some(rpc_error(id, -32602, &format!("{e:#}"))),
            };
            match call(command) {
                Ok(data) if name == "screenshot" => match data["png"].as_str() {
                    Some(png) => {
                        json!({"content":[{"type":"image","mimeType":"image/png","data":png}]})
                    }
                    None => tool_error("Missing PNG data"),
                },
                Ok(data) => json!({"content":[{"type":"text","text":data.to_string()}]}),
                Err(e) => tool_error(&format!("{e:#}")),
            }
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    let mut response = json!({"jsonrpc":"2.0","id":id});
    response["result"] = result;
    Some(response)
}

fn tool_error(message: &str) -> Value {
    json!({"isError":true, "content":[{"type":"text","text":message}]})
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(Value) -> Result<Value>,
) -> Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if input
            .by_ref()
            .take((LIMIT + 2) as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        let body = line
            .strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"))
            .unwrap_or(&line);
        let response = if body.len() > LIMIT {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            rpc_error(&Value::Null, -32600, "Request exceeds 64 KiB")
        } else {
            match serde_json::from_slice(body) {
                Ok(request) => match reply(request, &mut call) {
                    Some(response) => response,
                    None => continue,
                },
                Err(_) => rpc_error(&Value::Null, -32700, "Parse error"),
            }
        };
        writeln!(output, "{response}")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_normalizes_args_and_preserves_text() {
        for (args, expected) in [
            (vec!["tabs", "list"], json!({"action":"tabs"})),
            (vec!["downloads"], json!({"action":"downloads"})),
            (
                vec!["open", "https://example.org/"],
                json!({"action":"open","url":"https://example.org/"}),
            ),
            (
                vec!["inspect", "--interactive"],
                json!({"action":"inspect"}),
            ),
            (vec!["activate", "4"], json!({"action":"activate","tab":4})),
            (vec!["close", "5"], json!({"action":"close","tab":5})),
            (vec!["click", "@3"], json!({"action":"click","ref":"@3"})),
            (
                vec!["type", "@5", "Два слова\n"],
                json!({"action":"type","ref":"@5","text":"Два слова\n"}),
            ),
            (
                vec!["wait", "--text", "done"],
                json!({"action":"wait","text":"done","timeout_ms":5000}),
            ),
            (
                vec!["wait", "--text", "x", "--timeout-ms", "30000"],
                json!({"action":"wait","text":"x","timeout_ms":30000}),
            ),
            (
                vec!["screenshot", "local.png"],
                json!({"action":"screenshot"}),
            ),
        ] {
            assert_eq!(parse_cli(&args).unwrap(), expected);
        }
        for args in [
            vec![],
            vec!["tabs", "extra"],
            vec!["close", "-1"],
            vec!["type", "@1"],
            vec!["click", "@"],
            vec!["click", "@1a"],
            vec!["wait", "--text", "x", "--timeout-ms", "0"],
            vec!["wait", "--text", "x", "--timeout-ms", "30001"],
            vec!["run", "{}"],
        ] {
            assert!(parse_cli(&args).is_err());
        }
    }

    #[test]
    #[cfg(feature = "skydive")]
    fn skydive_steps_are_checked_before_dispatch() {
        let cmd = parse_cli(&[
            "run",
            r#"[{"action":"click","name":"Next"},{"action":"wait","text":"OK"}]"#,
        ])
        .unwrap();
        assert_eq!(cmd["steps"][1]["timeout_ms"], 5000);
        for steps in [
            json!([]),
            json!(vec![json!({"action":"tabs"}); 17]),
            json!([{"action":"run","steps":[]}]),
            json!([{"action":"tabs"},{"action":"stop"}]),
            json!([{"action":"type","name":"Name","ref":"@2","text":"x"}]),
            json!([{"action":"click","name":false}]),
            json!([{"action":"screenshot"}]),
        ] {
            assert!(command("run", json!({"steps":steps})).is_err());
        }
        assert!(command("click", json!({"name":"Next"})).is_err());
    }

    fn transcript(input: &str, host: impl FnMut(Value) -> Result<Value>) -> Vec<Value> {
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, host).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }

    #[test]
    fn mcp_framing_and_tool_responses() {
        let responses = transcript(
            concat!(
                r#"{"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
                "\r\n",
                r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tabs"}}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"screenshot"}}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"log"}}"#,
                "\n"
            ),
            |cmd| match cmd["action"].as_str() {
                Some("tabs") => Ok(json!([1, 2])),
                Some("screenshot") => Ok(json!({"png":"aQ=="})),
                Some("log") => bail!("denied"),
                _ => panic!("Unexpected host command"),
            },
        );
        assert_eq!(responses.len(), 5);
        assert_eq!(responses[0]["id"], "init");
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            responses[1]["result"]["tools"].as_array().unwrap().len(),
            if cfg!(feature = "skydive") { 13 } else { 12 }
        );
        assert_eq!(responses[2]["result"]["content"][0]["text"], "[1,2]");
        assert_eq!(
            responses[3]["result"]["content"][0],
            json!({"type":"image","data":"aQ==","mimeType":"image/png"})
        );
        assert_eq!(responses[4]["result"]["isError"], true);
    }

    #[test]
    fn mcp_rejects_invalid_requests_and_resumes_after_oversized_line() {
        let input = "x".repeat(2 * LIMIT)
            + concat!(
                "\n{\n[]\n",
                r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"stop"}}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":1,"method":"missing"}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"tabs","arguments":{"action":"stop"}}}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"screenshot","arguments":{"path":"x"}}}"#,
                "\n",
                r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#
            );
        let replies = transcript(&input, |_| panic!("Invalid command reached host"));
        assert_eq!(replies.len(), 7);
        for (i, code) in [-32600, -32700, -32600, -32601, -32602, -32602]
            .into_iter()
            .enumerate()
        {
            assert_eq!(replies[i]["error"]["code"], code);
        }
        assert_eq!(replies[6], json!({"jsonrpc":"2.0","id":4,"result":{}}));
    }

    #[test]
    fn screenshot_never_overwrites_or_creates_invalid_png() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shot.png");
        let file = path.to_str().unwrap();
        assert!(save_png(file, &json!({"png":"aQ=="})).is_err());
        assert!(!path.exists());
        let bytes = b"\x89PNG\r\n\x1a\n";
        let screenshot = json!({"png":STANDARD.encode(bytes)});
        assert_eq!(save_png(file, &screenshot).unwrap()["bytes"], 8);
        assert!(save_png(file, &screenshot).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
