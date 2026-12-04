// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

// Ponte tipizzato verso i comandi Rust (app/src-tauri/src/lib.rs).
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type BackendKind = "Mock" | "Wia" | "Twain" | "ImageCapture" | "Sane" | "Escl" | "Camera" | "NativeUsb";
export type DeviceKind = "film" | "camera" | "mock";
export type FilmType = "None" | "Positive" | "ColorNegative" | "BwNegative";

export interface Processing {
  film: FilmType;
  orientation: { rotate: 0 | 90 | 180 | 270; mirror: boolean };
  autoCrop: boolean;
  targetDpi: number | null;
  /** Ritaglio fisso, normalizzato (0..1), applicato a ogni scatto. */
  crop?: CropRect | null;
  /** Miglioramenti dell'immagine. */
  enhance?: Enhance;
}
/** Regolazioni: intensità 0..1, correzioni -1..+1. */
export interface Enhance {
  enabled: boolean;
  autoColor: boolean;
  autoLevels: boolean;
  exposure: number;
  contrast: number;
  saturation: number;
  denoise: number;
  sharpen: number;
  dust: number;
}
export const ENHANCE_OFF: Enhance = {
  enabled: false, autoColor: false, autoLevels: false,
  exposure: 0, contrast: 0, saturation: 0, denoise: 0, sharpen: 0, dust: 0,
};
export interface CropRect {
  x: number;
  y: number;
  w: number;
  h: number;
}
export type ImageFormat = "tiff" | "jpeg" | "png";
export type ColorMode = "Color" | "Gray" | "BlackWhite";

export interface DeviceInfo {
  id: string;
  name: string;
  vendor: string | null;
  model: string | null;
  backend: BackendKind;
  kind: DeviceKind;
  maxDpi: number | null;
}

export interface PreviewFrame {
  data: string; // JPEG base64
  width: number;
  height: number;
  luma: number;
  error?: string;
}

export interface PageMeta {
  id: number;
  thumb: string; // JPEG base64
  width: number;
  height: number;
  dpi: number;
  hasText: boolean;
  instant: boolean;
  canUndo: boolean;
}

export const listDevices = () => invoke<DeviceInfo[]>("list_devices");

export function startPreview(deviceId: string, onFrame: (f: PreviewFrame) => void) {
  const ch = new Channel<PreviewFrame>();
  ch.onmessage = onFrame;
  return invoke<void>("start_preview", { deviceId, onFrame: ch });
}

export const setProcessing = (processing: Processing) => invoke<void>("set_processing", { processing });
export const setFilmProcessing = (processing: Processing) => invoke<void>("set_film_processing", { processing });

export interface SystemScanEvent {
  phase: "start" | "end";
  restartPreview: boolean;
  error: string | null;
}
/** Scansioni chieste da altre app tramite lo scanner condiviso (eSCL). */
export const onSystemScan = (cb: (e: SystemScanEvent) => void) =>
  listen<SystemScanEvent>("escl-scan", (ev) => cb(ev.payload));

export const stopPreview = () => invoke<void>("stop_preview");
export const capture = (deviceId: string, colorMode: ColorMode) =>
  invoke<PageMeta>("capture", { req: { deviceId, colorMode } });
export const listPages = () => invoke<PageMeta[]>("list_pages");
export const pageImage = (id: number) => invoke<string>("page_image", { id });
export const rotatePage = (id: number, clockwise: boolean) => invoke<PageMeta>("rotate_page", { id, clockwise });
export const cropPage = (id: number, rect: { x: number; y: number; w: number; h: number }) =>
  invoke<PageMeta>("crop_page", { id, rect });
export const autoEnhance = (film: FilmType) => invoke<Enhance>("auto_enhance", { film });
export const enhancePage = (id: number, enhance: Enhance, film: FilmType) =>
  invoke<PageMeta>("enhance_page", { id, enhance, film });
export const undoPage = (id: number) => invoke<PageMeta>("undo_page", { id });
export const deletePage = (id: number) => invoke<void>("delete_page", { id });
export const reorderPages = (ids: number[]) => invoke<void>("reorder_pages", { ids });
export const ocrPage = (id: number, languages: string[]) => invoke<string>("ocr_page", { id, languages });
export const ocrLanguages = () => invoke<string[]>("ocr_languages");
export const exportImages = (dir: string, format: ImageFormat, baseName: string) =>
  invoke<string[]>("export_images", { req: { dir, format, baseName } });
export const exportPdf = (path: string, languages: string[]) => invoke<string>("export_pdf", { path, languages });

/** Data e ora locali per i nomi dei file: 2026-12-03_16-07. */
export function localStamp(d = new Date()) {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}_${p(d.getHours())}-${p(d.getMinutes())}`;
}

export const jpeg = (b64: string) => `data:image/jpeg;base64,${b64}`;
