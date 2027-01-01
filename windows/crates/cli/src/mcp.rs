//! `toolshed --mcp`: a Model Context Protocol server over stdin and stdout, so an AI agent can
//! run Toolshed's tools on this PC. Only JSON-RPC messages may go to stdout.
//!
//! As in the Mac app (MCPServer.swift), tool calls run one at a time, in order, on their own
//! thread. Everything else is answered at once, so a ping or a cancel doesn't wait behind a long
//! job, and a cancelled request gets no answer.

use crate::actions::{self, Action, Args};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

/// What a call answers while the switch in Setup is off.
const OFF: &str = "AI agent access is turned off. Turn it on in Toolshed under Setup.";

type Sender = Arc<dyn Fn(Value) + Send + Sync>;

fn all() -> impl Iterator<Item = &'static Action> {
    actions::ACTIONS.iter().chain(actions::GENERIC)
}

fn reply(send: &Sender, id: &Value, result: Value) {
    send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

fn schema(action: &Action) -> Value {
    let mut schema = action.schema();
    if action.name == "run_tool" {
        schema["properties"]["paths"] = json!({ "type": "array", "items": { "type": "string" }, "description": "Absolute file paths, for a file tool" });
        schema["properties"]["options"] = json!({ "type": "object", "description": "Option values by name, from describe_tool" });
    }
    schema
}

/// Whether Setup has agent access turned off (`mcpOff` in the app's settings). Read at every call,
/// so the switch works without restarting the agent.
fn turned_off(settings: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(settings) else { return false };
    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).is_ok_and(|all| all["mcpOff"] == json!(true))
}

/// One `tools/call` waiting its turn.
struct Job {
    id: Value,
    params: Value,
    cancel: Arc<AtomicBool>,
}

type Cancels = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

fn call(job: &Job, send: &Sender, settings: &Path, find: &dyn Fn(&str) -> Option<&'static Action>) {
    let cancelled = || job.cancel.load(Ordering::Relaxed);
    if cancelled() {
        return;
    }
    let Some(action) = job.params.get("name").and_then(Value::as_str).and_then(find) else {
        return send(json!({ "jsonrpc": "2.0", "id": job.id, "error": { "code": -32602, "message": "Unknown tool" } }));
    };
    if turned_off(settings) {
        return reply(send, &job.id, failure(OFF));
    }
    let args: Args = job.params.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default();
    // A tool that panics must not take the server with it.
    let outcome = actions::with_cancel(job.cancel.clone(), || {
        std::panic::catch_unwind(|| (action.run)(&args)).unwrap_or_else(|_| Err("That couldn't be done.".into()))
    });
    if cancelled() {
        return;
    }
    match outcome {
        Ok(lines) => {
            let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
            let mut result = json!({ "content": [{ "type": "text", "text": text }] });
            // Any file that failed marks the call, like the command line's exit status.
            if lines.iter().any(|l| l.failed) {
                result["isError"] = json!(true);
            }
            reply(send, &job.id, result);
        }
        Err(message) => reply(send, &job.id, failure(&message)),
    }
}

/// Serves the messages in `lines` until they end, then finishes the calls still waiting.
fn run(lines: impl Iterator<Item = String>, send: Sender, settings: PathBuf, find: impl Fn(&str) -> Option<&'static Action> + Send + 'static) {
    let cancels: Cancels = Arc::default();
    let (queue, jobs) = mpsc::channel::<Job>();
    let worker = {
        let (send, cancels) = (send.clone(), cancels.clone());
        std::thread::spawn(move || {
            for job in jobs {
                call(&job, &send, &settings, &find);
                cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(&job.id.to_string());
            }
        })
    };
    for line in lines {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(method) = message.get("method").and_then(Value::as_str) else { continue };
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        if method == "notifications/cancelled" {
            if let Some(flag) = params.get("requestId").and_then(|id| cancels.lock().unwrap_or_else(|e| e.into_inner()).get(&id.to_string()).cloned()) {
                flag.store(true, Ordering::Relaxed);
            }
            continue;
        }
        // Other notifications carry no id and need no reply.
        let Some(id) = message.get("id") else { continue };
        match method {
            "initialize" => reply(&send, id, json!({
                "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "toolshed", "version": env!("CARGO_PKG_VERSION") },
            })),
            "ping" => reply(&send, id, json!({})),
            "tools/list" => reply(&send, id, json!({
                "tools": all().map(|action| json!({ "name": action.name, "description": action.description, "inputSchema": schema(action) })).collect::<Vec<_>>(),
            })),
            "tools/call" => {
                let cancel = Arc::new(AtomicBool::new(false));
                cancels.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), cancel.clone());
                let _ = queue.send(Job { id: id.clone(), params, cancel });
            }
            _ => send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })),
        }
    }
    drop(queue);
    let _ = worker.join();
}

