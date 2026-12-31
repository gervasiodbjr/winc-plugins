//! The page of a Markdown file: draws its blocks, edits one at a time and saves.

use crate::blocks::{self, Kind};
use crate::document::{Block, Document};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use winc_plugin::{Call, Cancel, Fault, Handler, Host, Location, Reply, RpcError, wire};

const PAGE: &str = "document";
const TIMEOUT: Duration = Duration::from_secs(50);
/// Bytes per file request.
const CHUNK: usize = 512 * 1024;
const FILE_LIMIT: usize = 16 * 1024 * 1024;
/// Characters of an ordinary field. Longer blocks use a code field.
const FIELD: usize = 10_000;
const CODE_FIELD: usize = 100_000;
/// Bytes of one Markdown node.
const MARKDOWN: usize = 262_144;
/// Bytes of source per page, below Winc's limit of 1,000,000 characters.
const PAGE_BYTES: usize = 900_000;
/// Blocks drawn at first and added by the button. A block takes two nodes of 4096.
const STEP: usize = 500;
const MAX_BLOCKS: usize = 1900;
const CHECKPOINT: usize = 65_536;
const CONFLICT: i32 = -32011;

struct Editing {
    block: u64,
    /// The id of the field. It is new each time, because Winc keeps the text of a known id.
    field: String,
    focused: bool,
}

struct Page {
    location: Location,
    doc: Document,
    version: u64,
    editing: Option<Editing>,
    shown: usize,
}

#[derive(Default)]
struct State {
    pages: HashMap<u64, Page>,
    /// Files that could not be shown, for the button that opens the text editor.
    failed: HashMap<u64, Location>,
    fields: u64,
}

#[derive(Default)]
pub struct Plugin(Mutex<State>);

fn read(host: &Host, tab: u64, location: &Location) -> Result<Vec<u8>, RpcError> {
    let mut data = Vec::new();
    loop {
        let mut params = location.to_value();
        params["tab"] = json!(tab);
        params["offset"] = json!(data.len());
        params["length"] = json!(CHUNK);
        let reply = host.request("winc/readFile", params, TIMEOUT, &Cancel::default())?;
        let total = reply["length"].as_u64().ok_or(Fault::Failed)? as usize;
        if total > FILE_LIMIT {
            return Err(Fault::Limit.into());
        }
        let bytes = (reply["base64"].as_str())
            .and_then(wire::decode)
            .ok_or(Fault::Failed)?;
        data.extend_from_slice(&bytes);
        if data.len() == total {
            return Ok(data);
        }
        if bytes.is_empty() || data.len() > total {
            return Err(Fault::Failed.into());
        }
    }
}

/// Writes the whole file. Winc replaces it only if it is still the version this page read.
fn write(
    host: &Host,
    location: &Location,
    token: &str,
    bytes: &[u8],
    cancel: &Cancel,
) -> Result<(), RpcError> {
    let mut at = 0;
    loop {
        let end = (at + CHUNK).min(bytes.len());
        let mut params = location.to_value();
        params["saveToken"] = json!(token);
        params["base64"] = json!(wire::encode(&bytes[at..end]));
        if bytes.len() > CHUNK {
            params["offset"] = json!(at);
            params["length"] = json!(bytes.len());
        }
        let reply = host.request("winc/writeFile", params, TIMEOUT, cancel)?;
        at = end;
        if reply["written"] != json!(at == bytes.len()) {
            return Err(Fault::Failed.into());
        }
        if at == bytes.len() {
            return Ok(());
        }
    }
}

fn block_id(id: &Value) -> Option<u64> {
    id.as_str()?.strip_prefix('b')?.parse().ok()
}

