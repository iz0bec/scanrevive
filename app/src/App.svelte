<!--
  SPDX-License-Identifier: GPL-3.0-or-later
  Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
  Questo file fa parte di ScanRevive.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import {
    Camera, Check, Copy, FileDown, FlipHorizontal2, LoaderCircle, RotateCcw, RotateCw,
    ArrowLeftRight, Crop, ImageDown, ScanLine, Sparkles, Trash, Type, Undo2, Video,
  } from "@lucide/svelte";
  import * as api from "./lib/api";
  import CropBox, { type Rect } from "./lib/CropBox.svelte";
  import type {
    ColorMode, DeviceInfo, DeviceKind, FilmType, ImageFormat, PageMeta, PreviewFrame, Processing,
  } from "./lib/api";

  // ── stato ────────────────────────────────────────────────
  let devices = $state<DeviceInfo[]>([]);
  let deviceId = $state<string>("");
  let frame = $state<PreviewFrame | null>(null);
  let lumaHistory: number[] = [];
  let stable = $state(false);

  let pages = $state<PageMeta[]>([]);
  let selectedId = $state<number | null>(null); // null = vista live
  let selectedImage = $state<string | null>(null);
  let texts = $state<Record<number, string>>({});
  let ocrBusy = $state<Set<number>>(new Set());

  let colorMode = $state<ColorMode>("Color");
  let languages = $state<string[]>(["ita", "eng"]);
  let availableLangs = $state<string[]>([]);
  let autoOcr = $state(true);
  let imageFormat = $state<ImageFormat>((localStorage.getItem("imageFormat") as ImageFormat) ?? "tiff");
  $effect(() => localStorage.setItem("imageFormat", imageFormat));
  let shutter = $state(false);
  let previewError = $state(""); // lampo visivo allo scatto

  let busy = $state<"" | "capture" | "export" | "enhance">("");
  let message = $state<{ kind: "info" | "ok" | "error"; text: string } | null>(null);
  let panelTab = $state<"settings" | "text">("settings");

  const selected = $derived(pages.find((p) => p.id === selectedId) ?? null);
  const device = $derived(devices.find((d) => d.id === deviceId) ?? null);
  const liveView = $derived(selectedId === null);

  // ── elaborazione: un insieme di impostazioni per tipo di dispositivo ──
  const DEFAULTS: Record<DeviceKind, Processing> = {
    film: { film: "ColorNegative", orientation: { rotate: 90, mirror: false }, autoCrop: true, targetDpi: null, crop: null, enhance: api.ENHANCE_OFF },
    camera: { film: "None", orientation: { rotate: 0, mirror: false }, autoCrop: false, targetDpi: 300, crop: null, enhance: api.ENHANCE_OFF },
    mock: { film: "None", orientation: { rotate: 0, mirror: false }, autoCrop: false, targetDpi: null, crop: null, enhance: api.ENHANCE_OFF },
  };
  function loadProcessing(): Record<DeviceKind, Processing> {
    try {
      return { ...DEFAULTS, ...JSON.parse(localStorage.getItem("processing") ?? "{}") };
    } catch {
      return { ...DEFAULTS };
    }
  }
  let procByKind = $state<Record<DeviceKind, Processing>>(loadProcessing());
  const kind = $derived<DeviceKind>(device?.kind ?? "camera");
  const proc = $derived(procByKind[kind]);

  // Ogni modifica va subito al backend (vale anche per l'anteprima live) e viene ricordata.
  $effect(() => {
    api.setProcessing($state.snapshot(proc) as Processing);
    // La pellicola serve anche alle scansioni chieste dalle app di sistema.
    api.setFilmProcessing($state.snapshot(procByKind.film) as Processing);
    localStorage.setItem("processing", JSON.stringify($state.snapshot(procByKind)));
  });

  function setProc(patch: Partial<Processing>) {
    procByKind[kind] = { ...proc, ...patch };
  }
  // ── miglioramenti ──
  const enh = $derived<api.Enhance>({ ...api.ENHANCE_OFF, ...(proc.enhance ?? {}) });
  function setEnh(patch: Partial<api.Enhance>) {
    setProc({ enhance: { ...enh, ...patch } });
  }
  /** Accende con i valori automatici, se non ci sono già regolazioni. */
  async function toggleEnhance(on: boolean) {
    const untouched = !enh.autoColor && !enh.autoLevels && !enh.denoise && !enh.sharpen && !enh.dust
      && !enh.exposure && !enh.contrast && !enh.saturation;
    if (on && untouched) setProc({ enhance: await api.autoEnhance(proc.film) });
    else setEnh({ enabled: on });
  }
  async function resetEnhance() {
    setProc({ enhance: await api.autoEnhance(proc.film) });
  }
  const SLIDERS: { key: "exposure" | "contrast" | "saturation" | "denoise" | "sharpen" | "dust"; label: string; min: number }[] = [
    { key: "exposure", label: "Esposizione", min: -1 },
    { key: "contrast", label: "Contrasto", min: -1 },
    { key: "saturation", label: "Saturazione", min: -1 },
    { key: "denoise", label: "Rumore e grana", min: 0 },
    { key: "sharpen", label: "Nitidezza", min: 0 },
    { key: "dust", label: "Polvere e graffi", min: 0 },
  ];
  const fmt = (v: number, min: number) => (min < 0 && v > 0 ? "+" : "") + Math.round(v * 100);
  async function enhanceSelected() {
    if (!selected || busy) return;
    busy = "enhance";
    try {
      applyEdit(await api.enhancePage(selected.id, $state.snapshot(enh), proc.film));
    } finally {
      busy = "";
    }
  }

  function rotateView(delta: 90 | -90) {
    const r = (((proc.orientation.rotate + delta) % 360) + 360) % 360;
    setProc({ orientation: { ...proc.orientation, rotate: r as 0 | 90 | 180 | 270 } });
  }

  const FILM_TYPES: { value: FilmType; label: string }[] = [
    { value: "Positive", label: "Diapositiva" },
    { value: "ColorNegative", label: "Negativo" },
    { value: "BwNegative", label: "Neg. B/N" },
  ];

  /** dpi proposti: sotto la risoluzione nativa, se è nota. */
  const dpiOptions = $derived.by(() => {
    const base = kind === "film" ? [2400, 1800, 1200, 900, 600, 300] : [600, 400, 300, 200, 150, 100];
    const max = device?.maxDpi;
    return base.filter((d) => !max || d < max);
  });

  // ── avvio ────────────────────────────────────────────────
  onMount(() => {
    (async () => {
      try {
        devices = await api.listDevices();
        pages = await api.listPages();
        // Preferisce la document camera, poi la prima fotocamera.
        const preferred =
          devices.find((d) => d.kind === "film") ??
          devices.find((d) => /doc|visuali[sz]er/i.test(d.name));
        deviceId = (preferred ?? devices[0])?.id ?? "";
      } catch (e) {
        flash("error", `Impossibile elencare i dispositivi: ${e}`);
      }
      api.ocrLanguages().then((l) => (availableLangs = l)).catch(() => {});
    })();
    window.addEventListener("keydown", onKey);
    // Scansioni chieste da altre app (Acquisizione Immagine, Anteprima…).
    const unlisten = api.onSystemScan((e) => {
      if (e.phase === "start") {
        flash("info", "Scansione richiesta da un'altra app…");
        return;
      }
      if (e.error) flash("error", `Scansione per un'altra app fallita: ${e.error}`);
      else flash("ok", "Immagine inviata all'altra app");
      if (e.restartPreview && liveView && deviceId) startLive(deviceId);
    });
    return () => {
      unlisten.then((f) => f());
      window.removeEventListener("keydown", onKey);
      api.stopPreview();
    };
  });

  // Anteprima live attiva nella vista live. Durante lo scatto la gestisce il
  // backend: la mantiene per lo scatto istantaneo (pellicola), altrimenti la
  // ferma e qui la si riavvia al termine.
  const previewWanted = $derived(!!deviceId && liveView);
  $effect(() => {
    if (previewWanted) startLive(deviceId);
  });

  let liveToken = 0; // scarta i fotogrammi di un'anteprima precedente

  async function startLive(id: string) {
    const token = ++liveToken;
    lumaHistory = [];
    stable = false;
    frame = null; // niente fotogramma del dispositivo precedente
    previewError = "";
    try {
      await api.startPreview(id, (f) => {
        if (token !== liveToken) return;
        if (f.error) {
          frame = null;
          previewError = f.error;
          return;
        }
        frame = f;
        lumaHistory = [...lumaHistory.slice(-5), f.luma];
        stable =
          lumaHistory.length >= 4 &&
          Math.max(...lumaHistory) - Math.min(...lumaHistory) < Math.max(3, f.luma * 0.06) &&
          f.luma > 15;
      });
    } catch (e) {
      flash("error", `Anteprima non disponibile: ${e}`);
    }
  }

  // ── azioni ───────────────────────────────────────────────
  function flash(kind: "info" | "ok" | "error", text: string) {
    message = { kind, text };
    if (kind !== "error") setTimeout(() => message?.text === text && (message = null), 4000);
  }

  async function scan() {
    if (!deviceId || busy) return;
    busy = "capture";
    flash("info", "Acquisizione in corso…");
    let restart = true;
    try {
      const page = await api.capture(deviceId, colorMode);
      restart = !page.instant;
      shutter = true;
      setTimeout(() => (shutter = false), 180);
      pages = [...pages, page];
      const what = kind === "film" ? "Foto" : "Pagina";
      flash("ok", `${what} ${pages.length} acquisita · ${page.width}×${page.height} px · ${page.dpi} dpi`);
      if (autoOcr && kind !== "film") runOcr(page.id);
    } catch (e) {
      flash("error", `Acquisizione fallita: ${e}`);
    } finally {
      busy = "";
      if (restart && liveView && deviceId) startLive(deviceId);
    }
  }

  async function select(id: number | null) {
    crop = null;
    selectedId = id;
    selectedImage = null;
    if (id !== null) {
      api.stopPreview();
      const img = await api.pageImage(id);
      if (selectedId === id) selectedImage = img;
      if (texts[id] !== undefined) panelTab = "text";
    }
  }

  async function runOcr(id: number) {
    ocrBusy = new Set(ocrBusy).add(id);
    try {
      texts[id] = await api.ocrPage(id, languages);
      pages = pages.map((p) => (p.id === id ? { ...p, hasText: true } : p));
    } catch (e) {
      flash("error", `OCR fallito: ${e}`);
    } finally {
      const s = new Set(ocrBusy);
      s.delete(id);
      ocrBusy = s;
    }
  }

  async function applyEdit(updated: PageMeta) {
    pages = pages.map((p) => (p.id === updated.id ? updated : p));
    delete texts[updated.id];
    selectedImage = await api.pageImage(updated.id);
  }

  async function rotate(clockwise: boolean) {
    if (!selected) return;
    cancelCrop();
    applyEdit(await api.rotatePage(selected.id, clockwise));
  }

  async function undo() {
    if (!selected?.canUndo) return;
    cancelCrop();
    applyEdit(await api.undoPage(selected.id));
  }

  // ── ritaglio manuale ─────────────────────────────────────
  let crop = $state<Rect | null>(null);
  let cropAspect = $state<number | null>(null); // larghezza/altezza; null = libero
  const ASPECTS: { label: string; value: number | null }[] = [
    { label: "Libero", value: null },
    { label: "3:2", value: 3 / 2 },
    { label: "4:3", value: 4 / 3 },
    { label: "1:1", value: 1 },
    { label: "A4", value: 210 / 297 },
  ];

  function startCrop() {
    if (!selected) return;
    cropAspect = null;
    crop = { x: 0.05, y: 0.05, w: 0.9, h: 0.9 };
  }

  function cancelCrop() {
    crop = null;
  }

  /** Imposta il rapporto e adatta il riquadro attuale, centrato. */
  function setAspect(a: number | null) {
    cropAspect = a;
    if (!a || !crop || !selected) return;
    const na = (a * selected.height) / selected.width; // rapporto in coordinate normalizzate
    let { x, y, w, h } = crop;
    const cx = x + w / 2, cy = y + h / 2;
    if (w / h > na) w = h * na;
    else h = w / na;
    crop = { x: Math.max(0, cx - w / 2), y: Math.max(0, cy - h / 2), w, h };
  }

  /** Scambia orizzontale/verticale (3:2 ↔ 2:3). */
  function flipAspect() {
    if (cropAspect) setAspect(1 / cropAspect);
  }

  async function applyCrop() {
    if (!selected || !crop) return;
    const r = $state.snapshot(crop);
    crop = null;
    applyEdit(await api.cropPage(selected.id, r));
  }

  async function remove() {
    if (!selected) return;
    const idx = pages.findIndex((p) => p.id === selected.id);
    await api.deletePage(selected.id);
    pages = pages.filter((p) => p.id !== selected.id);
    select(pages[Math.min(idx, pages.length - 1)]?.id ?? null);
  }

  async function saveImages() {
    if (!pages.length || busy) return;
    const dir = await open({ directory: true, title: "Cartella in cui salvare le foto" });
    if (!dir || Array.isArray(dir)) return;
    const stamp = api.localStamp();
    const base = `${kind === "film" ? "Pellicola" : "Scansione"}_${stamp}`;
    busy = "export";
    flash("info", `Salvataggio di ${pages.length} foto in ${imageFormat.toUpperCase()}…`);
    try {
      const files = await api.exportImages(dir, imageFormat, base);
      flash("ok", `${files.length} ${files.length === 1 ? "file salvato" : "file salvati"} in ${dir}`);
    } catch (e) {
      flash("error", `Salvataggio fallito: ${e}`);
    } finally {
      busy = "";
    }
  }

  const FORMATS: { value: ImageFormat; label: string; note: string }[] = [
    { value: "tiff", label: "TIFF", note: "Senza perdita di qualità: ideale per l'archivio e il fotoritocco." },
    { value: "jpeg", label: "JPEG", note: "File compatti, qualità 95: ideale da condividere." },
    { value: "png", label: "PNG", note: "Senza perdita, file più leggeri del TIFF." },
  ];

  async function exportPdf() {
    if (!pages.length || busy) return;
    const stamp = api.localStamp();
    const path = await save({
      defaultPath: `Scansione_${stamp}.pdf`,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return;
    busy = "export";
    flash("info", `Creazione PDF ricercabile (${pages.length} pagine)…`);
    try {
      const out = await api.exportPdf(path, languages);
      flash("ok", `PDF salvato: ${out}`);
    } catch (e) {
      flash("error", `Esportazione fallita: ${e}`);
    } finally {
      busy = "";
    }
  }

  function toggleLang(l: string) {
    languages = languages.includes(l) ? languages.filter((x) => x !== l) : [...languages, l];
  }

  function onKey(e: KeyboardEvent) {
    if ((e.target as HTMLElement)?.tagName === "SELECT") return;
    if (crop) {
      if (e.key === "Enter") applyCrop();
      else if (e.key === "Escape") cancelCrop();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key === "z") {
      e.preventDefault();
      undo();
    } else if ((e.key === "r" || e.key === "R") && selected && !liveView) {
      startCrop();
    } else if (e.code === "Space") {
      e.preventDefault();
      scan();
    } else if (e.key === "Escape") {
      select(null);
    } else if ((e.key === "Backspace" || e.key === "Delete") && selected) {
      remove();
    }
  }

  // ── riordino a trascinamento ─────────────────────────────
  let dragId: number | null = null;
  function onDrop(targetId: number) {
    if (dragId === null || dragId === targetId) return;
    const from = pages.findIndex((p) => p.id === dragId);
    const to = pages.findIndex((p) => p.id === targetId);
    const next = [...pages];
    next.splice(to, 0, next.splice(from, 1)[0]);
    pages = next;
    api.reorderPages(pages.map((p) => p.id));
    dragId = null;
  }

  const commonLangs = ["ita", "eng", "fra", "deu", "spa"];
</script>

<div class="shell">
  <!-- barra superiore ─────────────────────────────────── -->
  <header data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <ScanLine size={16} strokeWidth={2.4} /> ScanRevive
    </div>
    <div class="device">
      <Camera size={15} />
      <select bind:value={deviceId} disabled={!!busy}>
        {#each devices as d (d.id)}
          <option value={d.id}>{d.name}</option>
        {/each}
        {#if !devices.length}<option value="">Nessun dispositivo</option>{/if}
      </select>
      <span class="pill" class:ok={frame && stable} class:warn={frame && !stable}>
        <span class="dot"></span>
        {#if busy === "capture"}Acquisizione…{:else if !frame}Connessione…{:else if stable}Pronto{:else}Regolazione…{/if}
      </span>
    </div>
    <div class="spacer" data-tauri-drag-region></div>
  </header>

  <!-- miniature ─────────────────────────────────────────── -->
  <aside class="pages">
    <button class="live-tile" class:active={liveView} onclick={() => select(null)}>
      <Video size={16} /> Live
    </button>
    <div class="section-title">{kind === "film" ? "Foto" : "Pagine"} <span>{pages.length}</span></div>
    <div class="thumbs">
      {#each pages as p, i (p.id)}
        <button
          class="thumb"
          class:active={p.id === selectedId}
          draggable="true"
          ondragstart={() => (dragId = p.id)}
          ondragover={(e) => e.preventDefault()}
          ondrop={() => onDrop(p.id)}
          onclick={() => select(p.id)}
        >
          <img src={api.jpeg(p.thumb)} alt="Pagina {i + 1}" />
          <span class="num">{i + 1}</span>
          {#if ocrBusy.has(p.id)}
            <span class="badge"><LoaderCircle size={12} class="spin" /></span>
          {:else if p.hasText}
            <span class="badge done"><Type size={11} /></span>
          {/if}
        </button>
      {:else}
        <p class="empty">{kind === "film" ? "Le foto acquisite" : "Le pagine acquisite"} compariranno qui.<br />Premi <b>Scansiona</b> o la barra spaziatrice.</p>
      {/each}
    </div>
  </aside>

  <!-- area centrale ─────────────────────────────────────── -->
  <main class="stage">
    {#if liveView}
      {#if frame}
        <div class="edit-bar">
          {#if proc.crop}
            <span class="bar-note"><Crop size={14} /> Ritaglio applicato a ogni scatto</span>
            <button class="btn ghost" onclick={() => setProc({ crop: null })}>Rimuovi</button>
          {:else}
            <button class="btn ghost" title="Imposta un ritaglio da applicare a tutti gli scatti" onclick={() => setProc({ crop: { x: 0.05, y: 0.05, w: 0.9, h: 0.9 } })}>
              <Crop size={16} /> Ritaglio fisso
            </button>
          {/if}
        </div>
        <div class="live with-bar">
          <img src={api.jpeg(frame.data)} alt="Anteprima live" />
          {#if proc.crop}
            <CropBox
              bind:rect={() => proc.crop!, (v) => setProc({ crop: v })}
              aspect={null}
              imageWidth={frame.width}
              imageHeight={frame.height}
              showSize={false}
            />
          {/if}
          <div class="shutter" class:on={shutter}></div>
          <span class="live-badge"><span class="rec"></span> LIVE · {frame.width}×{frame.height}</span>
        </div>
      {:else if previewError}
        <div class="placeholder error">
          <p><b>Anteprima non disponibile</b></p>
          <p class="note">{previewError}</p>
          <button class="btn" onclick={() => startLive(deviceId)}>Riprova</button>
        </div>
      {:else}
        <div class="placeholder">
          <LoaderCircle size={28} class="spin" />
          <p>Avvio di {device?.name ?? "dispositivo"}…</p>
        </div>
      {/if}
    {:else if selectedImage}
      {#if selected && !crop}
        <div class="edit-bar">
          <button class="btn icon ghost" title="Ruota a sinistra" onclick={() => rotate(false)}><RotateCcw size={16} /></button>
          <button class="btn icon ghost" title="Ruota a destra" onclick={() => rotate(true)}><RotateCw size={16} /></button>
          <span class="sep"></span>
          <button class="btn ghost" title="Ritaglia (R)" onclick={startCrop}><Crop size={16} /> Ritaglia</button>
          <span class="sep"></span>
          <button class="btn icon ghost" title="Annulla modifica (⌘Z)" disabled={!selected.canUndo} onclick={undo}><Undo2 size={16} /></button>
          <button class="btn icon ghost danger" title="Elimina (⌫)" onclick={remove}><Trash size={16} /></button>
          <span class="sep"></span>
          <button class="btn ghost" title="Torna all'anteprima (Esc)" onclick={() => select(null)}><Video size={16} /> Live</button>
        </div>
      {/if}
      <div class="page-wrap">
        <img class="page-view" src={api.jpeg(selectedImage)} alt="Pagina selezionata" />
        {#if crop && selected}
          <CropBox bind:rect={crop} aspect={cropAspect} imageWidth={selected.width} imageHeight={selected.height} />
        {/if}
      </div>
      {#if crop}
        <div class="crop-bar">
          {#each ASPECTS as a}
            <button class="chip" class:on={cropAspect === a.value || (a.value && cropAspect && Math.abs(cropAspect - 1 / a.value) < 1e-6)} onclick={() => setAspect(a.value)}>{a.label}</button>
          {/each}
          <button class="btn icon ghost" title="Orizzontale / verticale" disabled={!cropAspect || cropAspect === 1} onclick={flipAspect}><ArrowLeftRight size={14} /></button>
          <span class="sep"></span>
          <button class="btn" onclick={cancelCrop}>Annulla <kbd class="dark">Esc</kbd></button>
          <button class="btn primary" onclick={applyCrop}><Crop size={14} /> Ritaglia <kbd>↵</kbd></button>
        </div>
      {/if}
    {:else}
      <div class="placeholder"><LoaderCircle size={28} class="spin" /></div>
    {/if}
  </main>

  <!-- pannello destro ───────────────────────────────────── -->
  <aside class="panel">
    <div class="tabs">
      <button class:active={panelTab === "settings"} onclick={() => (panelTab = "settings")}>Impostazioni</button>
      <button class:active={panelTab === "text"} onclick={() => (panelTab = "text")}>Testo</button>
    </div>

    {#if panelTab === "settings"}
      {#if kind === "film"}
        <section>
          <h3>Pellicola</h3>
          <div class="segmented">
            {#each FILM_TYPES as t}
              <button class:active={proc.film === t.value} onclick={() => setProc({ film: t.value })}>{t.label}</button>
            {/each}
          </div>
        </section>
      {/if}

      <section>
        <h3>Inquadratura</h3>
        <div class="row">
          <button class="btn icon" title="Ruota a sinistra" onclick={() => rotateView(-90)}><RotateCcw size={15} /></button>
          <span class="angle">{proc.orientation.rotate}°</span>
          <button class="btn icon" title="Ruota a destra" onclick={() => rotateView(90)}><RotateCw size={15} /></button>
          <button
            class="btn icon toggle"
            class:on={proc.orientation.mirror}
            title="Specchia (pellicola inserita al rovescio)"
            onclick={() => setProc({ orientation: { ...proc.orientation, mirror: !proc.orientation.mirror } })}
          ><FlipHorizontal2 size={15} /></button>
        </div>
        {#if kind === "film"}
          <label class="switch spaced">
            <input type="checkbox" checked={proc.autoCrop} onchange={(e) => setProc({ autoCrop: e.currentTarget.checked })} />
            <span class="track"><span class="knob"></span></span>
            Ritaglio automatico del fotogramma
          </label>
        {/if}
      </section>

      <section>
        <h3>Migliora</h3>
        <label class="switch">
          <input type="checkbox" checked={enh.enabled} onchange={(e) => toggleEnhance(e.currentTarget.checked)} />
          <span class="track"><span class="knob"></span></span>
          <Sparkles size={14} /> Migliora l'immagine
        </label>
        {#if enh.enabled}
          <div class="enh-autos">
            <label class="check"><input type="checkbox" checked={enh.autoColor} onchange={(e) => setEnh({ autoColor: e.currentTarget.checked })} /> Colore automatico</label>
            <label class="check"><input type="checkbox" checked={enh.autoLevels} onchange={(e) => setEnh({ autoLevels: e.currentTarget.checked })} /> Luci e ombre automatiche</label>
          </div>
          {#each SLIDERS as sl}
            <div class="slider">
              <div class="slider-head">
                <span>{sl.label}</span>
                <span class="val">{fmt(enh[sl.key], sl.min)}</span>
              </div>
              <input
                type="range" min={sl.min} max="1" step="0.05" value={enh[sl.key]}
                title="Doppio clic per azzerare"
                oninput={(e) => setEnh({ [sl.key]: Number(e.currentTarget.value) })}
                ondblclick={() => setEnh({ [sl.key]: 0 })}
              />
            </div>
          {/each}
          <div class="row enh-actions">
            <button class="btn" onclick={resetEnhance}>Valori automatici</button>
            {#if selected}
              <button class="btn" disabled={!!busy} onclick={enhanceSelected} title="Applica queste regolazioni alla foto selezionata (annullabile)">
                Applica a {kind === "film" ? "questa foto" : "questa pagina"}
              </button>
            {/if}
          </div>
        {/if}
        <p class="note">Si vede subito nell'anteprima dal vivo e vale per i prossimi scatti.</p>
      </section>

      <section>
        <h3>Risoluzione</h3>
        <select
          class="select"
          value={proc.targetDpi ?? ""}
          onchange={(e) => setProc({ targetDpi: e.currentTarget.value ? Number(e.currentTarget.value) : null })}
        >
          <option value="">Massima{device?.maxDpi ? ` (~${device.maxDpi} dpi)` : ""}</option>
          {#each dpiOptions as d}
            <option value={d}>{d} dpi</option>
          {/each}
        </select>
        <p class="note">
          {#if kind === "film"}Più dpi = file più grandi; 1200 dpi bastano per stampe 10×15.
          {:else}300 dpi è lo standard per documenti e OCR.{/if}
        </p>
      </section>

      <section>
        <h3>Formato file</h3>
        <div class="segmented">
          {#each FORMATS as f}
            <button class:active={imageFormat === f.value} onclick={() => (imageFormat = f.value)}>{f.label}</button>
          {/each}
        </div>
        <p class="note">{FORMATS.find((f) => f.value === imageFormat)?.note} I dpi vengono scritti nel file.</p>
      </section>

      <section>
        <h3>Colore</h3>
        <div class="segmented">
          <button class:active={colorMode === "Color"} onclick={() => (colorMode = "Color")}>Colori</button>
          <button class:active={colorMode === "Gray"} onclick={() => (colorMode = "Gray")}>Grigi</button>
        </div>
      </section>

      {#if kind !== "film"}
      <section>
        <h3>Lingue OCR</h3>
        <div class="chips">
          {#each commonLangs.filter((l) => !availableLangs.length || availableLangs.includes(l)) as l}
            <button class="chip" class:on={languages.includes(l)} onclick={() => toggleLang(l)}>
              {#if languages.includes(l)}<Check size={12} />{/if}{l}
            </button>
          {/each}
        </div>
        <label class="switch">
          <input type="checkbox" bind:checked={autoOcr} />
          <span class="track"><span class="knob"></span></span>
          Riconosci il testo dopo ogni scatto
        </label>
      </section>
      {/if}

      {#if selected}
        <section>
          <h3>{kind === "film" ? "Foto" : "Pagina"} {pages.indexOf(selected) + 1}</h3>
          <div class="row">
            <button class="btn icon" title="Ruota a sinistra" onclick={() => rotate(false)}><RotateCcw size={15} /></button>
            <button class="btn icon" title="Ruota a destra" onclick={() => rotate(true)}><RotateCw size={15} /></button>
            <button class="btn icon" class:on-accent={!!crop} title="Ritaglia" onclick={() => (crop ? cancelCrop() : startCrop())}><Crop size={15} /></button>
            <button class="btn icon" title="Annulla modifica (⌘Z)" disabled={!selected.canUndo} onclick={undo}><Undo2 size={15} /></button>
            {#if kind !== "film"}
              <button class="btn" disabled={ocrBusy.has(selected.id)} onclick={() => runOcr(selected.id)}>
                <Type size={14} /> Riconosci testo
              </button>
            {/if}
            <button class="btn icon danger" title="Elimina (⌫)" onclick={remove}><Trash size={15} /></button>
          </div>
          <dl>
            <dt>Dimensioni</dt><dd>{selected.width} × {selected.height} px</dd>
            <dt>Risoluzione</dt><dd>~{selected.dpi} dpi (stima)</dd>
          </dl>
        </section>
      {:else if device}
        <section>
          <h3>Dispositivo</h3>
          <dl>
            <dt>Nome</dt><dd>{device.name}</dd>
            <dt>Tipo</dt><dd>{kind === "film" ? "Scanner pellicola" : kind === "camera" ? "Document camera" : "Virtuale"}</dd>
            {#if device.maxDpi}<dt>Nativa</dt><dd>~{device.maxDpi} dpi</dd>{/if}
            {#if frame}<dt>Anteprima</dt><dd>{frame.width} × {frame.height}</dd>{/if}
          </dl>
        </section>
      {/if}
    {:else}
      <section class="text-pane">
        {#if selected && texts[selected.id] !== undefined}
          <div class="row between">
            <h3>Testo riconosciuto</h3>
            <button class="btn ghost icon" title="Copia" onclick={() => navigator.clipboard.writeText(texts[selected!.id])}>
              <Copy size={14} />
            </button>
          </div>
          <pre>{texts[selected.id] || "(nessun testo trovato)"}</pre>
        {:else if selected && ocrBusy.has(selected.id)}
          <p class="hint"><LoaderCircle size={14} class="spin" /> Riconoscimento in corso…</p>
        {:else if selected}
          <p class="hint">Nessun testo per questa pagina.</p>
          <button class="btn" onclick={() => runOcr(selected!.id)}><Type size={14} /> Riconosci testo</button>
        {:else}
          <p class="hint">Seleziona una pagina per vederne il testo.</p>
        {/if}
      </section>
    {/if}
  </aside>

  <!-- barra azioni ──────────────────────────────────────── -->
  <footer>
    <div class="status {message?.kind ?? ''}">
      {#if message}
        {#if message.kind === "info"}<LoaderCircle size={14} class="spin" />{/if}
        {message.text}
      {:else}
        {pages.length ? (kind === "film" ? `${pages.length} foto acquisite` : `${pages.length} ${pages.length === 1 ? "pagina" : "pagine"} nel documento`) : kind === "film" ? "Inserisci la pellicola o la diapositiva" : "Posiziona il documento sotto la fotocamera"}
      {/if}
    </div>
    <button class="btn" class:primary-soft={kind === "film"} disabled={!pages.length || !!busy} onclick={saveImages}>
      <ImageDown size={15} /> Salva {kind === "film" ? "foto" : "immagini"} ({imageFormat.toUpperCase()})
    </button>
    {#if kind !== "film"}
      <button class="btn" disabled={!pages.length || !!busy} onclick={exportPdf}>
        <FileDown size={15} /> Esporta PDF
      </button>
    {/if}
    <button class="btn primary big" disabled={!deviceId || !!busy} onclick={scan}>
      {#if busy === "capture"}<LoaderCircle size={16} class="spin" />{:else}<ScanLine size={16} />{/if}
      Scansiona <kbd>Spazio</kbd>
    </button>
  </footer>
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 196px 1fr 288px;
    grid-template-rows: 48px 1fr 60px;
    grid-template-areas: "top top top" "pages stage panel" "foot foot foot";
    height: 100vh;
  }

  /* barra superiore: lascia spazio ai semafori di macOS */
  header {
    grid-area: top;
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 0 14px 0 84px;
    background: var(--surface);
    border-bottom: 1px solid var(--border);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 7px;
    font-weight: 650;
    font-size: 14px;
    color: var(--accent);
  }
  .device {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .device select {
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--surface-2);
    color: var(--text);
    max-width: 260px;
  }
  .spacer {
    flex: 1;
    align-self: stretch;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 22px;
    padding: 0 9px;
    border-radius: 99px;
    font-size: 12px;
    font-weight: 500;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }
  .pill .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--muted);
  }
  .pill.ok .dot {
    background: var(--ok);
    box-shadow: 0 0 0 3px rgb(22 163 74 / 0.18);
  }
  .pill.warn .dot {
    background: var(--warn);
  }

  /* miniature */
  .pages {
    grid-area: pages;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    background: var(--surface);
    border-right: 1px solid var(--border);
    overflow: hidden;
  }
  .live-tile {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface-2);
    font-weight: 550;
  }
  .live-tile.active {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .section-title {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
    padding: 4px 2px 0;
  }
  .thumbs {
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
    padding: 2px;
    margin: -2px;
  }
  .thumb {
    position: relative;
    padding: 0;
    border: 2px solid transparent;
    border-radius: var(--radius);
    background: var(--surface-2);
    overflow: hidden;
    box-shadow: var(--shadow);
  }
  .thumb img {
    display: block;
    width: 100%;
    aspect-ratio: 4 / 3;
    object-fit: contain;
    background: var(--stage);
  }
  .thumb.active {
    border-color: var(--accent);
  }
  .thumb .num {
    position: absolute;
    left: 6px;
    bottom: 6px;
    min-width: 20px;
    height: 20px;
    padding: 0 5px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    line-height: 20px;
    color: #fff;
    background: rgb(0 0 0 / 0.6);
  }
  .thumb .badge {
    position: absolute;
    right: 6px;
    bottom: 6px;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    color: #fff;
    background: rgb(0 0 0 / 0.6);
  }
  .thumb .badge.done {
    background: var(--ok);
  }
  .empty {
    margin: 8px 2px;
    color: var(--muted);
    line-height: 1.5;
  }

  /* area centrale */
  .stage {
    grid-area: stage;
    display: grid;
    place-items: center;
    padding: 20px;
    background: var(--stage);
    overflow: hidden;
  }
  .live {
    position: relative;
    max-width: 100%;
    max-height: 100%;
    display: grid;
  }
  .live img,
  .page-view {
    max-width: 100%;
    max-height: calc(100vh - 148px);
    border-radius: 6px;
    box-shadow: 0 12px 40px rgb(0 0 0 / 0.45);
    object-fit: contain;
  }
  .page-view {
    background: #fff;
  }
  .stage {
    position: relative;
  }
  .page-wrap {
    position: relative;
    display: grid;
    max-width: 100%;
    max-height: 100%;
  }
  .btn.ghost {
    border-color: transparent;
    background: transparent;
  }
  .btn.ghost:hover:not(:disabled) {
    background: var(--hover, rgb(255 255 255 / 0.06));
  }
  /* spazio per la barra degli strumenti sopra la foto */
  .page-wrap {
    margin-top: 40px;
  }
  .page-wrap .page-view {
    max-height: calc(100vh - 196px);
  }
  .edit-bar {
    position: absolute;
    left: 50%;
    top: 14px;
    transform: translateX(-50%);
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 8px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 10px 30px rgb(0 0 0 / 0.35);
  }
  .live.with-bar {
    margin-top: 40px;
  }
  .live.with-bar img {
    max-height: calc(100vh - 196px);
  }
  .bar-note {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px;
    font-size: 12.5px;
    color: var(--muted, #9aa3b2);
  }
  .edit-bar .sep {
    width: 1px;
    height: 20px;
    margin: 0 4px;
    background: var(--border);
  }
  .placeholder.error {
    max-width: 420px;
    text-align: center;
    gap: 10px;
  }
  .crop-bar {
    position: absolute;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 10px;
    border-radius: 12px;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 10px 30px rgb(0 0 0 / 0.35);
  }
  .crop-bar .sep {
    width: 1px;
    height: 22px;
    margin: 0 4px;
    background: var(--border);
  }
  kbd.dark {
    border-color: var(--border);
  }
  .btn.on-accent {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .shutter {
    position: absolute;
    inset: 0;
    border-radius: 6px;
    background: #fff;
    opacity: 0;
    pointer-events: none;
    transition: opacity 0.25s ease-out;
  }
  .shutter.on {
    opacity: 0.75;
    transition: none;
  }
  .btn.primary-soft {
    border-color: var(--accent);
    color: var(--accent);
  }
  .live-badge {
    position: absolute;
    top: 12px;
    left: 12px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border-radius: 6px;
    font: 600 11px ui-monospace, SFMono-Regular, Menlo, monospace;
    color: #fff;
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(6px);
  }
  .rec {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #ef4444;
  }
  .placeholder {
    display: grid;
    justify-items: center;
    gap: 10px;
    color: #9aa3b2;
  }

  /* pannello destro */
  .panel {
    grid-area: panel;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border-left: 1px solid var(--border);
    overflow-y: auto;
  }
  .tabs {
    display: flex;
    gap: 2px;
    margin: 12px 12px 4px;
    padding: 3px;
    border-radius: 9px;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }
  .tabs button,
  .segmented button {
    flex: 1;
    height: 26px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--muted);
    font-weight: 550;
  }
  .tabs button.active,
  .segmented button.active {
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }
  section {
    padding: 14px 16px;
    border-bottom: 1px solid var(--border);
  }
  h3 {
    margin: 0 0 10px;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
  }
  .segmented {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: 9px;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 12px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 99px;
    background: var(--surface);
    font-weight: 500;
  }
  .chip.on {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .switch {
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    color: var(--text);
  }
  .switch input {
    display: none;
  }
  .track {
    position: relative;
    flex: none;
    width: 32px;
    height: 18px;
    border-radius: 99px;
    background: var(--border);
    transition: background 0.15s;
  }
  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.3);
    transition: transform 0.15s;
  }
  .switch input:checked + .track {
    background: var(--accent);
  }
  .switch input:checked + .track .knob {
    transform: translateX(14px);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .row.between {
    justify-content: space-between;
  }
  .row.between h3 {
    margin: 0;
  }
  .angle {
    min-width: 38px;
    text-align: center;
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }
  .btn.toggle {
    margin-left: auto;
  }
  .btn.toggle.on {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .enh-autos {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 12px 0 4px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
    cursor: pointer;
  }
  .check input {
    accent-color: var(--accent);
  }
  .slider {
    margin-top: 10px;
  }
  .slider-head {
    display: flex;
    justify-content: space-between;
    font-size: 12px;
    margin-bottom: 2px;
  }
  .slider-head .val {
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .slider input {
    width: 100%;
    accent-color: var(--accent);
  }
  .enh-actions {
    margin-top: 12px;
    flex-wrap: wrap;
    gap: 6px;
  }
  .switch.spaced {
    margin-top: 12px;
  }
  .select {
    width: 100%;
    height: 32px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface-2);
    color: var(--text);
  }
  .note {
    margin: 8px 0 0;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .btn.danger {
    color: var(--danger);
    margin-left: auto;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px 12px;
    margin: 14px 0 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .text-pane {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border-bottom: 0;
  }
  pre {
    flex: 1;
    margin: 0;
    padding: 12px;
    border-radius: 8px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    font: 12px/1.55 ui-monospace, SFMono-Regular, Menlo, monospace;
    white-space: pre-wrap;
    overflow-y: auto;
    user-select: text;
    -webkit-user-select: text;
  }
  .hint {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }

  /* barra azioni */
  footer {
    grid-area: foot;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
    background: var(--surface);
    border-top: 1px solid var(--border);
  }
  .status {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 7px;
    color: var(--muted);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .status.ok {
    color: var(--ok);
  }
  .status.error {
    color: var(--danger);
  }
</style>
