# Third-party notices

## VSCode Icons

File and folder artwork displayed by the terminal file tree and file manager comes from
[vscode-icons](https://github.com/vscode-icons/vscode-icons), accessed through the
`@iconify/icons-vscode-icons` package for offline rendering.

- Upstream project: Copyright the vscode-icons contributors.
- Source code license: MIT.
- Icon artwork license: CC BY-SA 4.0; branded artwork remains subject to its respective
  copyright and trademark terms.
- Local use: Icons are selected by filename or extension and scaled without changing their
  source artwork.

See the upstream [license section](https://github.com/vscode-icons/vscode-icons#license) and
[Creative Commons Attribution-ShareAlike 4.0](https://creativecommons.org/licenses/by-sa/4.0/).

## Visual Studio Code terminal lifecycle

The terminal resize scheduling and the surrounding xterm write/WebGL lifecycle are adapted from
Microsoft Visual Studio Code at commit
[`48ac1875628144c02d79ff412e0323af9991dfc7`](https://github.com/microsoft/vscode/tree/48ac1875628144c02d79ff412e0323af9991dfc7).
The adapted source files retain Microsoft's copyright and MIT header.

- Upstream project: Copyright (c) Microsoft Corporation.
- License: MIT.
- Referenced implementations:
  [TerminalInstance](https://github.com/microsoft/vscode/blob/48ac1875628144c02d79ff412e0323af9991dfc7/src/vs/workbench/contrib/terminal/browser/terminalInstance.ts),
  [XtermTerminal](https://github.com/microsoft/vscode/blob/48ac1875628144c02d79ff412e0323af9991dfc7/src/vs/workbench/contrib/terminal/browser/xterm/xtermTerminal.ts), and
  [TerminalResizeDebouncer](https://github.com/microsoft/vscode/blob/48ac1875628144c02d79ff412e0323af9991dfc7/src/vs/workbench/contrib/terminal/browser/terminalResizeDebouncer.ts).

## xterm.js

Interactive terminal emulation and rendering use the MIT-licensed xterm.js packages
`@xterm/xterm`, `@xterm/addon-webgl`, and `@xterm/headless` from the
[xterm.js project](https://github.com/xtermjs/xterm.js). Package versions are pinned in
`package.json` and `pnpm-lock.yaml`.

The pinned `@xterm/xterm 6.1.0-beta.303` package includes the upstream xterm.js fix from
[pull request #6118](https://github.com/xtermjs/xterm.js/pull/6118), commit
[`87790812dbd86beacfa2446e060a56dbcf14c98a`](https://github.com/xtermjs/xterm.js/commit/87790812dbd86beacfa2446e060a56dbcf14c98a).
That patch restores wheel-to-arrow forwarding for small pixel deltas in an alternate buffer;
the application does not implement its own terminal wheel-to-input conversion.