pub fn serve() -> i32 {
    let send: Sender = Arc::new(|message: Value| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    });
    // A panic message belongs on stderr only; the default hook already writes there.
    let lines = std::io::stdin().lock().lines().map_while(Result::ok);
    let settings = toolshed_kit::paths::app_data().join("settings.json");
    run(lines, send, settings, |name| all().find(|a| a.name == name));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Line;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    static STARTED: AtomicUsize = AtomicUsize::new(0);

    /// Runs until it is cancelled (or gives up), as a long job does.
    fn slow(_: &Args) -> Result<Vec<Line>, String> {
        STARTED.fetch_add(1, Ordering::SeqCst);
        let since = Instant::now();
        while !actions::cancelled() {
            if since.elapsed() > Duration::from_secs(20) {
                return Err("never cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(vec![])
    }

    fn quick(_: &Args) -> Result<Vec<Line>, String> {
        Ok(vec![Line { text: "done".into(), failed: false }])
    }

    static TEST: [Action; 2] = [
        Action { name: "slow", description: "", params: &[], paths: false, run: slow },
        Action { name: "quick", description: "", params: &[], paths: false, run: quick },
    ];

    fn start(settings: PathBuf) -> (mpsc::Sender<String>, mpsc::Receiver<Value>, std::thread::JoinHandle<()>) {
        let (input, lines) = mpsc::channel::<String>();
        let (output, answers) = mpsc::channel::<Value>();
        let output = Mutex::new(output);
        let send: Sender = Arc::new(move |v| {
            let _ = output.lock().unwrap().send(v);
        });
        let server = std::thread::spawn(move || run(lines.into_iter(), send, settings, |name| TEST.iter().find(|a| a.name == name)));
        (input, answers, server)
    }

    fn call_line(id: u32, name: &str) -> String {
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name } }).to_string()
    }

    fn cancel_line(id: u32) -> String {
        json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }).to_string()
    }

    fn next(answers: &mpsc::Receiver<Value>) -> Value {
        answers.recv_timeout(Duration::from_secs(10)).expect("no answer")
    }

    #[test]
    fn a_ping_does_not_wait_and_cancelled_calls_get_no_answer() {
        let (input, answers, server) = start(PathBuf::from("no-such-settings.json"));
        input.send(call_line(1, "slow")).unwrap();
        input.send(call_line(2, "quick")).unwrap();
        input.send(call_line(3, "quick")).unwrap();
        input.send(json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" }).to_string()).unwrap();
        // The ping overtakes all three calls.
        assert_eq!(next(&answers)["id"], 4);
        while STARTED.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        input.send(cancel_line(2)).unwrap(); // still waiting its turn
        input.send(cancel_line(1)).unwrap(); // running
        let answer = next(&answers);
        assert_eq!(answer["id"], 3);
        assert_eq!(answer["result"]["content"][0]["text"], "done");
        drop(input);
        server.join().unwrap();
        assert!(answers.try_recv().is_err(), "a cancelled request was answered");
    }

    #[test]
    fn the_setup_switch_is_read_at_every_call() {
        let folder = std::env::temp_dir().join(format!("toolshed-mcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let settings = folder.join("settings.json");
        let (input, answers, server) = start(settings.clone());

        std::fs::write(&settings, r#"{"mcpOff":true}"#).unwrap();
        input.send(call_line(1, "quick")).unwrap();
        let answer = next(&answers);
        assert_eq!(answer["result"]["isError"], true);
        assert_eq!(answer["result"]["content"][0]["text"], OFF);
        // The server still connects.
        input.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string()).unwrap();
        assert!(next(&answers)["result"]["tools"].as_array().is_some_and(|t| !t.is_empty()));

        std::fs::write(&settings, r#"{"mcpOff":false}"#).unwrap();
        input.send(call_line(3, "quick")).unwrap();
        assert_eq!(next(&answers)["result"]["content"][0]["text"], "done");
        drop(input);
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(folder);
    }
}
