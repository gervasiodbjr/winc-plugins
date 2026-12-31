//! Runs the program as Winc does, with a file kept in memory by the test.

use serde_json::{Value, json};
use std::io::BufReader;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use winc_plugin::wire;

struct Winc {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    file: Vec<u8>,
    /// Makes the next write fail as if another program had changed the file.
    conflict: bool,
}

impl Winc {
    fn open(file: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_winc-markdown-better-format"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut winc = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            file: file.as_bytes().to_vec(),
            conflict: false,
        };
        winc.notify(
            "winc/initialize",
            json!({"protocol":1,"locale":"en-US","settings":{}}),
        );
        winc.notify(
            "winc/pageOpened",
            json!({"page":"document","tab":7,"path":"/n/a.md","remote":null}),
        );
        assert_eq!(winc.next("winc/setDirty")["dirty"], false);
        winc
    }

    fn send(&mut self, message: Value) {
        wire::write(&mut self.input, &message).unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}));
    }

    fn event(&mut self, method: &str, mut params: Value) {
        params["page"] = json!("document");
        params["tab"] = json!(7);
        self.notify(method, params);
    }

    /// Answers the plugin's requests until a message for which `wanted` returns a value.
    fn until<T>(&mut self, wanted: impl Fn(&Value) -> Option<T>) -> T {
        loop {
            let m = wire::read(&mut self.output).expect("the plugin is running");
            if let Some(found) = wanted(&m) {
                return found;
            }
            let p = &m["params"];
            let mut answer = json!({"jsonrpc":"2.0","id":m["id"]});
            match m["method"].as_str() {
                Some("winc/readFile") => {
                    assert_eq!(p["tab"], 7);
                    let at = p["offset"].as_u64().unwrap() as usize;
                    let end = (at + p["length"].as_u64().unwrap() as usize).min(self.file.len());
                    let part = wire::encode(&self.file[at..end]);
                    answer["result"] = json!({"base64":part,"length":self.file.len()});
                }
                Some("winc/writeFile") => {
                    assert_eq!(p["saveToken"], "t");
                    if std::mem::take(&mut self.conflict) {
                        answer["error"] = json!({"code":-32011,"message":"changed"});
                    } else {
                        self.file = wire::decode(p["base64"].as_str().unwrap()).unwrap();
                        answer["result"] = json!({"written":true});
                    }
                }
                Some("winc/focus") => answer["result"] = Value::Null,
                _ => continue,
            }
            self.send(answer);
        }
    }

    fn next(&mut self, method: &str) -> Value {
        self.until(|m| (m["method"] == method).then(|| m["params"].clone()))
    }

    fn request(&mut self, method: &str, version: u64) -> Value {
        self.send(
            json!({"jsonrpc":"2.0","id":99,"method":method,"params":{"page":"document",
            "tab":7,"version":version,"path":"/n/a.md","remote":null,"saveToken":"t"}}),
        );
        self.until(|m| (m["id"] == 99 && m["method"].is_null()).then(|| m.clone()))
    }

    /// Clicks a block and returns the id of its field.
    fn edit(&mut self, block: &Value) -> Value {
        self.event("winc/click", json!({"id":block}));
        self.until(|m| {
            let id = &m["params"]["node"]["children"][0]["id"];
            id.is_string().then(|| id.clone())
        })
    }
}

impl Drop for Winc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn blocks(render: &Value) -> Vec<Value> {
    let children = render["nodes"][0]["children"].as_array().unwrap();
    children.iter().map(|b| b["id"].clone()).collect()
}

#[test]
fn edits_and_saves_one_block() {
    let mut winc = Winc::open("# Título\n\n\n\num\n\n\nfim\n");
    let ids = blocks(&winc.next("winc/render"));
    assert_eq!(ids.len(), 3);
    let field = winc.edit(&ids[1]);
    winc.event("winc/focused", json!({"id":field}));
    winc.event("winc/input", json!({"id":field,"value":"ação","version":1}));
    let state = winc.next("winc/setDirty");
    assert_eq!(
        (&state["dirty"], &state["version"]),
        (&json!(true), &json!(1))
    );
    // Saving works while the block is still open.
    assert_eq!(winc.request("winc/save", 1)["result"], true);
    assert_eq!(winc.file, "# Título\n\n\n\nação\n\n\nfim\n".as_bytes());
    winc.event("winc/key", json!({"id":field,"key":"escape"}));
    let closed = winc.next("winc/update");
    assert_eq!(closed["node"]["children"][0]["source"], "ação");
}

#[test]
fn clicking_another_block_keeps_the_text() {
    let mut winc = Winc::open("um\n\ndois\n\ntres");
    let ids = blocks(&winc.next("winc/render"));
    let field = winc.edit(&ids[0]);
    winc.event("winc/focused", json!({"id":field}));
    winc.event(
        "winc/input",
        json!({"id":field,"value":"a\n\nb","version":1}),
    );
    winc.event("winc/focused", json!({"id":null}));
    let after = blocks(&winc.next("winc/render"));
    assert_eq!((after.len(), &after[3]), (4, &ids[2]));
    let last = winc.edit(&ids[2]);
    winc.event("winc/input", json!({"id":last,"value":"3","version":2}));
    assert_eq!(winc.request("winc/save", 2)["result"], true);
    assert_eq!(winc.file, b"a\n\nb\n\ndois\n\n3");
}

#[test]
fn a_conflict_overwrites_nothing_and_revert_reads_the_disk() {
    let mut winc = Winc::open("um");
    let ids = blocks(&winc.next("winc/render"));
    let field = winc.edit(&ids[0]);
    winc.event("winc/input", json!({"id":field,"value":"meu","version":1}));
    winc.file = b"de fora".to_vec();
    winc.conflict = true;
    assert_eq!(winc.request("winc/save", 1)["error"]["code"], -32011);
    assert_eq!(winc.file, b"de fora");
    assert_eq!(winc.request("winc/save", 0)["error"]["code"], -32002);
    assert_eq!(winc.request("winc/revert", 1)["result"], true);
    assert_eq!(winc.request("winc/save", 1)["result"], true);
    assert_eq!(winc.file, b"de fora");
}

#[test]
fn an_empty_file_opens_and_saves() {
    let mut winc = Winc::open("");
    let ids = blocks(&winc.next("winc/render"));
    let field = winc.edit(&ids[0]);
    winc.event("winc/input", json!({"id":field,"value":"olá","version":1}));
    assert_eq!(winc.request("winc/save", 1)["result"], true);
    assert_eq!(winc.file, "olá".as_bytes());
}
