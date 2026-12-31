# Word Complete

Adds the words of the current file to Winc's completion list while you type, in every language and
in plain text. Words near the cursor and words used often come first. Names that a language server
already suggests are not repeated.

This is a first version for local use on macOS.

## What it suggests

- Words of 3 to 80 letters, digits, `_` or `$` that do not start with a digit.
- At most 500 words at a time, from up to 1 MiB of text on each side of the cursor.
- Only words of the same file. Winc does not send files over 16 MiB.

While a language server is working on its list, Winc waits for it before asking this plugin.

## Requirements

Winc `>=0.4.0`. The program `.winc-bin/winc-word-complete` is built from this folder and is not
published yet. It keeps the text of open files in memory only, writes nothing and makes no network
requests. It asks for access to all files so that it also works on a file outside a project folder.

## Install a local build

1. Run `sh plugins/word-complete/build-local.sh` from the repository root.
2. In Winc, open **Settings > Plugins** and install the folder that the script prints.
3. Enable the plugin and approve its program.
