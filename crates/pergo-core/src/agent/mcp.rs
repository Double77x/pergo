//! MCP (Model Context Protocol) server over stdio.
//!
//! `pergo agent mcp` speaks JSON-RPC 2.0, one message per line on
//! stdin/stdout, so an MCP client (a coding agent) can call the same
//! service layer as the `pergo agent` CLI: every read command is a
//! tool, and the plan/apply mutation flow is exposed as the `plan`,
//! `apply` and `plans` tools. stdout is the protocol channel —
//! nothing else may be written to it; diagnostics belong on stderr
//! (this server writes none).

use super::plan::{self, PlanKind, PlanRequest};
use super::{AgentError, COMMANDS, run};
use crate::base::config::Config;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// Protocol versions this server can speak, newest first. The
/// client's requested version wins when it is in this list.
const SUPPORTED_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Serve the MCP protocol on the process stdio streams.
pub fn serve_stdio() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let _ = serve(stdin.lock(), stdout.lock());
}

/// Run the message loop until stdin closes. Generic over the streams
/// so tests can drive it with in-memory buffers.
pub fn serve<R: BufRead, W: Write>(reader: R, mut writer: W) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(response) = handle_line(line) else {
            continue;
        };
        writer.write_all(response.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    Ok(())
}

/// Handle one JSON-RPC message. Returns the response line, or `None`
/// for notifications (which never get a response).
fn handle_line(line: &str) -> Option<String> {
    let request: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return Some(error_line(
                &Value::Null,
                -32700,
                &format!("parse error: {error}"),
            ));
        }
    };
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let Some(id) = request.get("id").cloned() else {
        // Notification: acknowledge nothing, whatever it was.
        return None;
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => Some(result_line(&id, &initialize_result(&params))),
        "ping" => Some(result_line(&id, &json!({}))),
        "tools/list" => Some(result_line(&id, &json!({ "tools": tool_definitions() }))),
        "tools/call" => Some(match call_tool(&params) {
            Ok(result) => result_line(&id, &result),
            Err((code, message)) => error_line(&id, code, &message),
        }),
        other => Some(error_line(
            &id,
            -32601,
            &format!("method not found: {other}"),
        )),
    }
}

fn result_line(id: &Value, result: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn error_line(id: &Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
    .to_string()
}

fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let protocol = if SUPPORTED_PROTOCOLS.contains(&requested) {
        requested.to_string()
    } else {
        SUPPORTED_PROTOCOLS[0].to_string()
    };
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "pergo", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Pergo read tools mirror the pergo agent CLI. Mutations \
            require a plan: call pergo_plan, show its summary to the user, then \
            pergo_apply with the returned token.",
    })
}

/// The MCP tool catalogue: one tool per agent command, plus the
/// plan/apply flow. Names are `pergo_<command>` so they do not
/// collide with other servers a client may have connected.
fn tool_definitions() -> Value {
    let read_only = |name: &str, description: &str, schema: Value| {
        json!({
            "name": format!("pergo_{name}"),
            "description": description,
            "inputSchema": schema,
            "annotations": { "readOnlyHint": true },
        })
    };
    let empty_schema = || json!({ "type": "object", "properties": {} });
    let string_arg = |description: &str| json!({ "type": "string", "description": description });
    json!([
        read_only("updates", "Packages with available upgrades.", empty_schema()),
        read_only(
            "installed",
            "Installed packages, optionally filtered by a query.",
            json!({
                "type": "object",
                "properties": { "query": string_arg("Case-insensitive substring filter") },
            })
        ),
        read_only(
            "search",
            "Search package catalogs.",
            json!({
                "type": "object",
                "properties": { "query": string_arg("Package search text") },
                "required": ["query"],
            })
        ),
        read_only("caches", "Package-manager caches and junk groups with sizes.", empty_schema()),
        read_only("junk", "Junk groups only (the Caches tab junk side).", empty_schema()),
        read_only(
            "disk",
            "Disk usage summary for a folder: totals, categories, findings, largest entries.",
            json!({
                "type": "object",
                "properties": {
                    "path": string_arg("Folder to summarise"),
                    "top": { "type": "integer", "description": "Largest entries to include (default 20)" },
                },
                "required": ["path"],
            })
        ),
        read_only("broken", "Broken uninstall registry entries.", empty_schema()),
        read_only("autorun", "Startup entries and services.", empty_schema()),
        read_only(
            "cleaners",
            "History cleaner items for one kind.",
            json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["browsers", "office", "windows"] },
                },
                "required": ["kind"],
            })
        ),
        read_only("diagnose", "Storage hygiene summary: drives, cache totals, broken count.", empty_schema()),
        {
            "name": "pergo_plan",
            "description": "Plan a mutation (cache clear, update, uninstall, disk recycle, \
                history clean) without changing anything. Returns a single-use token \
                that expires in 15 minutes; show the summary to the user before applying.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["caches", "updates", "installed", "disk", "cleaners"] },
                    "targets": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Caches: manager names or junk group ids/names. \
                            Updates/installed: <source>:<id> pairs. Cleaners: item ids.",
                    },
                    "path": string_arg("Path to recycle (disk kind only)"),
                    "leftovers": {
                        "type": "boolean",
                        "description": "Also remove leftovers after uninstall (installed kind)",
                    },
                    "clean_kind": { "type": "string", "enum": ["browsers", "office", "windows"] },
                },
                "required": ["kind"],
            },
        },
        {
            "name": "pergo_apply",
            "description": "Apply a plan created with pergo_plan, by its token. \
                Revalidates every target first; each token works once.",
            "inputSchema": {
                "type": "object",
                "properties": { "token": string_arg("Plan token from pergo_plan") },
                "required": ["token"],
            },
        },
        {
            "name": "pergo_plans",
            "description": "List pending (unexpired) plans.",
            "inputSchema": empty_schema(),
            "annotations": { "readOnlyHint": true },
        },
    ])
}

