# Markdown Better Format

Opens Markdown files in Winc as a compact formatted document. Click a block to edit its source,
press Escape or click elsewhere to see it formatted again, and save as usual.

This is a prototype for local use on macOS. See [IDEA_SCOPE.md](IDEA_SCOPE.md) for the planned
features.

## Requirements

Winc `>=0.4.0`. The program `.winc-bin/winc-markdown-better-format` is built from this folder and
is not published yet. It makes no network requests. It asks for access to all files so that it also
works on a file outside a project folder.

## Install a local build

1. Run `sh plugins/markdown-better-format/build-local.sh` from the repository root.
2. In Winc, open **Settings > Plugins** and install the folder that the script prints.
3. Enable the plugin and approve its program.

**Open With** in the file tree returns a file to the built-in text editor.
