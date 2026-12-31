//! Runs the program and talks to it as Winc does.

use serde_json::{Value, json};
use std::io::BufReader;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};
use winc_plugin::wire;

struct Winc {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Winc {
    fn open(language: &str, text: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_winc-word-complete"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut winc = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        };
        winc.notify("winc/initialize", json!({"protocol":1,"locale":"en-US"}));
        winc.notify(
            "winc/documentOpened",
            json!({"document":4,"revision":1,"language":language,"text":text}),
        );
        winc
    }

    fn notify(&mut self, method: &str, params: Value) {
        let message = json!({"jsonrpc":"2.0","method":method,"params":params});
        wire::write(&mut self.input, &message).unwrap();
    }

    fn complete(&mut self, line: usize, column: usize, items: Value) -> Value {
        let params = json!({"document":4,"revision":1,"trigger":"invoked",
            "position":{"line":line,"column":column},"items":items});
        let message = json!({"jsonrpc":"2.0","id":1,"method":"winc/completion","params":params});
        wire::write(&mut self.input, &message).unwrap();
        loop {
            let reply = wire::read(&mut self.output).expect("the plugin is running");
            if reply["id"] == 1 {
                return reply;
            }
        }
    }
}

impl Drop for Winc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn labels(reply: &Value) -> Vec<&str> {
    (reply["result"]["items"].as_array().unwrap().iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect()
}

#[test]
fn follows_edits() {
    let mut winc = Winc::open("markdown", "ação relatório\n\n");
    winc.notify(
        "winc/documentChanged",
        json!({"document":4,"baseRevision":1,"revision":2,"changes":[
            {"start":{"line":1,"column":6},"end":{"line":1,"column":15},"text":"resumo"},
            {"start":{"line":2,"column":1},"end":{"line":2,"column":1},"text":"re"}]}),
    );
    let reply = winc.complete(2, 3, json!([]));
    assert_eq!(labels(&reply), ["resumo"]);
    assert_eq!(reply["result"]["isIncomplete"], false);
}

#[test]
fn does_not_repeat_server_candidates() {
    let mut winc = Winc::open("rust", "push_all push_one\npu");
    let reply = winc.complete(2, 3, json!([{"label":"push_all(…)","kind":2}]));
    assert_eq!(labels(&reply), ["push_one"]);
    assert!(reply["result"].get("keep").is_none());
}

#[test]
fn refuses_a_closed_document() {
    let mut winc = Winc::open("rust", "word");
    winc.notify("winc/documentClosed", json!({"document":4}));
    assert_eq!(winc.complete(1, 1, json!([]))["error"]["code"], -32602);
}

/// Winc waits 300 ms. Run with `--release`, since a debug build is much slower.
#[test]
#[cfg_attr(debug_assertions, ignore)]
fn answers_in_time_in_a_large_file() {
    let line = |n: usize| format!("let value_{n} = compute_{}(other_{});\n", n % 977, n % 5003);
    let text: String = (0..300_000).map(line).collect();
    assert!(text.len() > 10 << 20);
    let mut winc = Winc::open("rust", &text);
    winc.complete(1, 1, json!([]));
    let start = Instant::now();
    let reply = winc.complete(150_000, 6, json!([]));
    let took = start.elapsed();
    println!("{} bytes: {took:?}", text.len());
    assert_eq!(labels(&reply).len(), 500);
    assert!(took < Duration::from_millis(300), "{took:?}");
}