/// The local file a relative link of the document points to.
fn linked(location: &Location, url: &str) -> Option<PathBuf> {
    let path = url.split(['#', '?']).next().filter(|p| !p.is_empty())?;
    if path.contains(':') {
        return None;
    }
    let raw = path.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        let hex = (raw[at] == b'%')
            .then(|| path.get(at + 1..at + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(raw[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    Some(
        location
            .local()?
            .parent()?
            .join(String::from_utf8(bytes).ok()?),
    )
}

impl Page {
    /// A block as drawn while it is not edited.
    fn view(&self, host: &Host, block: &Block) -> Value {
        let source = self.doc.source(block);
        let child = if source.is_empty() {
            json!({"type":"text","text":host.tr("empty"),"muted":true})
        } else if block.kind == Kind::Properties {
            let field = self.doc.field(block);
            let lines: Vec<&str> = field.lines().collect();
            let body = lines[1..lines.len().saturating_sub(1).max(1)].join("\n");
            json!({"type":"code","language":"yaml","text":body})
        } else if blocks::invisible(source) {
            json!({"type":"code","language":"markdown","text":self.doc.field(block)})
        } else {
            let shown = blocks::display(source, &self.doc.definitions);
            if shown.len() > MARKDOWN {
                json!({"type":"text","text":host.tr("tooLong"),"muted":true})
            } else {
                json!({"type":"markdown","source":shown})
            }
        };
        json!({"type":"box","id":format!("b{}", block.id),"click":true,"children":[child]})
    }

    fn field(&self, block: &Block, field: &str) -> Value {
        let text = self.doc.field(block);
        let input = if text.chars().count() <= FIELD {
            json!({"type":"input","id":field,"multiline":true,"value":text,"keys":["escape"]})
        } else {
            json!({"type":"code","id":field,"editable":true,"language":"markdown","text":text})
        };
        json!({"type":"box","id":format!("b{}", block.id),"children":[input]})
    }

    fn node(&self, host: &Host, block: &Block) -> Value {
        match &self.editing {
            Some(e) if e.block == block.id => self.field(block, &e.field),
            _ => self.view(host, block),
        }
    }

    fn render(&self, host: &Host, tab: u64) {
        let mut size = 0;
        let mut children = Vec::new();
        for block in self.doc.blocks().iter().take(self.shown) {
            size += block.range.len();
            if size > PAGE_BYTES && !children.is_empty() {
                break;
            }
            children.push(self.node(host, block));
        }
        let hidden = children.len() < self.doc.blocks().len();
        let more = hidden && children.len() == self.shown && self.shown < MAX_BLOCKS;
        let mut nodes = vec![json!({"type":"box","id":"doc","gap":0,"children":children})];
        if more {
            nodes.push(json!({"type":"button","id":"more","text":host.tr("more")}));
        } else if hidden {
            nodes.push(json!({"type":"button","id":"openText","text":host.tr("openText")}));
        }
        host.notify("winc/render", json!({"page":PAGE,"tab":tab,"nodes":nodes}));
    }

    fn update(&self, host: &Host, tab: u64, block: u64) {
        if let Some(block) = self.doc.block(block) {
            let id = format!("b{}", block.id);
            let node = self.node(host, block);
            host.notify(
                "winc/update",
                json!({"page":PAGE,"tab":tab,"id":id,"node":node}),
            );
        }
    }

    /// Reports the state of the file. This also tells Winc that the page can be saved.
    fn report(&self, host: &Host, tab: u64) {
        let dirty = self.doc.dirty();
        let mut params = json!({"page":PAGE,"tab":tab,"dirty":dirty,"version":self.version});
        if dirty && self.doc.text().len() <= CHECKPOINT {
            params["checkpoint"] = json!(self.doc.text());
        }
        host.notify("winc/setDirty", params);
    }

    /// Returns the edited block to its formatted form. The text is already in the document.
    fn close(&mut self, host: &Host, tab: u64) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        if self.doc.reparse() {
            self.render(host, tab);
        } else {
            self.update(host, tab, editing.block);
        }
    }

    fn open(&mut self, host: &Host, tab: u64, id: u64, field: String) {
        self.close(host, tab);
        // Closing the previous block can merge this one into another.
        let Some(block) = self.doc.block(id) else {
            return;
        };
        if self.doc.field(block).chars().count() > CODE_FIELD {
            host.notify("winc/notify", json!({"message":host.tr("tooLong")}));
            return;
        }
        self.editing = Some(Editing {
            block: id,
            field: field.clone(),
            focused: false,
        });
        self.update(host, tab, id);
        host.request_then(
            "winc/focus",
            json!({"page":PAGE,"tab":tab,"id":field,"at":"end"}),
            |_, _| {},
        );
    }

    fn is_field(&self, id: &Value) -> bool {
        (self.editing.as_ref()).is_some_and(|e| id.as_str() == Some(&e.field))
    }
}

impl State {
    fn field(&mut self) -> String {
        self.fields += 1;
        format!("e{}", self.fields)
    }

    fn opened(&mut self, host: &Host, tab: u64, params: &Value) {
        if self.pages.contains_key(&tab) {
            return;
        }
        let Ok(location) = Location::parse(params) else {
            return;
        };
        let (key, name) = match read(host, tab, &location) {
            Ok(bytes) => match Document::new(bytes, 0) {
                Some(doc) => {
                    let page = Page {
                        location,
                        doc,
                        version: 0,
                        editing: None,
                        shown: STEP,
                    };
                    page.report(host, tab);
                    page.render(host, tab);
                    self.pages.insert(tab, page);
                    return;
                }
                None => ("notText", location),
            },
            Err(e) if e.code() == Fault::Limit.code() => ("tooBig", location),
            Err(_) => ("readFailed", location),
        };
        self.failed.insert(tab, name);
        let nodes = json!([
            {"type":"text","text":host.tr(key)},
            {"type":"button","id":"openText","text":host.tr("openText")},
        ]);
        host.notify("winc/render", json!({"page":PAGE,"tab":tab,"nodes":nodes}));
    }

    fn event(&mut self, host: &Host, method: &str, tab: u64, params: &Value) {
        let id = &params["id"];
        if method == "winc/click" && id == "openText" {
            let location = (self.pages.get(&tab).map(|p| &p.location)).or(self.failed.get(&tab));
            if let Some(location) = location {
                let mut target = location.to_value();
                target["view"] = json!("text");
                host.notify("winc/openFile", target);
            }
            return;
        }
        let field = self.field();
        let Some(page) = self.pages.get_mut(&tab) else {
            return;
        };
        match method {
            "winc/input" | "winc/submit" => {
                if let Some(version) = params["version"].as_u64() {
                    page.version = page.version.max(version);
                }
                if page.is_field(id)
                    && let Some(value) = params["value"].as_str()
                    && let Some(block) = page.editing.as_ref().map(|e| e.block)
                {
                    page.doc.edit(block, value);
                }
                page.report(host, tab);
                if method == "winc/submit" && page.is_field(id) {
                    page.close(host, tab);
                }
            }
            "winc/key" if params["key"] == "escape" && page.is_field(id) => page.close(host, tab),
            "winc/focused" => {
                let own = page.is_field(id);
                if let Some(editing) = &mut page.editing {
                    if own {
                        editing.focused = true;
                    } else if editing.focused {
                        page.close(host, tab);
                    }
                }
            }
            "winc/click" => {
                if let Some(url) = params["url"].as_str() {
                    if let Some(path) = linked(&page.location, url) {
                        host.notify("winc/openFile", json!({"path":path,"remote":null}));
                    }
                } else if id == "more" {
                    page.shown = (page.shown + STEP).min(MAX_BLOCKS);
                    page.render(host, tab);
                } else if let Some(block) = block_id(id) {
                    page.open(host, tab, block, field);
                }
            }
            _ => {}
        }
    }

    fn save(&mut self, host: &Host, call: &mut Call, tab: u64) -> Reply {
        let page = self.pages.get_mut(&tab).ok_or(Fault::Stale)?;
        let params = &call.params;
        if params["version"].as_u64() != Some(page.version) {
            return Err(Fault::Stale.into());
        }
        let token = params["saveToken"].as_str().ok_or(Fault::Invalid)?;
        let target = Location::parse(params)?;
        write(host, &target, token, &page.doc.bytes(), &call.cancel).map_err(|e| {
            if e.code() == CONFLICT {
                RpcError::new(CONFLICT, "conflict")
            } else {
                e
            }
        })?;
        page.location = target;
        page.doc.mark_saved();
        Ok(json!(true))
    }

    fn revert(&mut self, host: &Host, call: &Call, tab: u64) -> Reply {
        let page = self.pages.get_mut(&tab).ok_or(Fault::Stale)?;
        let bytes = read(host, tab, &page.location)?;
        page.doc = Document::new(bytes, page.doc.next_id()).ok_or(Fault::Failed)?;
        page.editing = None;
        if let Some(version) = call.params["version"].as_u64() {
            page.version = version;
        }
        page.render(host, tab);
        Ok(json!(true))
    }
}

impl Handler for Plugin {
    fn notify(&self, host: &Host, method: &str, params: Value) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(method, "winc/initialize" | "winc/settingsChanged") {
            // Winc itself has no Portuguese, so its locale cannot select these texts.
            let language = params["settings"]["language"].as_str().unwrap_or("pt-BR");
            host.messages().select(language);
            for (tab, page) in &state.pages {
                page.render(host, *tab);
            }
            return;
        }
        let Some(tab) = params["tab"].as_u64().filter(|_| params["page"] == PAGE) else {
            return;
        };
        match method {
            "winc/pageOpened" => state.opened(host, tab, &params),
            "winc/pageClosed" => {
                state.pages.remove(&tab);
                state.failed.remove(&tab);
            }
            "winc/pageMoved" => {
                if let (Some(page), Ok(to)) = (state.pages.get_mut(&tab), Location::parse(&params))
                {
                    page.location = to;
                }
            }
            _ => state.event(host, method, tab, &params),
        }
    }

    fn request(&self, host: &Host, call: &mut Call) -> Reply {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let tab = call.params["tab"].as_u64().ok_or(Fault::Invalid)?;
        match call.method.as_str() {
            "winc/save" => state.save(host, call, tab),
            "winc/revert" => state.revert(host, call, tab),
            _ => Err(Fault::Method.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_links_resolve_beside_the_file() {
        let at = Location::Local(PathBuf::from("/notas/a.md"));
        let to = |url| linked(&at, url).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(to("sub/b%20c.md#x").as_deref(), Some("/notas/sub/b c.md"));
        assert_eq!(to("a%é.md").as_deref(), Some("/notas/a%é.md"));
        assert_eq!(to("#titulo"), None);
        assert_eq!(to("file:///etc/passwd"), None);
    }
}
