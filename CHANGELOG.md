# Changelog

What changes for those who use Krusty Code. The section of a version is also the text of its
release, and what the editor shows when it finds an update.

## 0.5.1

- **Windows**: the editor also starts where the Visual C++ runtime is not installed; it asked for a
  missing `VCRUNTIME140.dll`.
- Of a line cut by the edge of the editor, the marks (git changes, errors, the line of the debugger)
  no longer come out of it.

## 0.5.0

- **The interface is now in English too**, besides Italian. The installer asks for the language;
  `Language` in the settings changes it at once. By default it is that of the system. The "Chiaro"
  theme is now called "Light" in English; the old name still works.
- **Icons for the files** in the tree and in the tabs, as in VS Code.
- **Search in the settings**: a field at the top of the window shows only those that match.

## 0.4.1

- **Two new themes, "VS Code" and "Visual Studio 2026"**, with the colors of those editors: brackets
  colored by level, and in red those without a partner. Choose them with Ctrl+K Ctrl+T.
- **C#**: types, methods and namespaces have their colors even without a language server; with one,
  constants, fields and enum members too.
- **Rust**: numbers no longer have the color of constants, nor do variables while rust-analyzer is
  loading the project.
- The heights of the commit list and of the outline can be changed by dragging; a double click
  restores them.
- Fixed: long diagnostic messages at the end of a line no longer cover the lines nearby; those that
  are cut end with "…".

## 0.4.0

The first public version.

- **Automatic updates.** The editor checks once a day, downloads the new version in the background
  and installs it the next time it starts. On macOS, and with the zip on Windows, it tells you and
  opens the download page. Updates are signed, and can be turned off in the settings.
- **"Segnala un problema…"** in the main menu, and after a crash, opens the form to report a problem.
- **Code folding**, with arrows in the gutter.
- The other occurrences of the symbol under the cursor are highlighted.
- Searches can span several lines.
- `</` completes the closing tag in HTML.
- Line endings and encoding from `.editorconfig`.
- **Git**: merge conflicts resolved in the editor, merges and rebases to continue or abort, automatic
  fetch, branches to rename and delete, and the contents of a stash before restoring it.

## Earlier versions

Before 0.4.0 there was no changelog: see the history of the repository.
