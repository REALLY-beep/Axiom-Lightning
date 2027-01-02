//! CLI and newline-delimited MCP share the same host command format.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, BufRead, Read, Write},
};

const LIMIT: usize = 64 * 1024;
const USAGE: &str = "agent --session NAME <capabilities | tabs [list] | activate N | close N | open URL | inspect [--interactive] | dom SELECTOR [--limit N] | click @N | type @N TEXT | wait --text TEXT [--timeout-ms N] | screenshot [PATH] | downloads [list] | log | stop | plugin_validate FILE | plugin_list | plugin_install FILE | plugin_enable ID GRANTS_JSON | plugin_disable ID | plugin_remove ID | run JSON_ARRAY | mcp>";

pub fn run(args: &[String], mut call: impl FnMut(Value) -> Result<Value>) -> Result<()> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["mcp"] => return serve(io::stdin().lock(), io::stdout().lock(), call),
        ["--help" | "-h" | "help"] => return Ok(writeln!(io::stdout().lock(), "{USAGE}")?),
        _ => {}
    }
    let mut result = execute(&args, &mut call)?;
    if let ["screenshot", path] = args.as_slice() {
        result = save_png(path, &result)?;
    }
    writeln!(io::stdout().lock(), "{result}")?;
    Ok(())
}

