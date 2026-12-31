mod plugin;
mod words;

use winc_plugin::Messages;

fn main() {
    let messages = Messages::new(
        &[
            ("en-US", include_str!("../locales/en-US.json")),
            ("pt-BR", include_str!("../locales/pt-BR.json")),
        ],
        |_| "failed",
    );
    winc_plugin::serve(messages, plugin::Plugin::default());
}
