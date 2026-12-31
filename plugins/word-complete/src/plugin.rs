//! Follows the open documents and answers `winc/completion`.

use crate::words;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use winc_plugin::{Call, Fault, Handler, Host, Reply};

/// `CompletionItemKind.Text` of LSP.
const KIND_TEXT: u32 = 1;

struct Doc {
    language: String,
    text: String,
}

/// The byte offset of a line and column that both start at 1.
fn offset(text: &str, place: &Value) -> Option<usize> {
    let line = place["line"].as_u64()? as usize;
    let start = match line.checked_sub(1)? {
        0 => 0,
        n => text.match_indices('\n').nth(n - 1)?.0 + 1,
    };
    let row = text[start..].split('\n').next()?;
    let column = (place["column"].as_u64()? as usize).checked_sub(1)?;
    let mut chars = row.char_indices().map(|(i, _)| i).chain([row.len()]);
    Some(start + chars.nth(column)?)
}

impl Doc {
    fn open(p: &Value) -> Self {
        let text = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        Self {
            language: text("language"),
            text: text("text"),
        }
    }

    fn change(&mut self, p: &Value) {
        if let Some(text) = p["text"].as_str() {
            self.text = text.to_owned();
        }
        for change in p["changes"].as_array().into_iter().flatten() {
            let start = offset(&self.text, &change["start"]);
            let end = offset(&self.text, &change["end"]);
            if let (Some(start), Some(end)) = (start, end)
                && start <= end
            {
                let text = change["text"].as_str().unwrap_or_default();
                self.text.replace_range(start..end, text);
            }
        }
    }

    /// The reply to `winc/completion`. Without `keep`, Winc keeps every server candidate.
    fn complete(&self, p: &Value) -> Option<Value> {
        let cursor = offset(&self.text, &p["position"])?;
        let dollar = self.language != "shell";
        let known: HashSet<&str> = (p["items"].as_array().into_iter().flatten())
            .flat_map(|item| ["label", "filterText", "insertText"].map(|key| item[key].as_str()))
            .flatten()
            .filter_map(|text| words::first_word(text, dollar))
            .collect();
        let found = words::find(&self.text, cursor, dollar, &known);
        // `~` sorts after the names and numbers language servers use, so their candidates lead.
        let items: Vec<Value> = (found.words.iter().enumerate())
            .map(|(i, word)| json!({"label":word,"kind":KIND_TEXT,"sortText":format!("~{i:03}")}))
            .collect();
        Some(json!({"items":items,"isIncomplete":found.more}))
    }
}

#[derive(Default)]
pub struct Plugin {
    docs: Mutex<HashMap<u64, Doc>>,
}

impl Handler for Plugin {
    fn notify(&self, _host: &Host, method: &str, p: Value) {
        let Some(id) = p["document"].as_u64() else {
            return;
        };
        let mut docs = self.docs.lock().unwrap_or_else(PoisonError::into_inner);
        match method {
            "winc/documentOpened" => drop(docs.insert(id, Doc::open(&p))),
            "winc/documentClosed" => drop(docs.remove(&id)),
            "winc/documentChanged" => {
                if let Some(doc) = docs.get_mut(&id) {
                    doc.change(&p);
                }
            }
            _ => {}
        }
    }

    fn request(&self, _host: &Host, call: &mut Call) -> Reply {
        if call.method != "winc/completion" {
            return Err(Fault::Method.into());
        }
        let p = &call.params;
        let docs = self.docs.lock().unwrap_or_else(PoisonError::into_inner);
        (p["document"].as_u64())
            .and_then(|id| docs.get(&id)?.complete(p))
            .ok_or_else(|| Fault::Invalid.into())
    }
}