// Capabilities are static metadata, so they never need the worker, a session,
// or an enabled agent policy.
fn execute(args: &[&str], call: &mut impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let request = parse_cli(args)?;
    if request["action"] == "capabilities" {
        Ok(capabilities())
    } else {
        call(request)
    }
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
        ["plugin_validate" | "plugin_install", path] => {
            let raw = crate::plugins::read_manifest_file(std::path::Path::new(path))
                .map_err(anyhow::Error::msg)?;
            json!({"manifest":raw})
        }
        ["plugin_list"] => json!({}),
        ["plugin_enable", id, grants] => {
            json!({"id":id,"grants":serde_json::from_str::<Value>(grants)?})
        }
        ["plugin_disable" | "plugin_remove", id] => json!({"id":id}),
        ["capabilities"]
        | ["tabs" | "downloads" | "inspect" | "screenshot" | "log" | "stop"]
        | ["tabs" | "downloads", "list"]
        | ["inspect", "--interactive"]
        | ["screenshot", _] => json!({}),
        ["open", url] => json!({"url":url}),
        ["activate" | "close", tab] => json!({"tab":tab.parse::<u64>()?}),
        ["dom", selector] => json!({"selector":selector}),
        ["dom", selector, "--limit", limit] => {
            json!({"selector":selector, "limit":limit.parse::<u64>()?})
        }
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

// Each tool declares its allowed properties. Only timeout_ms and limit are optional.
const TOOLS: &[(&str, &str, &[&str])] = &[
    (
        "capabilities",
        "Describe agent capabilities, access modes, tools, and limits. Works without a running session.",
        &[],
    ),
    (
        "plugin_validate",
        "Validate a JSON plugin manifest without installing it.",
        &["manifest"],
    ),
    (
        "plugin_list",
        "List plugins in this isolated agent session.",
        &[],
    ),
    (
        "plugin_install",
        "Install a manifest disabled after native user confirmation.",
        &["manifest"],
    ),
    (
        "plugin_enable",
        "Enable an installed plugin after native confirmation of exact permissions.",
        &["id", "grants"],
    ),
    (
        "plugin_disable",
        "Disable an isolated session plugin after confirmation.",
        &["id"],
    ),
    (
        "plugin_remove",
        "Remove an isolated session plugin after confirmation.",
        &["id"],
    ),
    ("tabs", "List tabs in this session.", &[]),
    ("activate", "Activate a tab by its ID.", &["tab"]),
    ("close", "Close a tab by its ID.", &["tab"]),
    ("open", "Open a URL in this session.", &["url"]),
    (
        "inspect",
        "List interactive elements and their references.",
        &[],
    ),
    (
        "dom",
        "Query main-document elements by CSS selector (read-only, bounded summaries).",
        &["selector", "limit"],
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
        if !matches!(key, "timeout_ms" | "limit") {
            required.push(key);
        }
        properties[key] = match key {
            "grants" => json!({"type":"array","items":{"type":"string"},"maxItems":16}),
            "manifest" => json!({"type":"string","maxLength":65536}),
            "tab" => json!({"type":"integer","minimum":0}),
            "ref" => json!({"type":"string","pattern":"^@[0-9]+$"}),
            "name" => json!({"type":"string","minLength":1}),
            "timeout_ms" => json!({"type":"integer","minimum":1,"maximum":30000,"default":5000}),
            "selector" => json!({"type":"string","minLength":1,"maxLength":256,"pattern":"\\S"}),
            "limit" => json!({"type":"integer","minimum":1,"maximum":50,"default":20}),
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
    let action = args["action"]
        .as_str()
        .context("Expected an action")?
        .to_owned();
    ensure!(
        action != "run" || cfg!(feature = "skydive"),
        "Skydive not installed"
    );
    ensure!(
        !step || STEPS.contains(&action.as_str()),
        "Unsupported step"
    );
    let &(_, _, keys) = TOOLS
        .iter()
        .find(|t| t.0 == action.as_str())
        .context("Unknown tool")?;
    let named = step && matches!(action.as_str(), "click" | "type") && args.get("name").is_some();
    ensure!(args.is_object(), "Expected an object");
    if action == "wait" && args.get("timeout_ms").is_none() {
        args["timeout_ms"] = json!(5000);
    }
    if action == "dom" && args.get("limit").is_none() {
        args["limit"] = json!(20);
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
            "grants" => value
                .as_array()
                .is_some_and(|v| v.len() <= 16 && v.iter().all(Value::is_string)),
            "manifest" => value.as_str().is_some_and(|v| v.len() <= 65536),
            "id" => value
                .as_str()
                .is_some_and(|v| v.len() <= 64 && !v.is_empty()),
            "tab" => value.is_u64(),
            "name" => value.as_str().is_some_and(|s| !s.is_empty()),
            "timeout_ms" => matches!(value.as_u64(), Some(1..=30000)),
            "selector" => value
                .as_str()
                .is_some_and(|s| s.len() <= 256 && !s.trim().is_empty()),
            "limit" => matches!(value.as_u64(), Some(1..=50)),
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

const RESOURCE_URI: &str = "lightning://capabilities";

const INSTRUCTIONS: &str = "Axiom Lightning is a Windows/WebView2 browser that exposes an isolated agent browsing session with its own WebView2 profile over CLI and MCP. Start with tools/list, then call `capabilities` (or read resource `lightning://capabilities`) for the full machine-readable map of tools, limits and boundaries. Typical flow: `open` a URL (the user must confirm each new site origin), then read the page with `inspect` or `dom` before using `click`, `type`, `wait` or `screenshot`. Access modes: read (read-only tools only), confirm (the user confirms each click, type, screenshot and download) and auto (after origin approval, clicks, typing and screenshots run without prompts; downloads still ask). Read-only tools (capabilities, tabs, inspect, dom, wait, downloads list, log) never change the page. Limits: 16 tabs per session, inspect returns up to 200 elements and 16000 text chars, dom takes a CSS selector up to 256 chars and limit 1..=50 (default 20), wait timeout 1..=30000 ms, request line 64 KiB, screenshots are PNG. Not supported: arbitrary JavaScript evaluation, frames, reading form control values/passwords/cookies/HTML, file uploads, or access to normal browser tabs or plugins. Plugin changes require native confirmation and apply only to the isolated session. Read mode cannot change plugins.";

const TOOL_LIMITS: &[(&str, &str)] = &[
    (
        "capabilities",
        "No session or worker required; no side effects.",
    ),
    (
        "plugin_validate",
        "Manifest JSON string, maximum 64 KiB. No installation.",
    ),
    (
        "plugin_list",
        "Read-only metadata for the isolated session.",
    ),
    (
        "plugin_install",
        "Native confirmation required. Installs disabled in the isolated session.",
    ),
    (
        "plugin_enable",
        "Native confirmation required. Grants must match manifest permissions exactly.",
    ),
    (
        "plugin_disable",
        "Native confirmation required. Isolated session only.",
    ),
    (
        "plugin_remove",
        "Native confirmation required. Isolated session only.",
    ),
    ("tabs", "Up to 16 tabs per session."),
    ("activate", "Tab id from tabs."),
    ("close", "Tab id from tabs."),
    (
        "open",
        "Up to 16 tabs; HTTPS or localhost HTTP; each new origin needs approval.",
    ),
    (
        "inspect",
        "Up to 200 interactive elements and 16000 text chars.",
    ),
    ("dom", "selector <= 256 chars; limit 1..=50, default 20."),
    (
        "click",
        "Waits up to 5 s; disabled in read mode; confirmed in confirm mode.",
    ),
    (
        "type",
        "No password, file or hidden inputs; disabled in read mode; confirmed in confirm mode.",
    ),
    ("wait", "timeout_ms 1..=30000, default 5000."),
    (
        "screenshot",
        "PNG of the active tab; disabled in read mode; confirmed in confirm mode.",
    ),
    (
        "downloads",
        "Up to 50 records; downloads are denied in read mode and confirmed in confirm/auto.",
    ),
    ("log", "Last 50 action entries."),
    ("stop", "Ends the background worker and closes its tabs."),
    (
        "run",
        "Skydive: 1–16 steps from open, tabs, activate, close, inspect, click, type, wait, downloads.",
    ),
];

/// Stable JSON map shared by the CLI `capabilities` command, the MCP
/// `capabilities` tool and the `lightning://capabilities` resource.
pub fn capabilities() -> Value {
    let version = env!("CARGO_PKG_VERSION");
    let major = version
        .split('.')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let tools: Vec<Value> = TOOLS
        .iter()
        .filter(|(name, _, _)| *name != "run" || cfg!(feature = "skydive"))
        .map(|&(name, description, _)| {
            let limits = TOOL_LIMITS
                .iter()
                .find(|(tool, _)| *tool == name)
                .map(|(_, limits)| *limits)
                .unwrap_or("");
            json!({
                "name": name,
                "description": description,
                "readOnly": matches!(name, "capabilities" | "plugin_validate" | "plugin_list" | "tabs" | "inspect" | "dom" | "wait" | "downloads" | "log"),
                "limits": limits
            })
        })
        .collect();
    json!({
        "product": "Axiom Lightning",
        "version": version,
        "stage": if major < 1 { "beta" } else { "stable" },
        "platform": {"os":"Windows", "arch":"x64", "engine":"WebView2"},
        "features": {"skydive": cfg!(feature = "skydive")},
        "access": {
            "model": "Isolated agent profile/session with its own WebView2 profile and tabs; separate from the user's normal browsing session.",
            "modes": ["read", "confirm", "auto"],
            "modeDetails": {
                "read": "Page text, inspect, dom, wait, tabs, downloads list and log only. Clicks, typing, screenshots and downloads are denied.",
                "confirm": "Read access plus explicit user confirmation before each click, type, screenshot and download.",
                "auto": "After a site origin is approved, clicks, typing and screenshots run without prompts; downloads still require confirmation."
            },
            "originConfirmation": "Each new site origin requires explicit confirmation in the native Lightning dialog. Approval lasts for the current session process; redirects and subresources outside approved origins are blocked.",
            "maxOriginsPerSession": 32,
            "idleTimeoutSeconds": 600
        },
        "pageActions": ["inspect", "dom", "click", "type", "wait", "screenshot"],
        "notSupported": [
            "Arbitrary JavaScript evaluation or script injection",
            "Nested frames and iframes",
            "Reading values of password, file, hidden or other form controls, cookies, localStorage or raw HTML",
            "File upload pickers",
            "Managing plugins in the normal browser profile",
            "Controlling the user's normal browser tabs or profile",
            "Network requests outside approved origins or request interception",
            "Downloads without confirmation in confirm/auto modes; any downloads in read mode"
        ],
        "limits": {
            "tabsPerSession": 16,
            "sessionNameChars": 32,
            "originsPerSession": 32,
            "inspectElements": 200,
            "inspectTextChars": 16000,
            "domSelectorChars": 256,
            "domMatchesDefault": 20,
            "domMatchesMax": 50,
            "domCountCap": 5000,
            "domClassesMax": 16,
            "domClassChars": 64,
            "domIdChars": 128,
            "domHrefChars": 512,
            "domAttrChars": 256,
            "domTextChars": 160,
            "waitTimeoutMsDefault": 5000,
            "waitTimeoutMsMax": 30000,
            "requestBytes": LIMIT,
            "skydiveStepsMax": 16,
            "downloadRecords": 50,
            "logEntries": 50,
            "screenshotFormat": "PNG",
            "idleTimeoutSeconds": 600
        },
        "tools": tools,
        "instructions": {
            "cli": "axiom-lightning.exe agent [--session NAME] capabilities",
            "mcp": "Call the capabilities tool or read resource lightning://capabilities. Open a URL, then use read-only inspect or dom before click, type, wait or screenshot."
        },
        "mcp": {
            "transport": "stdio (newline-delimited JSON-RPC 2.0)",
            "resource": RESOURCE_URI,
            "protocolVersions": ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]
        }
    })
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
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "axiom-lightning", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":tools()}),
        "resources/list" => json!({
            "resources": [{
                "uri": RESOURCE_URI,
                "name": "capabilities",
                "description": "Machine-readable map of Axiom Lightning agent tools, access modes, limits and boundaries.",
                "mimeType": "application/json"
            }]
        }),
        "resources/read" => {
            let Some(uri) = params["uri"].as_str() else {
                return Some(rpc_error(id, -32602, "Missing resource URI"));
            };
            if uri != RESOURCE_URI {
                return Some(rpc_error(id, -32002, "Resource not found"));
            }
            json!({
                "contents": [{
                    "uri": RESOURCE_URI,
                    "mimeType": "application/json",
                    "text": capabilities().to_string()
                }]
            })
        }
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
            // Capabilities are static metadata and must work without a worker
            // or an enabled policy, so they never reach the host callback.
            let outcome = if name == "capabilities" {
                Ok(capabilities())
            } else {
                call(command)
            };
            match outcome {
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
            (vec!["capabilities"], json!({"action":"capabilities"})),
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
            (
                vec!["dom", "main .item[data-id]"],
                json!({"action":"dom","selector":"main .item[data-id]","limit":20}),
            ),
            (
                vec!["dom", "a[href]", "--limit", "50"],
                json!({"action":"dom","selector":"a[href]","limit":50}),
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
        let long_selector = "a".repeat(257);
        for args in [
            vec![],
            vec!["tabs", "extra"],
            vec!["capabilities", "extra"],
            vec!["close", "-1"],
            vec!["type", "@1"],
            vec!["click", "@"],
            vec!["click", "@1a"],
            vec!["wait", "--text", "x", "--timeout-ms", "0"],
            vec!["wait", "--text", "x", "--timeout-ms", "30001"],
            vec!["run", "{}"],
            vec!["dom"],
            vec!["dom", ""],
            vec!["dom", "   "],
            vec!["dom", long_selector.as_str()],
            vec!["dom", "a", "--limit"],
            vec!["dom", "a", "--limit", "0"],
            vec!["dom", "a", "--limit", "51"],
            vec!["dom", "a", "--limit", "x"],
            vec!["dom", "a", "--limit", "5", "extra"],
            vec!["dom", "a", "--other", "5"],
        ] {
            assert!(parse_cli(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn dom_schema_and_validation_are_strict() {
        let caps = command("capabilities", json!({})).unwrap();
        assert_eq!(caps, json!({"action":"capabilities"}));
        assert_eq!(
            command("dom", json!({"selector":"#main"})).unwrap(),
            json!({"action":"dom","selector":"#main","limit":20})
        );
        assert_eq!(
            command("dom", json!({"selector":" a ","limit":1})).unwrap()["limit"],
            1
        );
        assert_eq!(
            command("dom", json!({"selector":"a","limit":50})).unwrap()["limit"],
            50
        );
        for bad in [
            json!({}),
            json!({"selector":""}),
            json!({"selector":"  \t"}),
            json!({"selector":"a".repeat(257)}),
            json!({"selector":7}),
            json!({"selector":"a","limit":0}),
            json!({"selector":"a","limit":51}),
            json!({"selector":"a","limit":-1}),
            json!({"selector":"a","limit":"5"}),
            json!({"selector":"a","limit":2.5}),
            json!({"selector":"a","limit":null}),
            json!({"selector":"a","limit":true}),
            json!({"selector":"a","value":"secret"}),
            json!({"selector":"a","extra":1}),
        ] {
            assert!(command("dom", bad.clone()).is_err(), "{bad}");
        }
        let tools = tools();
        let dom = tools.iter().find(|t| t["name"] == "dom").unwrap();
        assert_eq!(dom["inputSchema"]["required"], json!(["selector"]));
        assert_eq!(
            dom["inputSchema"]["properties"]["selector"],
            json!({"type":"string","minLength":1,"maxLength":256,"pattern":"\\S"})
        );
        assert_eq!(
            dom["inputSchema"]["properties"]["limit"],
            json!({"type":"integer","minimum":1,"maximum":50,"default":20})
        );
        assert_eq!(dom["inputSchema"]["additionalProperties"], false);
        let caps = tools.iter().find(|t| t["name"] == "capabilities").unwrap();
        assert_eq!(caps["inputSchema"]["properties"], json!({}));
        assert_eq!(caps["inputSchema"]["required"], json!([]));
        assert_eq!(caps["inputSchema"]["additionalProperties"], false);
        assert_eq!(tools.len(), if cfg!(feature = "skydive") { 21 } else { 20 });
    }

    #[test]
    fn capabilities_document_tools_access_and_limits() {
        let caps = capabilities();
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(caps["product"], "Axiom Lightning");
        assert_eq!(caps["version"], version);
        let major = version.split('.').next().unwrap().parse::<u64>().unwrap();
        assert_eq!(caps["stage"], if major < 1 { "beta" } else { "stable" });
        assert_eq!(
            caps["platform"],
            json!({"os":"Windows","arch":"x64","engine":"WebView2"})
        );
        assert_eq!(caps["features"]["skydive"], cfg!(feature = "skydive"));
        assert_eq!(caps["access"]["modes"], json!(["read", "confirm", "auto"]));
        assert!(
            caps["access"]["model"]
                .as_str()
                .unwrap()
                .contains("WebView2")
        );
        assert!(
            caps["access"]["originConfirmation"]
                .as_str()
                .unwrap()
                .contains("origin")
        );
        assert_eq!(
            caps["pageActions"],
            json!(["inspect", "dom", "click", "type", "wait", "screenshot"])
        );
        assert_eq!(caps["limits"]["tabsPerSession"], 16);
        assert_eq!(caps["limits"]["inspectElements"], 200);
        assert_eq!(caps["limits"]["inspectTextChars"], 16000);
        assert_eq!(caps["limits"]["domSelectorChars"], 256);
        assert_eq!(caps["limits"]["domMatchesDefault"], 20);
        assert_eq!(caps["limits"]["domMatchesMax"], 50);
        assert_eq!(caps["limits"]["domTextChars"], 160);
        assert_eq!(caps["limits"]["requestBytes"], 64 * 1024);
        assert_eq!(caps["limits"]["waitTimeoutMsMax"], 30000);
        assert_eq!(caps["mcp"]["resource"], "lightning://capabilities");
        let names: Vec<_> = caps["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), if cfg!(feature = "skydive") { 21 } else { 20 });
        assert!(names.contains(&"capabilities"));
        assert!(names.contains(&"dom"));
        for name in [
            "plugin_validate",
            "plugin_list",
            "plugin_install",
            "plugin_enable",
            "plugin_disable",
            "plugin_remove",
        ] {
            assert!(names.contains(&name));
        }
        assert_eq!(names.contains(&"run"), cfg!(feature = "skydive"));
        let dom = caps["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "dom")
            .unwrap();
        assert_eq!(dom["readOnly"], true);
        assert!(dom["limits"].as_str().unwrap().contains("256"));
        assert!(
            caps["notSupported"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().contains("JavaScript"))
        );
        assert!(
            caps["notSupported"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().contains("normal browser profile"))
        );
    }

    #[test]
    fn plugin_commands_validate_inputs_and_expose_permissions() {
        let request = parse_cli(&["plugin_enable", "demo", "[\"page.css\"]"]).unwrap();
        assert_eq!(
            request,
            json!({"action":"plugin_enable","id":"demo","grants":["page.css"]})
        );
        assert!(parse_cli(&["plugin_enable", "demo", "null"]).is_err());
        let mut bad = json!({"action":"plugin_enable","id":"demo","grants":["page.css",7]});
        assert!(validate(&mut bad, false).is_err());
        let mut extra = json!({"action":"plugin_list","profile":"default"});
        assert!(validate(&mut extra, false).is_err());
        let mut install = json!({"action":"plugin_install","manifest":"{}"});
        assert!(validate(&mut install, true).is_err());
        let tools = tools();
        let enable = tools.iter().find(|t| t["name"] == "plugin_enable").unwrap();
        assert_eq!(
            enable["inputSchema"]["properties"]["grants"]["type"],
            "array"
        );
    }

    #[test]
    fn cli_capabilities_never_reach_the_host_callback() {
        let mut called = false;
        let result = execute(&["capabilities"], &mut |_| {
            called = true;
            panic!("capabilities must not call the host");
        })
        .unwrap();
        assert!(!called);
        assert_eq!(result, capabilities());
        assert!(parse_cli(&["--help"]).is_err());
        assert!(USAGE.contains("capabilities"));
        assert!(USAGE.contains("dom SELECTOR [--limit N]"));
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
            json!([{"action":"dom","selector":"a"}]),
            json!([{"action":"capabilities"}]),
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
        assert!(responses[0]["result"]["capabilities"]["tools"].is_object());
        assert!(responses[0]["result"]["capabilities"]["resources"].is_object());
        let instructions = responses[0]["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("lightning://capabilities"));
        assert!(instructions.contains("inspect"));
        assert!(instructions.contains("dom"));
        assert_eq!(
            responses[1]["result"]["tools"].as_array().unwrap().len(),
            if cfg!(feature = "skydive") { 21 } else { 20 }
        );
        assert_eq!(responses[2]["result"]["content"][0]["text"], "[1,2]");
        assert_eq!(
            responses[3]["result"]["content"][0],
            json!({"type":"image","data":"aQ==","mimeType":"image/png"})
        );
        assert_eq!(responses[4]["result"]["isError"], true);
    }

    #[test]
    fn mcp_exposes_capabilities_resources_and_validates_dom() {
        let long_selector = "a".repeat(257);
        let input = format!(
            concat!(
                "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n"
            ),
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"resources/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"lightning://capabilities"}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"lightning://unknown"}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"capabilities"}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"main .row"}}}"#,
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"b","limit":5}}}"#,
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"a","limit":0}}}"#,
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"a","limit":51}}}"#,
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"   "}}}"#,
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"dom","arguments":{"selector":"__LONG__"}}}"#,
        )
        .replace("__LONG__", &long_selector);
        let responses = transcript(&input, |cmd| match cmd["action"].as_str() {
            Some("dom") => {
                match cmd["selector"].as_str() {
                    Some("main .row") => assert_eq!(cmd["limit"], 20),
                    Some("b") => assert_eq!(cmd["limit"], 5),
                    other => panic!("Unexpected selector {other:?}"),
                }
                Ok(json!({"count":1,"matches":[],"truncated":false}))
            }
            _ => panic!("Unexpected host command: {cmd}"),
        });
        assert_eq!(responses.len(), 12);
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(responses[0]["result"]["instructions"].is_string());
        assert_eq!(
            responses[0]["result"]["capabilities"]["resources"],
            json!({})
        );
        assert_eq!(
            responses[1]["result"]["resources"][0]["uri"],
            "lightning://capabilities"
        );
        assert_eq!(
            responses[1]["result"]["resources"][0]["mimeType"],
            "application/json"
        );
        assert_eq!(
            responses[2]["result"]["contents"][0]["uri"],
            "lightning://capabilities"
        );
        let text = responses[2]["result"]["contents"][0]["text"]
            .as_str()
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), capabilities());
        assert_eq!(responses[3]["error"]["code"], -32002);
        assert_eq!(responses[4]["error"]["code"], -32602);
        assert_eq!(
            responses[5]["result"]["content"][0]["text"],
            capabilities().to_string()
        );
        let dom_ok = json!({"count":1,"matches":[],"truncated":false}).to_string();
        assert_eq!(responses[6]["result"]["content"][0]["text"], dom_ok);
        assert_eq!(responses[7]["result"]["content"][0]["text"], dom_ok);
        for (index, response) in responses.iter().enumerate().take(12).skip(8) {
            assert_eq!(response["error"]["code"], -32602, "response {index}");
        }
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
