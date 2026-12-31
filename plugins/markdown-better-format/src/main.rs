mod blocks;
mod document;
mod page;

use winc_plugin::{Fault, Messages};

fn main() {
    let messages = Messages::new(
        &[
            ("en-US", include_str!("../locales/en-US.json")),
            ("pt-BR", include_str!("../locales/pt-BR.json")),
        ],
        |fault| match fault {
            Fault::Limit => "tooBig",
            Fault::Stale => "stale",
            _ => "failed",
        },
    );
    winc_plugin::serve(messages, page::Plugin::default());
}
