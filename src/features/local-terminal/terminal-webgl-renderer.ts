/*---------------------------------------------------------------------------------------------
 *  Copyright (c) Microsoft Corporation. All rights reserved.
 *  Licensed under the MIT License. See License.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

// Renderer fallback and context-loss handling follow VS Code XtermTerminal at
// commit 48ac1875628144c02d79ff412e0323af9991dfc7.

import type { WebglAddon } from "@xterm/addon-webgl";
import type { IDisposable, Terminal } from "@xterm/xterm";

export type WebglAvailability = { unavailable: boolean };

type WebglAddonLike = Pick<WebglAddon, "activate" | "dispose" | "onContextLoss">;
type WebglHost = Pick<Terminal, "loadAddon">;
type WebglFactory = () => Promise<WebglAddonLike>;

const globalAvailability: WebglAvailability = { unavailable: false };

const defaultFactory: WebglFactory = async () => {
  const { WebglAddon } = await import("@xterm/addon-webgl");
  return new WebglAddon();
};

export class TerminalWebglRenderer {
  private generation = 0;
  private disposed = false;
  private loading = false;
  private addon: WebglAddonLike | null = null;
  private contextLossDisposable: IDisposable | null = null;

  constructor(
    private readonly terminal: WebglHost,
    private readonly onRendererChange: () => void,
    private readonly createAddon: WebglFactory = defaultFactory,
    private readonly availability: WebglAvailability = globalAvailability,
  ) {}

  load(): void {
    if (this.disposed || this.loading || this.addon || this.availability.unavailable) return;
    this.loading = true;
    const generation = ++this.generation;
    void this.createAddon().then(
      (addon) => {
        this.loading = false;
        if (this.disposed || generation !== this.generation) {
          addon.dispose();
          return;
        }
        try {
          this.terminal.loadAddon(addon);
          this.addon = addon;
          this.contextLossDisposable = addon.onContextLoss(() => {
            if (this.addon !== addon) return;
            this.disposeRenderer();
            this.onRendererChange();
          });
          this.onRendererChange();
        } catch {
          addon.dispose();
          this.availability.unavailable = true;
          this.disposeRenderer();
          this.onRendererChange();
        }
      },
      () => {
        this.loading = false;
        if (this.disposed || generation !== this.generation) return;
        this.availability.unavailable = true;
        this.onRendererChange();
      },
    );
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.loading = false;
    this.generation += 1;
    this.disposeRenderer();
  }

  private disposeRenderer(): void {
    this.contextLossDisposable?.dispose();
    this.contextLossDisposable = null;
    this.addon?.dispose();
    this.addon = null;
  }
}
