# Roadmap

Where Krusty Code is heading. Known limitations are listed in more detail at the end of
[CLAUDE.md](CLAUDE.md) (in Italian).

## To do

- Automatic updates on macOS (today it only tells you that there is a new version)
- Code signing (Windows and macOS)
- Choosing the Node version (nvm) used by language servers
- TypeScript debugging

## Done

1. Switching branches
2. Markdown editor and preview
3. Fixed conflicts with the Ctrl/Cmd+K shortcut
4. Automatic detection of the open file's language
5. Starting the language server when a project is opened, with project type detection (automatic)
6. C# projects
7. Settings interface, so the file does not have to be edited by hand (languages and shortcuts are
   still file-only)
8. Welcome page on startup, which can be closed to leave the editor empty instead of forcing an
   `untitled` file
9. Performance comparison with VS Code
10. Fixes for graphical bugs
11. The terminal opens in the currently open folder
12. Settings can be opened with a shortcut
13. Tab listing errors and warnings
14. Shortcut to close all tabs
15. Support for encodings other than UTF-8
16. Recent folders when right-clicking the app icon in the macOS Dock or the Windows taskbar, as in
    VS Code (still to be tested on macOS)
17. Installer, with files and folders opened by `krustycode <name>` and an "Open with Krusty Code"
    entry in the right-click menu on Windows and macOS
18. Commit, push and pull from the git view
19. Deleting a file with Delete, and restoring it with Ctrl+Z
20. Opening the preview of `.md` files directly from the file tree's context menu
21. Choice between text editor and preview at the top right of `.md` files, as in VS Code
22. Reverting git changes, and a context menu on each changed file with the same options as VS Code:
    - Open Changes
    - Open File
    - Open File (HEAD)
    - Discard Changes
    - Stage Changes
    - Add to .gitignore
    - Reveal in File Explorer/Finder
    - Reveal in Explorer View