/// Run one `tools/call`. Protocol-level failures (bad params,
/// unknown tool) become JSON-RPC errors; service failures become
/// tool results with `isError: true`, so clients see the agent
/// error code and message.
fn call_tool(params: &Value) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(Value::Null);
    if !args.is_null() && !args.is_object() {
        return Err((-32602, "tool arguments must be an object".to_string()));
    }
    let stripped = name.strip_prefix("pergo_").unwrap_or(name);
    if !COMMANDS.contains(&stripped) || stripped == "mcp" {
        return Err((-32602, format!("unknown tool '{name}'")));
    }
    let config = Config::load();
    let result = dispatch(stripped, &args, &config);
    match result {
        Ok(data) => Ok(json!({
            "content": [{ "type": "text", "text": data.to_string() }],
            "structuredContent": data,
            "isError": false,
        })),
        Err(error) => Ok(json!({
            "content": [{ "type": "text", "text": format!("{}: {}", error.code, error.message) }],
            "isError": true,
        })),
    }
}

fn dispatch(command: &str, args: &Value, config: &Config) -> Result<Value, AgentError> {
    let text_arg = |key: &str| args.get(key).and_then(Value::as_str);
    match command {
        "installed" => run(command, &optional_arg(text_arg("query"))),
        "search" => {
            let Some(query) = text_arg("query") else {
                return Err(AgentError::usage(
                    "missing required argument: query".to_string(),
                ));
            };
            run(command, &[query.to_string()])
        }
        "cleaners" => {
            let Some(kind) = text_arg("kind") else {
                return Err(AgentError::usage(
                    "missing required argument: kind".to_string(),
                ));
            };
            run(command, &[kind.to_string()])
        }
        "disk" => {
            let Some(path) = text_arg("path") else {
                return Err(AgentError::usage(
                    "missing required argument: path".to_string(),
                ));
            };
            let mut cli_args = vec![path.to_string()];
            if let Some(top) = args.get("top").and_then(Value::as_u64) {
                cli_args.push("--top".to_string());
                cli_args.push(top.to_string());
            }
            run(command, &cli_args)
        }
        "plan" => {
            let request = plan_request_from_args(args)?;
            let summary = plan::create_plan(config, &request)?;
            serde_json::to_value(summary).map_err(|error| {
                AgentError::coded("internal", format!("could not encode result: {error}"))
            })
        }
        "apply" => {
            let Some(token) = text_arg("token") else {
                return Err(AgentError::usage(
                    "missing required argument: token".to_string(),
                ));
            };
            let applied = plan::apply_plan(config, token)?;
            serde_json::to_value(applied).map_err(|error| {
                AgentError::coded("internal", format!("could not encode result: {error}"))
            })
        }
        "plans" => serde_json::to_value(plan::list_plans(config)).map_err(|error| {
            AgentError::coded("internal", format!("could not encode result: {error}"))
        }),
        _ => run(command, &[]),
    }
}

fn optional_arg(value: Option<&str>) -> Vec<String> {
    value.map_or_else(Vec::new, |text| vec![text.to_string()])
}

fn plan_request_from_args(args: &Value) -> Result<PlanRequest, AgentError> {
    let kind_text = args
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| AgentError::usage("missing required argument: kind".to_string()))?;
    let kind = PlanKind::parse(kind_text)?;
    let targets = args
        .get("targets")
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<String>>()
        });
    let clean_kind = match args.get("clean_kind").and_then(Value::as_str) {
        Some(text) => Some(super::parse_clean_kind(text)?),
        None => None,
    };
    Ok(PlanRequest {
        kind,
        targets,
        path: args
            .get("path")
            .and_then(Value::as_str)
            .map(std::path::PathBuf::from),
        leftovers: args
            .get("leftovers")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        clean_kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn round_trip(input: &str) -> Vec<Value> {
        let mut output: Vec<u8> = Vec::new();
        serve(Cursor::new(input.as_bytes()), &mut output)
            .unwrap_or_else(|error| panic!("serve: {error}"));
        String::from_utf8_lossy(&output)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    #[test]
    fn initialize_tools_list_and_ping() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n",
        );
        let responses = round_trip(input);
        assert_eq!(responses.len(), 3, "{responses:?}");
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], "pergo");
        let names: Vec<&str> =
            responses[1]["result"]["tools"]
                .as_array()
                .map_or_else(Vec::new, |tools| {
                    tools
                        .iter()
                        .filter_map(|tool| tool["name"].as_str())
                        .collect()
                });
        assert!(names.contains(&"pergo_updates"), "{names:?}");
        assert!(names.contains(&"pergo_plan"), "{names:?}");
        assert!(names.contains(&"pergo_apply"), "{names:?}");
        assert_eq!(responses[2]["result"], json!({}));
    }

    #[test]
    fn unknown_method_and_bad_json_are_protocol_errors() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"no/such\"}\n",
            "not json\n",
        );
        let responses = round_trip(input);
        assert_eq!(responses.len(), 2, "{responses:?}");
        assert_eq!(responses[0]["error"]["code"], -32601);
        assert_eq!(responses[1]["error"]["code"], -32700);
    }

    #[test]
    fn unknown_tool_is_a_protocol_error_and_missing_argument_a_tool_error() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"pergo_nope\",\"arguments\":{}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"pergo_search\",\"arguments\":{}}}\n",
        );
        let responses = round_trip(input);
        assert_eq!(responses.len(), 2, "{responses:?}");
        assert_eq!(responses[0]["error"]["code"], -32602);
        assert_eq!(responses[1]["result"]["isError"], true);
    }
}
