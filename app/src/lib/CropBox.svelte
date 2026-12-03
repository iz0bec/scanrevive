<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
  Questo file fa parte di ScanRevive.
-->
<script lang="ts">
  // Riquadro di ritaglio sopra un'immagine. Coordinate normalizzate (0..1),
  // indipendenti dalla scala di visualizzazione. Il rapporto `aspect`
  // (larghezza/altezza in pixel reali) è facoltativo.
  export interface Rect {
    x: number;
    y: number;
    w: number;
    h: number;
  }

  let {
    rect = $bindable(),
    aspect = null,
    imageWidth,
    imageHeight,
    showSize = true,
  }: { rect: Rect; aspect: number | null; imageWidth: number; imageHeight: number; showSize?: boolean } = $props();

  type Handle = "move" | "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
  const MIN = 0.02;

  let box: HTMLDivElement;
  let drag: { handle: Handle; px: number; py: number; start: Rect } | null = null;

  const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

  /** Rapporto espresso in coordinate normalizzate: w/h normalizzati. */
  const normAspect = $derived(aspect ? (aspect * imageHeight) / imageWidth : null);

  function down(e: PointerEvent, handle: Handle) {
    e.preventDefault();
    e.stopPropagation();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    drag = { handle, px: e.clientX, py: e.clientY, start: { ...rect } };
  }

  function move(e: PointerEvent) {
    if (!drag) return;
    const b = box.getBoundingClientRect();
    const dx = (e.clientX - drag.px) / b.width;
    const dy = (e.clientY - drag.py) / b.height;
    const s = drag.start;
    const h = drag.handle;

    if (h === "move") {
      rect = { ...s, x: clamp(s.x + dx, 0, 1 - s.w), y: clamp(s.y + dy, 0, 1 - s.h) };
      return;
    }
    // bordi opposti fissi
    let x0 = s.x, y0 = s.y, x1 = s.x + s.w, y1 = s.y + s.h;
    if (h.includes("w")) x0 = clamp(s.x + dx, 0, x1 - MIN);
    if (h.includes("e")) x1 = clamp(s.x + s.w + dx, x0 + MIN, 1);
    if (h.includes("n")) y0 = clamp(s.y + dy, 0, y1 - MIN);
    if (h.includes("s")) y1 = clamp(s.y + s.h + dy, y0 + MIN, 1);

    if (normAspect) {
      // Con rapporto fisso si usano solo gli angoli: l'altezza segue la larghezza.
      let w = x1 - x0;
      let hh = w / normAspect;
      const maxH = h.includes("n") ? y1 : 1 - y0;
      if (hh > maxH) {
        hh = maxH;
        w = hh * normAspect;
        if (h.includes("w")) x0 = x1 - w;
        else x1 = x0 + w;
      }
      if (h.includes("n")) y0 = y1 - hh;
      else y1 = y0 + hh;
    }
    rect = { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
  }

  function up() {
    drag = null;
  }

  const handles: Handle[] = $derived(normAspect ? ["nw", "ne", "sw", "se"] : ["nw", "n", "ne", "e", "se", "s", "sw", "w"]);
  /** Pixel risultanti, arrotondati come nel backend (crop_normalized). */
  const span = (o: number, len: number, n: number) => Math.max(1, Math.round(Math.min(1, o + len) * n) - Math.round(o * n));
  const pct = (v: number) => `${(v * 100).toFixed(3)}%`;
</script>

<div class="crop" bind:this={box} onpointermove={move} onpointerup={up} onpointercancel={up} role="presentation">
  <!-- oscuramento fuori dal riquadro -->
  <div class="shade" style="left:0;top:0;width:100%;height:{pct(rect.y)}"></div>
  <div class="shade" style="left:0;top:{pct(rect.y + rect.h)};width:100%;bottom:0"></div>
  <div class="shade" style="left:0;top:{pct(rect.y)};width:{pct(rect.x)};height:{pct(rect.h)}"></div>
  <div class="shade" style="left:{pct(rect.x + rect.w)};top:{pct(rect.y)};right:0;height:{pct(rect.h)}"></div>

  <div
    class="frame"
    style="left:{pct(rect.x)};top:{pct(rect.y)};width:{pct(rect.w)};height:{pct(rect.h)}"
    onpointerdown={(e) => down(e, "move")}
    role="presentation"
  >
    <div class="thirds"></div>
    {#each handles as h}
      <span class="handle {h}" onpointerdown={(e) => down(e, h)} role="presentation"></span>
    {/each}
    {#if showSize}<span class="size">{span(rect.x, rect.w, imageWidth)} × {span(rect.y, rect.h, imageHeight)}</span>{/if}
  </div>
</div>

<style>
  .crop {
    position: absolute;
    inset: 0;
    touch-action: none;
    cursor: crosshair;
  }
  .shade {
    position: absolute;
    background: rgb(0 0 0 / 0.55);
    pointer-events: none;
  }
  .frame {
    position: absolute;
    outline: 2px solid #fff;
    box-shadow: 0 0 0 1px rgb(0 0 0 / 0.4);
    cursor: move;
  }
  .thirds {
    position: absolute;
    inset: 0;
    pointer-events: none;
    background:
      linear-gradient(to right, transparent 33.2%, rgb(255 255 255 / 0.35) 33.3%, transparent 33.5%,
        transparent 66.5%, rgb(255 255 255 / 0.35) 66.6%, transparent 66.8%),
      linear-gradient(to bottom, transparent 33.2%, rgb(255 255 255 / 0.35) 33.3%, transparent 33.5%,
        transparent 66.5%, rgb(255 255 255 / 0.35) 66.6%, transparent 66.8%);
  }
  .handle {
    position: absolute;
    width: 14px;
    height: 14px;
    margin: -7px 0 0 -7px;
    border-radius: 3px;
    background: #fff;
    box-shadow: 0 1px 3px rgb(0 0 0 / 0.5);
  }
  .nw { left: 0; top: 0; cursor: nwse-resize; }
  .n { left: 50%; top: 0; cursor: ns-resize; }
  .ne { left: 100%; top: 0; cursor: nesw-resize; }
  .e { left: 100%; top: 50%; cursor: ew-resize; }
  .se { left: 100%; top: 100%; cursor: nwse-resize; }
  .s { left: 50%; top: 100%; cursor: ns-resize; }
  .sw { left: 0; top: 100%; cursor: nesw-resize; }
  .w { left: 0; top: 50%; cursor: ew-resize; }
  .size {
    position: absolute;
    left: 50%;
    bottom: 8px;
    transform: translateX(-50%);
    padding: 2px 7px;
    border-radius: 5px;
    font: 600 11px ui-monospace, SFMono-Regular, Menlo, monospace;
    color: #fff;
    background: rgb(0 0 0 / 0.6);
    pointer-events: none;
    white-space: nowrap;
  }
</style>
