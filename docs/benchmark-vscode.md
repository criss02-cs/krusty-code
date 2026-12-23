# Krusty Code compared with VS Code

Measured on 17 December 2026 on a MacBook with an Apple M2 Pro (10 cores, 16 GB), macOS 27.3, plugged
in. Krusty Code in release mode (commit `9d6ca95`, before version 0.5), VS Code 1.151.0. Median
values; minimum and maximum in parentheses.

## Method

- **Same conditions for both.** VS Code with an empty profile (`--user-data-dir`), no extensions, no
  welcome page, telemetry or updates. Krusty with an empty `HOME`. Neither has a language server:
  rust-analyzer is not in the `PATH`.
- **Startup** (`launch.swift`): from the launch of the process, the window is captured with
  ScreenCaptureKit every 20–30 ms, in the same way for both.
  - *window*: the first time it is on screen;
  - *text*: the first capture in which 85% of the pixels of the final text are already drawn;
  - *stable*: from then on the picture does not change by more than 4% (for Krusty this probably
    includes the first blink of the cursor, so take it with caution).
- **CPU and memory** (`bench.py`): the sum over all the processes of the editor
  (`proc_pid_rusage`). Memory is the *footprint*, the same as the "Memory" column of Activity
  Monitor. Idle CPU is the average over 10 s with the file open, as a percentage of one core.
- **Typing** (`type.py`): 300 keys, one every 100 ms, at the top of the file. In Krusty they arrive as
  editing messages (`docs/bench/krusty-typing.patch`, to be applied with `git apply`): only the step
  from the physical key to the command is missing. In VS Code they arrive through the DevTools
  protocol (`cdp.mjs`) as real keys. Two texts: prose (invalid code) and the same prose inside a `//`
  comment. Automatic suggestions are off in VS Code, because Krusty has none without a server.
- Scenarios: *project* = this repository, opened with `crates/core/src/document.rs`; *100k* = a `.rs`
  file of 100,000 lines (3.6 MB); *50 MB* = a 48 MB log with 700,000 lines.
- Each round alternates the order of the two editors. The first launch of Krusty (2 s: Gatekeeper
  checking the new binary) is excluded. Some rounds failed because of a screen capture error and were
  discarded: 4–5 rounds per scenario remain, and 2 for typing.

## Startup

| | Krusty | VS Code |
|---|---|---|
| **Project**: window | 334 ms (294–376) | 445 ms (436–452) |
| text visible | **369 ms** (327–560) | **936 ms** (905–1289) |
| stable | 560 ms | 1248 ms |
| CPU spent at startup | 1.5 s | 12.9 s |
| memory | **148 MB** | **1.94 GB** (1.74–2.06) |
| processes | 1 | 14 |
| idle CPU | 0.9% | 3.0% |
| **100k lines**: text visible | 348 ms | 1021 ms |
| memory | 300 MB | 1.49 GB |
| **50 MB**: text visible | 376 ms | 1127 ms |
| CPU spent at startup | 0.35 s | 8.5 s |
| memory | 143 MB | 1.58 GB |

## Typing

CPU per key: all the work of all the processes, minus that at idle. It is the fairest measure between
the two.

| CPU per key | Krusty | VS Code |
|---|---|---|
| small file, comment | 24.5 ms | 37.7 ms |
| small file, prose | 22.3 ms | 40.5 ms |
| 100k lines, comment | 30.9 ms | 38.9 ms |
| 100k lines, prose | 31.0 ms | 40.4 ms |
| 50 MB | **5.6 ms** | **71.3 ms** |

The time before a key is on screen cannot be measured in the same way in both. These are the closest
figures:

- **Krusty**, from the message to the end of drawing, without the GPU or waiting for the display:
  small file 1.1 ms (95th percentile 5.4); 100k lines 6.4 ms (8.7); 50 MB 1.8 ms (2.3).
- **VS Code**, work of the main thread per key: small file 14.5 ms; 100k lines 14.1 ms; 50 MB 51.6 ms.
  From `keydown` to the next frame, waiting for the display included: 10–13 ms.

Memory while typing: Krusty 105–120 MB (small file), 530–580 MB (100k), 143 MB (50 MB); VS Code
940–980 MB, 1.03–1.06 GB, 1.28–1.38 GB.

## In short

- Krusty shows the text **2.5–3 times sooner**, with **5–13 times less memory** and a single process.
- At idle it uses a third of the CPU of VS Code.
- While typing it spends 20–45% less CPU per key, and 13 times less on the 50 MB file: on huge files
  it turns syntax highlighting off, VS Code does not.

## Problems found in Krusty (fixed)

- **24 ms of CPU per key on a file of 1,500 lines.** The parse on opening exceeds its budget of 3 ms
  and tree-sitter, without `Parser::reset`, **resumes** that interrupted parse at the next request, on
  the old text: every key exceeded the budget again and ended in a full parse on a thread. The real
  incremental parse costs 15–70 µs per key on that file. Fixed with `reset()` after an interrupted
  parse (test `a_parse_after_giving_up_starts_over`).
- **100k lines: 6.4 ms per frame.** It was not the highlighting but the outline in the sidebar:
  thousands of symbols, all built as buttons on every frame. Now only the visible rows are built.

After the two fixes (same method, 300 keys):

| | before | after |
|---|---|---|
| small file: CPU per key | 24.5 ms | 9.7 ms |
| small file: frame (median) | 1.1 ms | 1.3 ms |
| 100k lines: CPU per key | ~31 ms | ~20 ms |
| 100k lines: frame (median / 95th) | 6.4 / 8.7 ms | 1.0 / 5.4 ms |
| 100k lines: memory | 300 MB | 255 MB |

What remains per key is mostly the work expected after every edit: the git diff of the document
(~10 ms on 100,000 lines) and the symbols of the outline, both on a thread.

## Limits

- A single Mac. Windows and Linux were not measured.
- Krusty does not receive real keys: they cannot be simulated without the Accessibility permission.
  The conversion from key to command, which costs microseconds, is missing.
- The latency from the key to the screen (photons) was not measured for either.
- VS Code with extensions, or both with a language server, would give different figures: this compares
  the two "bare" editors.
- To repeat the measurements: `docs/bench/` (scripts and patch; `bench.py` takes the root of the
  repository from its own position, the test files and the patched build go where it looks for them).
  The terminal needs the Screen Recording permission.
