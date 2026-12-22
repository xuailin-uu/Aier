# Third-party notices

## Windows installer

The NSIS template in `src-tauri/windows/installer.nsi` is derived from the
[Tauri CLI 2.11.4 installer template](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.11.4/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
under the MIT license. It retains the Tauri packaging and WebView2 logic. The
local changes require in-place upgrades, preserve application data during
uninstall, and abort installation when the application is still open. The
license is bundled in `licenses/tauri-installer-LICENSE.txt`.

## Kibo UI Tree

The project file browser adapts [Kibo UI Tree](https://www.kibo-ui.com/components/tree) by Hayden Bleasel. The [registry source](https://www.kibo-ui.com/r/tree.json) was adapted for controlled expansion, single-row interaction, virtualization and local theme tokens.

## VSCode Icons

File artwork in the terminal and file manager, and folder artwork in the file manager, come from
[vscode-icons](https://github.com/vscode-icons/vscode-icons), accessed through the
`@iconify/icons-vscode-icons` package for offline rendering.

- Upstream project: Copyright the vscode-icons contributors.
- Source code license: MIT.
- Icon artwork license: CC BY-SA 4.0; branded artwork remains subject to its respective
  copyright and trademark terms.
- Local use: Database connections also use the original MySQL, PostgreSQL, SQLite and MongoDB SVG artwork. Icons are selected by filename or extension and scaled without changing their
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

## Devicon Redis icon

The database connection tree uses the original Redis SVG from
[Devicon](https://github.com/devicons/devicon/blob/master/icons/redis/redis-original.svg).
Brand names and logos remain the property of their respective owners.

## Bencho Context meter

The colourful context usage popup adapts the React component and styles by
Lorenzo Cabra. [Context meter](https://bencho.dev/blocks/context-meter) · [Bencho licence](https://bencho.dev/licence)

## MIT licence for the Devicon Redis icon and Bencho Context meter

The MIT License (MIT)

Copyright (c) 2015 konpa

Copyright (c) 2026 Lorenzo Cabra (Context meter)

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## HTTP capture transport and certificates

The API capture backend uses [hyper](https://github.com/hyperium/hyper),
`hyper-util` and `http-body-util` (MIT) for HTTP transport, the existing
reqwest/rustls stack with `tokio-rustls` (MIT OR Apache-2.0), and
[rcgen](https://github.com/rustls/rcgen) (MIT OR Apache-2.0) for local debug
certificate generation. Versions and transitive dependencies are recorded in
`src-tauri/Cargo.lock`. The inspector reuses the project's Radix, shadcn Table,
CodeMirror and Ant Design Tree components. The collection HTTP response tree uses
[@uiw/react-json-view](https://uiwjs.github.io/react-json-view/) (MIT).


## TypeScript Deep Agents desktop runtime

Agent mode distributes the Windows x64 executable from Node.js 24.18.0 and a JavaScript bundle built with Deep Agents 1.17.0, LangChain.js, LangGraph.js, and their runtime dependencies. The distribution includes the Node and dependency license texts in `tools-desktop-agent-ts/THIRD-PARTY-LICENSES.txt` and linked source notices in `runtime.mjs.LEGAL.txt`. The package versions and integrity hashes are recorded in the root pnpm lockfile. [Node.js license](https://github.com/nodejs/node/blob/v24.18.0/LICENSE) · [Deep Agents release](https://github.com/langchain-ai/deepagentsjs/releases/tag/deepagents%401.17.0)

## Schedule workspace

### @dayflow/blossom-color-picker

```text
MIT License

Copyright (c) 2026 Jayce Li

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### rrule

```text
rrule.js: Library for working with recurrence rules for calendar dates.
=======================================================================

Copyright 2010, Jakub Roztocil <jakub@roztocil.name> and Lars Schöning

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    1. Redistributions of source code must retain the above copyright notice,
       this list of conditions and the following disclaimer.

    2. Redistributions in binary form must reproduce the above copyright
       notice, this list of conditions and the following disclaimer in the
       documentation and/or other materials provided with the distribution.

    3. Neither the name of The author nor the names of its contributors may
       be used to endorse or promote products derived from this software
       without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE AUTHOR AND CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.



./rrule.js and ./test/tests.js is based on python-dateutil. LICENCE:

python-dateutil - Extensions to the standard Python datetime module.
====================================================================

Copyright (c) 2003-2011 - Gustavo Niemeyer <gustavo@niemeyer.net>
Copyright (c) 2012 - Tomi Pieviläinen <tomi.pievilainen@iki.fi>

All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    * Redistributions of source code must retain the above copyright notice,
      this list of conditions and the following disclaimer.
    * Redistributions in binary form must reproduce the above copyright notice,
      this list of conditions and the following disclaimer in the documentation
      and/or other materials provided with the distribution.
    * Neither the name of the copyright holder nor the names of its
      contributors may be used to endorse or promote products derived from
      this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```


## theSVG · AI 回复代码语言图标

`src/components/ai-elements/language-icons/` 使用 [theSVG](https://thesvg.org/docs/api) 的默认 SVG 图标，来源为 `https://thesvg.org/icons/{文件名去掉扩展名}/default.svg`。品牌图形与商标归各自权利人所有，仅用于识别代码语言和工具。
