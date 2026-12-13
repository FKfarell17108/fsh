import fs from "fs";
import path from "path";
import chalk from "chalk";
import { execFileSync } from "child_process";
import { moveToTrash } from "./trash";
import { getClipboard, setClipboard, clearClipboard, execCopy, execMove, execRename, uniqueDest, loadLog, getMoveMode, setMoveMode, clearMoveMode } from "./fileOps";
import { showFileOpsLog } from "./fileOpsLog";
import { w, at, clr, C, R, drawNavbar, NavItem, NavRows, drawBottomBar, enterAlt, exitAlt, clearScreen, visibleLen, padOrTrim } from "./tui";
import { loadBookmarks, toggleBookmark, isBookmarked } from "./bookmarks";
import { showBookmarkPicker } from "./bookmarkPicker";
import {
  LsSort, DEFAULT_LS_SORT, lsSortLabel,
  sortLsEntriesWithStat, showSortPicker,
} from "./sort";
import {
  PreviewPref, PreviewState,
  getPreviewMode, listCols,
  makePreviewState, updatePreview, forceUpdatePreview, movePreviewCursor, getPreviewHeaderLength,
  drawSplitPreview, drawOverlayPreview,
  getDirEntries, getMetaLineCount,
  SPLIT_THRESHOLD, OVERLAY_LINES, previewLineColor,
  openImageWithFeh, closeImagePreview,
} from "./preview";
import { getGitFileStatuses, getGitDirStatus, GitFileStatuses, gitStatusBadge, gitStatusColor } from "./git";

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tiff", "tif"]);
const VIDEO_EXTS = new Set(["mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v"]);

const EDITOR_CANDIDATES = ["nvim", "vim", "vi", "nano", "emacs", "micro", "hx", "helix", "code", "gedit"];

function readImageDimensions(fullPath: string): { width: number; height: number } | null {
  try {
    const buf = fs.readFileSync(fullPath);
    if (buf.length < 24) return null;
    if (buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47) return { width: buf.readUInt32BE(16), height: buf.readUInt32BE(20) };
    if (buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) {
      let i = 3;
      while (i < buf.length - 1) {
        if (buf[i] === 0xff && buf[i + 1] >= 0xc0 && buf[i + 1] <= 0xc3) return { height: buf.readUInt16BE(i + 5), width: buf.readUInt16BE(i + 7) };
        if (buf[i] !== 0xff) { i++; continue; }
        const len = buf.readUInt16BE(i + 2); if (len < 2) break; i += 2 + len;
      }
    }
    if (buf[0] === 0x47 && buf[1] === 0x49 && buf[2] === 0x46) return { width: buf.readUInt16LE(6), height: buf.readUInt16LE(8) };
    if (buf[0] === 0x42 && buf[1] === 0x4d) return { width: buf.readInt32LE(18), height: Math.abs(buf.readInt32LE(22)) };
  } catch { }
  return null;
}

function readVideoDimensions(fullPath: string): { width: number; height: number } | null {
  try {
    const out = String(execFileSync("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=s=x:p=0", fullPath], { encoding: "utf8" })).trim();
    const m = out.match(/^(\d+)x(\d+)$/);
    if (!m) return null;
    return { width: Number(m[1]), height: Number(m[2]) };
  } catch { return null; }
}

export function getInstalledEditors(): string[] {
  return EDITOR_CANDIDATES.filter(e => {
    try { execFileSync("which", [e], { stdio: "ignore" }); return true; } catch { return false; }
  });
}

export type LsResult = { kind: "quit" } | { kind: "open"; editor: string; file: string };

export function showPopupInput(
  stdin: NodeJS.ReadStream,
  label: string,
  defVal: string | null,
  renderBg: () => void,
  onSubmit: (v: string) => void,
  onCancel: () => void,
  onChange?: (v: string) => void,
  bodyLines?: string[]
): void {
  let value = defVal ?? ""; let cursor = value.length;
  let focus: "input" | "yes" | "no" = (defVal === null) ? "yes" : "input";

  function draw() {
    renderBg();
    const cols = C(); const rows = R();
    const popupW = Math.min(cols - 10, 48);
    const bodyH = bodyLines ? bodyLines.length : 0;
    const popupH = 8 + bodyH;
    const startY = Math.floor((rows - popupH) / 2);
    const startX = Math.floor((cols - popupW) / 2);

    const borderCol = chalk.gray;
    const bgSpace = " ".repeat(popupW - 2);
    w(at(startY, startX) + borderCol("┏" + "━".repeat(popupW - 2) + "┓"));
    for (let i = 1; i < popupH - 1; i++) w(at(startY + i, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + popupH - 1, startX) + borderCol("┗" + "━".repeat(popupW - 2) + "┛"));

    const header = ` ${label.toUpperCase()} `;
    w(at(startY + 1, startX + Math.floor((popupW - header.length) / 2)) + chalk.bold.white(header));
    w(at(startY + 2, startX + 2) + chalk.dim("─".repeat(popupW - 4)));

    if (bodyLines) {
      for (let i = 0; i < bodyLines.length; i++) {
        w(at(startY + 3 + i, startX + 3) + padOrTrim(bodyLines[i], popupW - 6));
      }
      w(at(startY + 3 + bodyLines.length, startX + 2) + chalk.dim("─".repeat(popupW - 4)));
    }

    const inputW = popupW - 8;
    const inputY = startY + 4 + (bodyLines ? bodyLines.length + 1 : 0);
    let dispValue = value;
    let dispCursor = cursor;
    if (value.length > inputW) {
      const start = Math.max(0, cursor - Math.floor(inputW / 2));
      dispValue = value.slice(start, start + inputW);
      dispCursor = cursor - start;
      if (start > 0) { dispValue = "…" + dispValue.slice(1); }
      if (start + inputW < value.length) { dispValue = dispValue.slice(0, -1) + "…"; }
    }

    if (defVal !== null) {
      const inputPrefix = focus === "input" ? chalk.cyan.bold("> ") : chalk.dim("> ");
      const inputText = focus === "input" ? chalk.white(dispValue.padEnd(inputW, " ")) : chalk.gray(dispValue.padEnd(inputW, " "));
      w(at(inputY, startX + 3) + inputPrefix + inputText);
    }

    const yesLabel = "  Yes  ";
    const noLabel = "  No  ";
    const yesStyled = focus === "yes" ? chalk.bgWhite.black.bold(yesLabel) : chalk.green(yesLabel);
    const noStyled = focus === "no" ? chalk.bgWhite.black.bold(noLabel) : chalk.red(noLabel);

    const footer = yesStyled + "     " + noStyled;
    const footerY = startY + 6 + (bodyLines ? bodyLines.length + 1 : 0);
    w(at(footerY, startX + Math.floor((popupW - visibleLen(footer)) / 2)) + footer);


    if (focus === "input") {
      const cursorCol = startX + 5 + dispCursor;
      const cursorRow = inputY;
      w(`\x1b[${cursorRow};${cursorCol}H\x1b[?25h`);
    } else {
      w("\x1b[?25l");
    }
  }

  function onResize() { draw(); }
  process.stdout.on("resize", onResize); draw();
  function cleanup() {
    process.stdout.removeListener("resize", onResize);
    w("\x1b[?25l");
    stdin.removeListener("data", onData);
  }
  function onData(raw: string) {
    if (raw === "\u0003") { cleanup(); onCancel(); return; }

    if (focus === "input") {
      if (raw === "\r" || raw === "\n") { cleanup(); onSubmit(value.trim()); return; }
      if (raw === "\u001b") { cleanup(); onCancel(); return; }
      if (raw === "\t" || raw === "\u001b[B") { focus = "yes"; draw(); return; }
      if (raw === "\u001b[C") { if (cursor < value.length) { cursor++; draw(); } return; }
      if (raw === "\u001b[D") { if (cursor > 0) { cursor--; draw(); } return; }
      if (raw === "\u001b[H" || raw === "\u0001") { cursor = 0; draw(); return; }
      if (raw === "\u001b[F" || raw === "\u0005") { cursor = value.length; draw(); return; }
      if (raw === "\u001b[3~") { if (cursor < value.length) { value = value.slice(0, cursor) + value.slice(cursor + 1); if (onChange) onChange(value); draw(); } return; }
      if (raw === "\x7f" || raw === "\u0008") { if (cursor > 0) { value = value.slice(0, cursor - 1) + value.slice(cursor); cursor--; if (onChange) onChange(value); draw(); } return; }
      if (raw.length === 1 && raw.charCodeAt(0) >= 32) { value = value.slice(0, cursor) + raw + value.slice(cursor); cursor++; if (onChange) onChange(value); draw(); }
    } else {
      if (raw === "\r" || raw === "\n") {
        cleanup();
        if (focus === "yes") onSubmit(value.trim()); else onCancel();
        return;
      }
      if (raw === "\t") {
        if (defVal === null) focus = (focus === "yes" ? "no" : "yes");
        else focus = (focus === "yes" ? "no" : "input");
        draw(); return;
      }
      if (raw === "\u001b[C") { focus = "no"; draw(); return; }
      if (raw === "\u001b[D") { focus = "yes"; draw(); return; }
      if (raw === "\u001b[A" && defVal !== null) { focus = "input"; draw(); return; }
      if (raw === "y" || raw === "Y") { cleanup(); onSubmit(value.trim()); return; }
      if (raw === "n" || raw === "N" || raw === "\u001b") { cleanup(); onCancel(); return; }
    }
  }
  stdin.on("data", onData);
}


export function showEditorPickerStandalone(
  filePath: string,
  stdin: NodeJS.ReadStream,
  onResizeFn: () => void,
  onKeyFn: (k: string) => void,
  renderFn: () => void,
  fullRedrawFn: () => void,
  onQuitFn: () => void,
  onChoose: (editor: string, file: string) => void,
  onCancel: () => void,
): void {
  const editors = getInstalledEditors();
  if (!editors.length) { onCancel(); return; }
  if (editors.length === 1) { onChoose(editors[0], filePath); return; }

  let eSel = 0;
  const EW = Math.max(...editors.map(e => e.length)) + 4;

  function drawPopup(): void {
    renderFn();
    const cols = C(); const rows = R();
    const popupW = Math.min(cols - 10, Math.max(50, editors.length * (EW + 1)));
    const popupH = 7;
    const startY = Math.floor((rows - popupH) / 2);
    const startX = Math.floor((cols - popupW) / 2);
    const borderCol = chalk.gray;
    const bgSpace = " ".repeat(popupW - 2);
    w(at(startY, startX) + borderCol("┏" + "━".repeat(popupW - 2) + "┓"));
    w(at(startY + 1, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + 2, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + 3, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + 4, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + 5, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
    w(at(startY + 6, startX) + borderCol("┗" + "━".repeat(popupW - 2) + "┛"));
    const header = " CHOOSE EDITOR ";
    w(at(startY + 1, startX + Math.floor((popupW - header.length) / 2)) + chalk.bold.white(header));
    w(at(startY + 2, startX + 2) + chalk.dim("─".repeat(popupW - 4)));
    let editorLine = "";
    for (let i = 0; i < editors.length; i++) {
      const name = `  ${editors[i]}  `;
      editorLine += i === eSel ? chalk.bgWhite.black.bold(name) + " " : chalk.cyan(name) + " ";
    }
    const lineX = startX + Math.floor((popupW - visibleLen(editorLine)) / 2);
    w(at(startY + 3, lineX) + editorLine);
    const fileLabel = `File: ${path.basename(filePath)}`;
    w(at(startY + 5, startX + Math.floor((popupW - fileLabel.length) / 2)) + chalk.dim(fileLabel));
  }

  const onER = () => drawPopup();
  process.stdout.removeListener("resize", onResizeFn);
  process.stdout.on("resize", onER);
  stdin.removeListener("data", onKeyFn);

  function onEditorKey(k: string): void {
    if (k === "\u0003") {
      stdin.removeListener("data", onEditorKey);
      process.stdout.removeListener("resize", onER);
      onQuitFn();
      return;
    }
    if (k === "\u001b") {
      stdin.removeListener("data", onEditorKey);
      process.stdout.removeListener("resize", onER);
      process.stdout.on("resize", onResizeFn);
      stdin.on("data", onKeyFn);
      fullRedrawFn();
      onCancel();
      return;
    }
    if (k === "\r") {
      const chosen = editors[eSel];
      stdin.removeListener("data", onEditorKey);
      process.stdout.removeListener("resize", onER);
      onChoose(chosen, filePath);
      return;
    }
    if (k === "\u001b[C") eSel = Math.min(editors.length - 1, eSel + 1);
    else if (k === "\u001b[D") eSel = Math.max(0, eSel - 1);
    drawPopup();
  }

  stdin.on("data", onEditorKey);
  drawPopup();
}

export function interactiveLs(onExit: (result: LsResult) => void): void {
  if (!process.stdin.isTTY) {
    try { console.log(fs.readdirSync(process.cwd()).join("  ")); } catch { }
    return onExit({ kind: "quit" });
  }
  loadLog();
  loadBookmarks();
  const stdin = process.stdin;
  function finish(result: LsResult) {
    stdin.removeAllListeners("data");
    try { if (stdin.isTTY) stdin.setRawMode(false); } catch { }
    exitAlt(); setTimeout(() => onExit(result), 50);
  }
  enterAlt(); runBrowser(process.cwd(), stdin, () => finish({ kind: "quit" }), (editor, file) => finish({ kind: "open", editor, file }));
}

type MultiClip = { kind: "copy" | "cut"; srcName: string; srcPath: string; isDir: boolean; items: { srcPath: string; srcName: string; isDir: boolean }[]; };
type ActionKind = "copy" | "cut" | "move" | "rename" | "paste" | null;

function actionColor(kind: ActionKind): (s: string) => string {
  switch (kind) {
    case "copy": return chalk.hex("#56D4D4");
    case "cut": return chalk.hex("#FFD580");
    case "move": return chalk.hex("#FFA878");
    case "rename": return chalk.hex("#D4A9F5");
    case "paste": return chalk.hex("#AEDD87");
    default: return chalk.white;
  }
}

function actionLabel(kind: ActionKind, name: string): string {
  if (!kind) return "";
  return actionColor(kind)(`${kind.charAt(0).toUpperCase() + kind.slice(1)}: `) + chalk.white(name);
}

function cellActionStyle(kind: ActionKind, cell: string, isDir: boolean, hidden: boolean): string {
  switch (kind) {
    case "copy": return chalk.hex("#56D4D4").underline(cell);
    case "cut": return chalk.hex("#FFD580").underline(cell);
    case "move": return chalk.hex("#FFA878").bold(cell);
    default:
      return isDir
        ? (hidden ? chalk.cyan(cell) : chalk.blue.bold(cell))
        : (hidden ? chalk.gray(cell) : chalk.white(cell));
  }
}

function displayName(name: string, isDir: boolean): string {
  return isDir ? name + "/" : name;
}

function fuzzyMatch(query: string, target: string): boolean {
  if (!query) return true;
  const q = query.toLowerCase();
  const t = target.toLowerCase();
  if (t.includes(q)) return true;
  let qi = 0;
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) qi++;
  }
  return qi === q.length;
}

function runBrowser(startDir: string, stdin: NodeJS.ReadStream, onQuit: () => void, onOpenFile: (editor: string, file: string) => void): void {
  let currentDir = startDir;
  let showHidden = false;
  let selIdx = 0;
  let scrollTop = 0;
  let selected = new Set<string>();
  let statusMsg = "";
  let statusTimer: ReturnType<typeof setTimeout> | null = null;
  let allEntries: { name: string; isDir: boolean }[] = [];
  let entries: { name: string; isDir: boolean }[] = [];

  let searchActive = false;
  let searchQuery = "";

  let gitStatuses: GitFileStatuses = new Map();
  let gitStatusDir = "";

  let previewPref: PreviewPref = "auto";
  const pvState: PreviewState = makePreviewState();
  let currentSort: LsSort = { ...DEFAULT_LS_SORT };

  let browseMode = false;
  let browseIdx = 0;
  let browseStack: { path: string; idx: number; scrollTop: number }[] = [];
  let fehOpen = false;
  let previewMode = false;

  let moveModePending: { srcPaths: string[]; srcNames: string[]; label: string } | null = null;

  function isSplit(): boolean { return getPreviewMode(previewPref) === "split"; }
  function effectiveListW(): number { return isSplit() ? listCols() : C(); }

  function refreshGitStatuses(force = false): void {
    if (!force && gitStatusDir === currentDir) return;
    gitStatusDir = currentDir;
    try { gitStatuses = getGitFileStatuses(currentDir); }
    catch { gitStatuses = new Map(); }
  }

  function cursorIsDir(): boolean {
    return entries.length > 0 && entries[selIdx]?.isDir === true;
  }

  function cursorIsImage(): boolean {
    return pvState.content?.kind === "image";
  }

  function getActiveActionLabel(): string {
    const cb = getClipboard() as any;
    if (moveModePending) return actionLabel("move", moveModePending.label);
    if (cb) return actionLabel(cb.kind as ActionKind, cb.srcName.slice(0, 25));
    return "";
  }

  function isItemActive(name: string): ActionKind {
    const cb = getClipboard() as any;
    if (moveModePending && moveModePending.srcNames.includes(name)) return "move";
    if (cb) {
      if (cb.items) { if (cb.items.some((it: any) => it.srcPath === path.join(currentDir, name))) return cb.kind as ActionKind; }
      else { if (cb.srcPath === path.join(currentDir, name)) return cb.kind as ActionKind; }
    }
    return null;
  }

  function loadAll(): void {
    try {
      allEntries = fs.readdirSync(currentDir).map(name => {
        const full = path.join(currentDir, name); let isDir = false;
        try { isDir = fs.statSync(full).isDirectory(); } catch { }
        return { name, isDir };
      });
    } catch { allEntries = []; }
  }

  function scanRecursive(dir: string, depth: number): { name: string; isDir: boolean; relPath: string }[] {
    if (depth > 4) return [];
    const SKIP = new Set(["node_modules", ".git", ".svn", "dist", "build", "out", ".next", "__pycache__", ".cache"]);
    const results: { name: string; isDir: boolean; relPath: string }[] = [];
    try {
      const ents = fs.readdirSync(dir, { withFileTypes: true });
      for (const e of ents) {
        if (e.name.startsWith(".")) continue;
        const full = path.join(dir, e.name);
        const isDir = e.isDirectory() || (e.isSymbolicLink() && (() => { try { return fs.statSync(full).isDirectory(); } catch { return false; } })());
        const relPath = path.relative(currentDir, full);
        if (relPath.startsWith("..")) continue;
        results.push({ name: e.name, isDir, relPath });
        if (isDir && !SKIP.has(e.name)) {
          results.push(...scanRecursive(full, depth + 1));
        }
      }
    } catch { }
    return results;
  }

  function runSearch(query: string): { name: string; isDir: boolean }[] {
    if (!query) return [];
    const all = scanRecursive(currentDir, 0);
    return all
      .filter(e => fuzzyMatch(query, e.name))
      .slice(0, 200)
      .map(e => ({ name: e.relPath, isDir: e.isDir }));
  }

  function visible(): { name: string; isDir: boolean }[] {
      const filtered = showHidden 
        ? [...allEntries] 
        : allEntries.filter(e => !e.name.startsWith("."));

      return sortLsEntriesWithStat(filtered, currentSort, currentDir);
    }

  function reload(keepName?: string, resetIdx = true): void {
    loadAll();
    refreshGitStatuses(true);
    if (searchQuery) {
      entries = runSearch(searchQuery);
    } else {
      entries = visible();
      if (!entries.length && allEntries.length) {
        showHidden = true;
        entries = visible();
      }
    }

    selected = new Set(Array.from(selected).filter(n => entries.some(e => e.name === n)));

    if (resetIdx && !keepName) {
      selIdx = 0;
      scrollTop = 0;
    }

    if (keepName) {
      const idx = entries.findIndex(e => e.name === keepName);
      if (idx >= 0) {
        selIdx = idx;
      } else if (resetIdx) {
        selIdx = 0;
        scrollTop = 0;
      }
    }

    adjustScroll();
    refreshPreview();
  }

  function refreshPreview(): void {
    if (!entries.length) { pvState.path = ""; pvState.content = null; return; }
    forceUpdatePreview(pvState, path.join(currentDir, entries[selIdx].name));
  }

  function togglePreviewPref(): void {
    const mode = getPreviewMode(previewPref);
    previewPref = mode === "split"
      ? (C() >= SPLIT_THRESHOLD ? "overlay" : "auto")
      : (C() >= SPLIT_THRESHOLD ? "split" : "auto");
  }

  function NR(): number {
    if (browseMode || previewMode || moveModePending) return 2;
    return 3;
  }

  function NAV(): NavRows {
    const cb = getClipboard() as any;
    const mode = getPreviewMode(previewPref);
    if (browseMode) {
      const be = getDirEntries(pvState.content ?? { kind: "empty" } as any);
      const curBrowseEntry = be[browseIdx];
      const entLabelBrowse = !curBrowseEntry
        ? "Open/Enter"
        : curBrowseEntry.isDir
          ? "Enter"
          : "Open";
      return [[
        { key: "Nav", label: "Navigate" },
        { key: "Spc", label: "Select Dir" },
        { key: "Ent", label: entLabelBrowse },
        { key: "Tab", label: "Parent" },
        { key: "Esc", label: "Back" },
      ]];
    }
    if (previewMode) {
      return [[
        { key: "Nav", label: "Navigate" },
        { key: "Esc", label: "Back" },
      ]];
    }
    if (moveModePending) {
      return [[
        { key: "Nav", label: "Navigate" },
        { key: "Ent", label: "Enter Dir" },
        { key: "Tab", label: "Parent" },
        { key: ".", label: showHidden ? "Hide Hidden" : "Show Hidden" },
      ]];
    }
    const entLabel = cursorIsDir() ? "Enter" : "Open";
    const oLabel = cursorIsDir() ? "Browse" : "Preview";
    return [
      [
        { key: "Nav", label: "Navigate" },
        { key: "Spc", label: "Select" },
        { key: "A", label: "All" },
        { key: "Ent", label: entLabel },
        { key: "Tab", label: "Parent" },
        { key: "O", label: oLabel },
        { key: "P", label: mode === "split" ? "Overlay" : "Split" },
        { key: "Esc", label: cb ? "Cancel Clip" : selected.size > 0 ? "Deselect" : "Quit" },
      ],
      [
        { key: "C", label: "Copy" },
        { key: "X", label: "Cut" },
        { key: "V", label: "Paste" },
        { key: "R", label: "Rename" },
        { key: "M", label: "Move" },
        { key: "D", label: "Delete" },
        { key: "H", label: "History" },
        { key: ".", label: showHidden ? "Hide Hidden" : "Show Hidden" },
      ],
    ];
  }

  function enterBrowse(): void {
    if (!pvState.content || pvState.content.kind !== "dir") return;
    browseMode = true; browseIdx = 0;
    browseStack = [{ path: pvState.path, idx: 0, scrollTop: pvState.scrollTop }];
    syncBrowseScroll(); clearScreen(); render();
  }

  function exitBrowse(): void {
    if (fehOpen) { closeImagePreview(); fehOpen = false; }
    browseMode = false; browseIdx = 0; browseStack = []; pvState.scrollTop = 0;
    clearScreen(); render();
  }

  function enterPreviewMode(): void {
    if (!pvState.content || pvState.content.kind !== "text") return;
    previewMode = true;
    pvState.isPreviewMode = true;
    clearScreen(); render();
  }

  function exitPreviewMode(): void {
    previewMode = false;
    pvState.isPreviewMode = false;
    pvState.scrollLeft = 0;
    clearScreen(); render();
  }

  function browseSelectDir(): void {
    const targetDir = pvState.path;
    exitBrowse();
    currentDir = targetDir;
    process.chdir(currentDir);
    gitStatusDir = "";
    reload();
    fullRedraw();
  }

  function syncBrowseScroll(): void {
    const visH = isSplit() ? Math.max(1, R() - NR() - 3 - 1) : Math.max(1, OVERLAY_LINES - 1);
    const headerLines = 7;
    const bodyVisH = Math.max(1, visH - headerLines);
    const targetLine = browseIdx;
    if (targetLine < pvState.scrollTop) pvState.scrollTop = targetLine;
    if (targetLine >= pvState.scrollTop + bodyVisH) pvState.scrollTop = targetLine - bodyVisH + 1;
  }

  function browseNavigate(delta: number): void {
    const be = getDirEntries(pvState.content!); if (!be.length) return;
    browseIdx = Math.max(0, Math.min(be.length - 1, browseIdx + delta));
    syncBrowseScroll(); renderPreview(); drawBottom();
    drawNavbar(NAV());
  }

  function browseEnter(): void {
    const be = getDirEntries(pvState.content!); if (!be.length) return;
    const entry = be[browseIdx];
    const resolvedFull = path.join(pvState.path, entry.name);
    if (entry.isDir) {
      browseStack.push({ path: pvState.path, idx: browseIdx, scrollTop: pvState.scrollTop });
      forceUpdatePreview(pvState, resolvedFull);
      browseIdx = 0; syncBrowseScroll(); renderPreview(); drawBottom();
      drawNavbar(NAV());
    } else {
      const ext = path.extname(resolvedFull).slice(1).toLowerCase();
      if (IMAGE_EXTS.has(ext)) {
        openImageWithFeh(resolvedFull);
        fehOpen = true;
        drawNavbar(NAV());
        drawBottom();
        return;
      }
      if (VIDEO_EXTS.has(ext)) {
        showVideoNotSupportedPopup();
        return;
      }
      showEditorPicker(resolvedFull, (ed, f) => {
        browseMode = false; browseIdx = 0; browseStack = []; pvState.scrollTop = 0;
        currentDir = path.dirname(f); process.chdir(currentDir);
        onOpenFile(ed, f);
      });
    }
  }

  function browseParent(): void {
    if (browseStack.length <= 1) { exitBrowse(); return; }
    const prev = browseStack.pop()!;
    const parentFrame = browseStack[browseStack.length - 1];
    forceUpdatePreview(pvState, parentFrame.path);
    browseIdx = prev.idx; pvState.scrollTop = prev.scrollTop;
    syncBrowseScroll(); renderPreview(); drawBottom();
    drawNavbar(NAV());
  }

  function cw(): number {
    const lw = effectiveListW();
    if (!entries.length) return 16;
    return Math.min(Math.max(...entries.map(e => displayName(e.name, e.isDir).length)) + 6, Math.floor(lw / 2));
  }
  function pr(): number { return Math.max(1, Math.floor(effectiveListW() / cw())); }
  function tr(): number { return Math.ceil(entries.length / pr()); }
  function vis(): number {
    const base = Math.max(1, R() - NR() - 3);
    if (!isSplit() && pvState.content) return Math.max(1, base - 14);
    return base;
  }

  function adjustScroll(): void {
    const row = Math.floor(selIdx / pr()); const v = vis();
    if (row < scrollTop) scrollTop = row;
    if (row >= scrollTop + v) scrollTop = row - v + 1;
  }

  function navigate(key: string): boolean {
    const p = pr(); const total = entries.length; if (!total) return false;
    const curRow = Math.floor(selIdx / p); const curCol = selIdx % p; let next = selIdx;
    if (key === "\u001b[A") { if (curRow === 0) return false; next = (curRow - 1) * p + curCol; if (next >= total) next = total - 1; }
    else if (key === "\u001b[B") { if (curRow >= tr() - 1) return false; next = (curRow + 1) * p + curCol; if (next >= total) next = total - 1; }
    else if (key === "\u001b[D") { if (curCol === 0) { if (curRow === 0) return false; next = (curRow - 1) * p + Math.min(p - 1, total - 1 - (curRow - 1) * p); } else next = selIdx - 1; }
    else if (key === "\u001b[C") { if (selIdx >= total - 1) return false; if (curCol >= p - 1 || selIdx + 1 >= total) { const ns = (curRow + 1) * p; if (ns >= total) return false; next = ns; } else next = selIdx + 1; }
    else if (key === "\u001b[H") { next = 0; }
    else if (key === "\u001b[F") { next = total - 1; }
    else return false;
    next = Math.max(0, Math.min(total - 1, next));
    if (next === selIdx) return false;
    selIdx = next; adjustScroll(); refreshPreview(); return true;
  }

  function toggleSelect(): void { if (!entries.length) return; const n = entries[selIdx].name; if (selected.has(n)) selected.delete(n); else selected.add(n); }
  function selectAll(): void { if (selected.size === entries.length) selected.clear(); else selected = new Set(entries.map(e => e.name)); }
  function getTargets() { if (selected.size > 0) return entries.filter(e => selected.has(e.name)); return entries.length ? [entries[selIdx]] : []; }

  function goParent(): void {
    const parent = path.dirname(currentDir); if (parent === currentDir) return;
    const prev = path.basename(currentDir); currentDir = parent; process.chdir(currentDir);
    selected.clear(); searchQuery = ""; searchActive = false; gitStatusDir = "";
    pvState.path = "";
    pvState.content = null;
    reload(prev); fullRedraw();
  }

  function buildGitStatus(): string {
    const targetDir = (() => {
      if (entries.length && (entries[selIdx] as any).isDir) {
        return path.join(currentDir, entries[selIdx].name);
      }
      return currentDir;
    })();
    const gs = getGitDirStatus(targetDir);
    if (gs.kind === "none") return chalk.red("no git");
    let branchColor = chalk.green;
    const b = gs.branch.toLowerCase();
    if (b === "main" || b === "master") {
      branchColor = chalk.hex("#FFD580");
    } else if (b === "dev" || b === "develop") {
      branchColor = chalk.cyan;
    }
    const repoPart = chalk.hex("#AEDD87")(`git: ${gs.repoName}`);
    const branchPart = chalk.white.bold(" (") + branchColor.bold(gs.branch) + chalk.white.bold(")");
    return repoPart + branchPart;
  }

  function buildLeft(): string {
    const home = process.env.HOME ?? "";
    const rel = currentDir.startsWith(home) ? "~" + currentDir.slice(home.length) : currentDir;
    let s = chalk.dim(rel);
    if (searchQuery) {
      const sel = entries[selIdx];
      if (sel) {
        s += chalk.dim("/" + sel.name);
      } else {
        s += chalk.dim("/" + searchQuery);
      }
    }

    const dirs = entries.filter(e => e.isDir).length;
    const files = entries.length - dirs;
    const hidC = allEntries.filter(e => e.name.startsWith(".")).length;

    if (dirs) s += chalk.dim(`  ${dirs}d`);
    if (files) s += chalk.dim(`  ${files}f`);
    if (!showHidden && hidC) s += chalk.dim(`  ${hidC} hidden`);
    if (selected.size) s += chalk.magenta(`  ${selected.size} sel`);
    const al = getActiveActionLabel();
    if (al) s += "    " + al;
    s += "    " + buildGitStatus();
    return s;
  }

  function buildRight(): string {
    const mode = getPreviewMode(previewPref);
    const modeStr = browseMode
      ? chalk.cyan(" [browse]")
      : previewMode
        ? chalk.cyan(" [preview]")
        : chalk.dim(mode === "split" ? " [split]" : " [overlay]");
    const pgHint = pvState.content
      ? "  " + chalk.white.bold("[") + chalk.cyan.bold("PgUp/PgDn") + chalk.white.bold("]") + chalk.dim(" Scroll")
      : "";
    if (tr() <= vis()) return pgHint + modeStr;
    const more = tr() - (scrollTop + vis());
    const moreStr = more > 0 ? chalk.dim(`↓ ${more} more`) : chalk.dim("end");
    return moreStr + pgHint + modeStr;
  }

  function drawMiniBar(): void {
    if (browseMode || previewMode || moveModePending) { w(at(R() - 1, 1) + "\x1b[2K\x1b[0m"); return; }
    const cols = C();

    const searchHint = searchQuery
      ? chalk.white("[") + chalk.cyan.bold("/") + chalk.white("]") + " " + chalk.cyan.bold(searchQuery)
      : chalk.white("[") + chalk.cyan.bold("/") + chalk.white("]") + chalk.dim(" Search");

    const line =
      "  " + chalk.white("[") + chalk.cyan.bold("N") + chalk.white("]") + chalk.dim(" New Folder") +
      "    " + chalk.white("[") + chalk.cyan.bold("T") + chalk.white("]") + chalk.dim(" New File") +
      "    " + chalk.white("[") + chalk.cyan.bold("S") + chalk.white("]") + chalk.dim(" Sort: ") + chalk.cyan(lsSortLabel(currentSort)) +
      "    " + chalk.white("[") + chalk.cyan.bold("B") + chalk.white("]") + chalk.dim(" Bookmark") +
      "    " + searchHint;
    const vl = visibleLen(line);
    w(at(R() - 1, 1) + "\x1b[2K\x1b[0m" + line + (vl < cols ? " ".repeat(cols - vl) : ""));
  }

  function drawMoveConfirmBar(): void {
    if (!moveModePending) return;
    const cols = C();
    const line = chalk.hex("#FFA878").bold("  Move ") + chalk.white(moveModePending.label) +
      "  " + chalk.bgGreen.black.bold(" Y ") + chalk.white(" Move Here") +
      "  " + chalk.bgRed.white.bold(" Esc ") + chalk.white(" Cancel");
    const vl = visibleLen(line);
    w(at(R() - 1, 1) + "\x1b[2K\x1b[0m");
    w(at(R(), 1) + "\x1b[2K\x1b[0m" + line + (vl < cols ? " ".repeat(cols - vl) : ""));
  }

  function drawBottom(): void {
    if (statusMsg) { w(at(R(), 1) + "\x1b[2K\x1b[0m" + statusMsg); return; }
    if (moveModePending) { drawMoveConfirmBar(); return; }
    drawMiniBar();
    const cols = C();
    const ls = "  " + buildLeft();
    const rs = buildRight() ? buildRight() + "  " : "";
    const gap = Math.max(0, cols - visibleLen(ls) - visibleLen(rs));

    w(at(R(), 1) + "\x1b[2K\x1b[0m" + ls + " ".repeat(gap) + rs);
  }

  function showStatus(msg: string, isErr = false): void {
    if (statusTimer) clearTimeout(statusTimer);
    statusMsg = isErr ? chalk.red(msg) : chalk.green(msg);
    w(at(R(), 1) + "\x1b[2K\x1b[0m" + statusMsg);
    statusTimer = setTimeout(() => { statusMsg = ""; drawBottom(); statusTimer = null; }, 2000);
  }

  function drawContent(): void {
    const lw = effectiveListW();
    const start = NR() + 2; const p = pr(); const cWidth = cw(); const v = vis();
    let out = "";
    if (!entries.length) {
      const msg = searchQuery
        ? chalk.dim(`  no results for "`) + chalk.white(searchQuery) + chalk.dim('"')
        : chalk.dim("  (empty directory)");
      out += at(start, 1) + "\x1b[2K" + msg;
      for (let row = 1; row < v; row++) out += at(start + row, 1) + "\x1b[2K";
      w(out); return;
    }
    for (let row = 0; row < v; row++) {
      const fr = scrollTop + row;
      let visCount = 0; let line = " "; visCount += 1;
      for (let col = 0; col < p; col++) {
        const i = fr * p + col; if (i >= entries.length) break;
        const { name, isDir } = entries[i];
        const isCursor = i === selIdx;
        const isSel = selected.has(name);
        const hidden = name.startsWith(".");
        const itemAction = isItemActive(name);
        const gitStatus = gitStatuses.get(name);
        const dispName = searchQuery ? entries[i].name : displayName(name, isDir);
        const prefix = "  ";
        const availableSpace = lw - visCount;
        const maxNameW = Math.max(availableSpace - 2, 5);

        let truncDisp = dispName;
        if (dispName.length > maxNameW) {
          truncDisp = dispName.slice(0, maxNameW - 1) + "…";
        }

        const cell = (prefix + truncDisp).padEnd(cWidth, " ");
        if (visCount + cWidth > lw) break;

        if (isCursor && isSel) line += chalk.bgMagenta.white.bold(cell);
        else if (isCursor) line += chalk.bgWhite.black.bold(cell);
        else if (isSel) line += chalk.magenta.bold(cell);
        else if (itemAction) line += cellActionStyle(itemAction, cell, isDir, hidden);
        else if (isDir && isBookmarked(path.join(currentDir, name))) {
          line += hidden ? chalk.hex("#FFD580")(cell) : chalk.hex("#FFD580").bold(cell);
        } else if (gitStatus) {
          line += gitStatusColor(gitStatus)(cell);
        } else if (isDir) {
          line += hidden ? chalk.cyan(cell) : chalk.blue.bold(cell);
        } else {
          line += hidden ? chalk.gray(cell) : chalk.white(cell);
        }
        visCount += cWidth;
      }
      out += at(start + row, 1) + "\x1b[2K" + line + " ".repeat(Math.max(0, lw - visCount));
    }
    w(out);
  }

  function renderPreview(): void {
    if (!entries.length) {
      pvState.path = "";
      pvState.content = null;
      return;
    }

    if (!browseMode) {
      const targetPath = path.join(currentDir, entries[selIdx].name);
      updatePreview(pvState, targetPath);
    }

    const bIdx = browseMode ? browseIdx : undefined;
    if (isSplit()) {
      drawSplitPreview(pvState, NR(), effectiveListW(), bIdx);
    } else {
      drawOverlayPreview(pvState, NR(), bIdx);
    }
  }

  function render(): void { drawNavbar(NAV()); drawContent(); renderPreview(); drawBottom(); }
  function fullRedraw(): void { clearScreen(); adjustScroll(); render(); }

  function buildMultiClip(kind: "copy" | "cut"): MultiClip {
    const targets = getTargets();
    const items = targets.map(t => ({ srcPath: path.join(currentDir, t.name), srcName: t.name, isDir: t.isDir }));
    return { kind, srcPath: items[0].srcPath, srcName: items.length === 1 ? items[0].srcName : `${items.length} items`, isDir: items[0].isDir, items };
  }

  function doCopy(): void { const t = getTargets(); if (!t.length) return; setClipboard(buildMultiClip("copy") as any); selected.clear(); render(); }
  function doCut(): void { const t = getTargets(); if (!t.length) return; setClipboard(buildMultiClip("cut") as any); selected.clear(); render(); }

  function doPaste(): void {
    const cb = getClipboard() as any; if (!cb) { showStatus("  nothing in clipboard", true); return; }
    const items: { srcPath: string; srcName: string; isDir: boolean }[] = cb.items ?? [{ srcPath: cb.srcPath, srcName: cb.srcName, isDir: cb.isDir }];
    let errors = 0;
    for (const item of items) { const err = cb.kind === "copy" ? execCopy(item.srcPath, uniqueDest(currentDir, item.srcName)) : execMove(item.srcPath, uniqueDest(currentDir, item.srcName)); if (err) errors++; }
    if (cb.kind === "cut") clearClipboard(); selected.clear();
    if (errors > 0) showStatus(`  ${errors} error(s) during paste`, true);
    else showStatus(`  ${cb.kind === "copy" ? "Copied" : "Moved"}: ${items.length} item${items.length > 1 ? "s" : ""}`);
    gitStatusDir = ""; reload(); render();
  }

  function doMoveInit(): void {
    const targets = getTargets(); if (!targets.length) return;
    const items = targets.map(t => ({ srcPath: path.join(currentDir, t.name), srcName: t.name }));
    const label = items.length === 1 ? items[0].srcName : `${items.length} items`;
    moveModePending = { srcPaths: items.map(i => i.srcPath), srcNames: items.map(i => i.srcName), label };
    selected.clear(); clearClipboard(); fullRedraw();
  }

  function doMoveConfirm(): void {
    if (!moveModePending) return;
    const { srcPaths, srcNames } = moveModePending;
    let errors = 0;
    for (let i = 0; i < srcPaths.length; i++) { const err = execMove(srcPaths[i], uniqueDest(currentDir, srcNames[i])); if (err) errors++; }
    const label = moveModePending.label; moveModePending = null;
    if (errors > 0) showStatus(`  ${errors} error(s) during move`, true);
    else { const home = process.env.HOME ?? ""; showStatus(`  Moved: ${label}  →  ${currentDir.startsWith(home) ? "~" + currentDir.slice(home.length) : currentDir}`); }
    gitStatusDir = ""; reload(); fullRedraw();
  }

  function doRename(): void {
    if (!entries.length) return;
    if (selected.size > 1) { showStatus("  rename: select one item at a time", true); return; }
    const e = entries[selIdx]; const full = path.join(currentDir, e.name);
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showPopupInput(stdin, "Rename:", e.name, render,
      (newName) => {
        process.stdout.on("resize", onResize);
        if (!newName || newName === e.name) { fullRedraw(); stdin.on("data", onKey); return; }
        if (fs.existsSync(path.join(currentDir, newName))) { showStatus(`  '${newName}' already exists`, true); fullRedraw(); stdin.on("data", onKey); return; }
        const err = execRename(full, newName);
        if (err) showStatus("  Error: " + err, true); else showStatus(`  Renamed: ${e.name}  →  ${newName}`);
        selected.clear(); gitStatusDir = ""; reload(newName); fullRedraw(); stdin.on("data", onKey);
      },
      () => { process.stdout.on("resize", onResize); fullRedraw(); stdin.on("data", onKey); }
    );
  }

  function toggleHidden(): void {
    const prev = entries[selIdx]?.name; showHidden = !showHidden; entries = visible();
    selIdx = 0; scrollTop = 0;
    if (prev) { const idx = entries.findIndex(e => e.name === prev); if (idx >= 0) selIdx = idx; }
    adjustScroll(); refreshPreview(); render();
  }

  function openSearch(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    searchActive = true;
    showPopupInput(stdin, "Search:", searchQuery, render,
      (val) => {
        searchActive = false;
        process.stdout.on("resize", onResize); stdin.on("data", onKey);
        fullRedraw();
      },
      () => {
        searchActive = false; searchQuery = "";
        process.stdout.on("resize", onResize); stdin.on("data", onKey);
        fullRedraw();
      },
      (val) => {
        searchQuery = val;
        entries = searchQuery ? runSearch(searchQuery) : visible();
        selIdx = 0; scrollTop = 0; adjustScroll(); refreshPreview();
        render();
      }
    );
  }

  function showDeleteConfirm(): void {
    const targets = getTargets();
    if (!targets.length) return;
    const multi = targets.length > 1;
    const title = multi ? `TRASH ${targets.length} ITEMS?` : "TRASH ITEM?";

    process.stdout.removeListener("resize", onResize);
    stdin.removeListener("data", onKey);

    showPopupInput(stdin, title, null, render,
      () => {
        process.stdout.on("resize", onResize); stdin.on("data", onKey);
        let errors = 0;
        for (const t of targets) {
          try { moveToTrash(path.join(currentDir, t.name)); } catch { errors++; }
        }
        selected.clear();
        if (errors) showStatus(`  ${errors} error(s)`, true);
        gitStatusDir = "";
        reload();
        selIdx = Math.min(selIdx, Math.max(0, entries.length - 1));
        adjustScroll();
        fullRedraw();
      },
      () => {
        process.stdout.on("resize", onResize); stdin.on("data", onKey);
        fullRedraw();
      }
    );
  }

  function showEditorPicker(filePath: string, openFileCb?: (editor: string, file: string) => void): void {
    const cb = openFileCb ?? onOpenFile;
    const editors = getInstalledEditors();

    if (!editors.length) {
      showStatus("  no editors found", true);
      return;
    }

    if (editors.length === 1) {
      cb(editors[0], filePath);
      return;
    }

    let eSel = 0;
    const EW = Math.max(...editors.map(e => e.length)) + 4;

    function drawEditorPopup(): void {
      render();

      const cols = C();
      const rows = R();

      const popupW = Math.min(cols - 10, Math.max(50, editors.length * (EW + 1)));
      const popupH = 7;

      const startY = Math.floor((rows - popupH) / 2);
      const startX = Math.floor((cols - popupW) / 2);

      const borderCol = chalk.gray;
      const bgSpace = " ".repeat(popupW - 2);

      w(at(startY, startX) + borderCol("┏" + "━".repeat(popupW - 2) + "┓"));
      w(at(startY + 1, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + 2, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + 3, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + 4, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + 5, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + 6, startX) + borderCol("┗" + "━".repeat(popupW - 2) + "┛"));

      const header = " CHOOSE EDITOR ";
      w(
        at(startY + 1, startX + Math.floor((popupW - header.length) / 2)) +
        chalk.bold.white(header)
      );

      w(at(startY + 2, startX + 2) + chalk.dim("─".repeat(popupW - 4)));

      let editorLine = "";
      for (let i = 0; i < editors.length; i++) {
        const name = `  ${editors[i]}  `;
        if (i === eSel) {
          editorLine += chalk.bgWhite.black.bold(name) + " ";
        } else {
          editorLine += chalk.cyan(name) + " ";
        }
      }

      const lineX = startX + Math.floor((popupW - visibleLen(editorLine)) / 2);
      w(at(startY + 3, lineX) + editorLine);

      const fileLabel = `File: ${path.basename(filePath)}`;
      w(
        at(startY + 5, startX + Math.floor((popupW - fileLabel.length) / 2)) +
        chalk.dim(fileLabel)
      );
    }

    const onER = () => {
      drawEditorPopup();
    };

    process.stdout.removeListener("resize", onResize);
    process.stdout.on("resize", onER);

    stdin.removeListener("data", onKey);

    function onEditorKey(k: string): void {
      if (k === "\u0003") {
        stdin.removeListener("data", onEditorKey);
        process.stdout.removeListener("resize", onER);
        onQuit();
        return;
      }

      if (k === "\u001b") {
        stdin.removeListener("data", onEditorKey);
        process.stdout.removeListener("resize", onER);
        process.stdout.on("resize", onResize);
        stdin.on("data", onKey);
        fullRedraw();
        return;
      }

      if (k === "\r") {
        const chosen = editors[eSel];
        stdin.removeListener("data", onEditorKey);
        process.stdout.removeListener("resize", onER);
        cb(chosen, filePath);
        return;
      }

      if (k === "\u001b[C") {
        eSel = Math.min(editors.length - 1, eSel + 1);
      } else if (k === "\u001b[D") {
        eSel = Math.max(0, eSel - 1);
      }

      drawEditorPopup();
    }

    stdin.on("data", onEditorKey);

    drawEditorPopup();
  }

  function doMkdir(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showPopupInput(stdin, "New folder:", "", render,
      (name) => {
        process.stdout.on("resize", onResize);
        if (!name) { fullRedraw(); stdin.on("data", onKey); return; }
        const full = path.join(currentDir, name);
        if (fs.existsSync(full)) { showStatus(`  '${name}' already exists`, true); fullRedraw(); stdin.on("data", onKey); return; }
        try { fs.mkdirSync(full, { recursive: true }); reload(name); showStatus(`  Created folder: ${name}/`); fullRedraw(); }
        catch (e: any) { showStatus("  Error: " + e.message, true); fullRedraw(); }
        stdin.on("data", onKey);
      },
      () => { process.stdout.on("resize", onResize); fullRedraw(); stdin.on("data", onKey); }
    );
  }

  function doTouch(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showPopupInput(stdin, "New file:", "", render,
      (name) => {
        process.stdout.on("resize", onResize);
        if (!name) { fullRedraw(); stdin.on("data", onKey); return; }
        const full = path.join(currentDir, name);
        if (fs.existsSync(full)) { showStatus(`  '${name}' already exists`, true); fullRedraw(); stdin.on("data", onKey); return; }
        try { fs.mkdirSync(path.dirname(full), { recursive: true }); fs.writeFileSync(full, "", "utf8"); reload(name); showStatus(`  Created file: ${name}`); fullRedraw(); }
        catch (e: any) { showStatus("  Error: " + e.message, true); fullRedraw(); }
        stdin.on("data", onKey);
      },
      () => { process.stdout.on("resize", onResize); fullRedraw(); stdin.on("data", onKey); }
    );
  }

  function doSort(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showSortPicker("ls", currentSort, R() - 2,
      (result) => {
        currentSort = result; process.stdout.on("resize", onResize);
        const prev = entries[selIdx]?.name; entries = visible(); selIdx = 0;
        if (prev) { const idx = entries.findIndex(e => e.name === prev); if (idx >= 0) selIdx = idx; }
        adjustScroll(); refreshPreview(); fullRedraw(); stdin.on("data", onKey);
      },
      () => { process.stdout.on("resize", onResize); fullRedraw(); stdin.on("data", onKey); }
    );
  }

  function openLog(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showFileOpsLog(() => { enterAlt(); process.stdout.on("resize", onResize); clearScreen(); fullRedraw(); stdin.on("data", onKey); });
  }

  function doBookmarkToggle(): void {
    if (!entries.length) return;
    const entry = entries[selIdx];
    if (!entry.isDir) { showStatus("  bookmark: only directories can be bookmarked", true); return; }
    const fullPath = path.join(currentDir, entry.name);
    const result = toggleBookmark(fullPath);
    showStatus(result === "added" ? `  Bookmarked: ${entry.name}/` : `  Removed bookmark: ${entry.name}/`);
    render();
  }

  function openBookmarks(): void {
    process.stdout.removeListener("resize", onResize); stdin.removeListener("data", onKey);
    showBookmarkPicker(
      currentDir,
      (dir) => {
        try { currentDir = dir; process.chdir(currentDir); } catch { }
        selected.clear(); searchQuery = ""; searchActive = false; gitStatusDir = "";
        reload(); enterAlt(); process.stdout.on("resize", onResize); clearScreen(); fullRedraw(); stdin.on("data", onKey);
      },
      () => { enterAlt(); process.stdout.on("resize", onResize); clearScreen(); fullRedraw(); stdin.on("data", onKey); }
    );
  }

  function showVideoNotSupportedPopup(): void {
    function drawPopup(): void {
      render();
      const cols = C(); const rows = R();
      const msg = "Opening video files is not yet supported.";
      const popupW = Math.min(cols - 8, Math.max(msg.length + 6, 48));
      const popupH = 7;
      const startY = Math.floor((rows - popupH) / 2);
      const startX = Math.floor((cols - popupW) / 2);
      const borderCol = chalk.gray;
      const bgSpace = " ".repeat(popupW - 2);
      w(at(startY, startX) + borderCol("┏" + "━".repeat(popupW - 2) + "┓"));
      for (let r = 1; r < popupH - 1; r++) w(at(startY + r, startX) + borderCol("┃") + bgSpace + borderCol("┃"));
      w(at(startY + popupH - 1, startX) + borderCol("┗" + "━".repeat(popupW - 2) + "┛"));
      const header = " Video Not Supported ";
      w(at(startY + 1, startX + Math.floor((popupW - header.length) / 2)) + chalk.bold.yellow(header));
      w(at(startY + 2, startX + 2) + chalk.dim("─".repeat(popupW - 4)));
      w(at(startY + 3, startX + Math.floor((popupW - msg.length) / 2)) + chalk.white(msg));
      const okLabel = "  Press any key to dismiss  ";
      w(at(startY + 5, startX + Math.floor((popupW - okLabel.length) / 2)) + chalk.dim(okLabel));
    }
    const onPR = () => drawPopup();
    process.stdout.removeListener("resize", onResize);
    process.stdout.on("resize", onPR);
    stdin.removeListener("data", onKey);
    function onPopupKey(_k: string): void {
      stdin.removeListener("data", onPopupKey);
      process.stdout.removeListener("resize", onPR);
      process.stdout.on("resize", onResize);
      stdin.on("data", onKey);
      fullRedraw();
    }
    stdin.on("data", onPopupKey);
    drawPopup();
  }

  function onResize(): void { adjustScroll(); fullRedraw(); }

  function onKey(k: string): void {
    if (searchActive) return;

    if (browseMode) {
      if (k === "\u0003") { exitBrowse(); onQuit(); return; }
      if (k === "\u001b" || k === "q") {
        if (fehOpen) {
          closeImagePreview();
          fehOpen = false;
          exitBrowse();
          return;
        }
        exitBrowse();
        return;
      }
      if (k === "\u001b[A") { browseNavigate(-1); return; }
      if (k === "\u001b[B") { browseNavigate(1); return; }
      if (k === "\u001b[5~") { browseNavigate(-5); return; }
      if (k === "\u001b[6~") { browseNavigate(5); return; }
      if (k === "\t") { browseParent(); return; }
      if (k === "\r") { browseEnter(); return; }
      if (k === " ") { browseSelectDir(); return; }
      if (k === "o" && pvState.content?.kind === "text") { enterPreviewMode(); return; }
      return;
    }

    if (previewMode) {
      if (k === "\u0003") { exitPreviewMode(); onQuit(); return; }
      if (k === "\u001b" || k === "q") { exitPreviewMode(); return; }
      const pvW = isSplit() ? C() - effectiveListW() - 1 : C() - 2;
      const bodyW = Math.max(1, pvW - 5);
      const visH = isSplit() ? Math.max(1, R() - NR() - 3 - 1) : Math.max(1, OVERLAY_LINES - 1);
      const headerLines = getPreviewHeaderLength(pvState.content!);
      const bodyVisH = Math.max(1, visH - headerLines);
      if (k === "\u001b[A") { movePreviewCursor(pvState, -1, 0, bodyVisH, bodyW); renderPreview(); drawNavbar(NAV()); drawBottom(); return; }
      if (k === "\u001b[B") { movePreviewCursor(pvState, 1, 0, bodyVisH, bodyW); renderPreview(); drawNavbar(NAV()); drawBottom(); return; }
      if (k === "\u001b[D") { movePreviewCursor(pvState, 0, -1, bodyVisH, bodyW); renderPreview(); drawNavbar(NAV()); drawBottom(); return; }
      if (k === "\u001b[C") { movePreviewCursor(pvState, 0, 1, bodyVisH, bodyW); renderPreview(); drawNavbar(NAV()); drawBottom(); return; }
      return;
    }

    if (moveModePending) {
      if (k === "\u0003") { moveModePending = null; fullRedraw(); onQuit(); return; }
      if (k === "\u001b") { moveModePending = null; fullRedraw(); return; }
      if (k === "y" || k === "Y" || k === "\r") {
        if (k === "\r" && entries.length && entries[selIdx].isDir) {
          const target = path.join(currentDir, entries[selIdx].name);
          try {
            fs.readdirSync(target);
            currentDir = target;
            process.chdir(currentDir);
            gitStatusDir = "";
            reload();
            fullRedraw();
          } catch {
            showStatus("  cannot open directory", true);
          }
          return;
        }
        doMoveConfirm(); return;
      }
      if (k === "\t") { goParent(); return; }
      if (k === ".") { toggleHidden(); return; }
      if (k === "\u001b[5~" || k === "\u001b[6~") {
        const pvW = isSplit() ? C() - effectiveListW() - 1 : C() - 2;
        const visH = isSplit() ? Math.max(1, R() - NR() - 3 - 1) : Math.max(1, OVERLAY_LINES - 1);
        const headerLines = getPreviewHeaderLength(pvState.content!);
        const bodyVisH = Math.max(1, visH - headerLines);
        movePreviewCursor(pvState, k === "\u001b[5~" ? -5 : 5, 0, bodyVisH, Math.max(1, pvW - 5));
        renderPreview(); drawBottom(); return;
      }
      if (navigate(k)) render();
      return;
    }

    if (k === "\u0003") { onQuit(); return; }

    if (k === "h") { openLog(); return; }

    if (k === "\u001b") {
      if (searchQuery) { searchQuery = ""; searchActive = false; reload(); fullRedraw(); return; }
      if (getClipboard()) { clearClipboard(); render(); return; }
      if (selected.size > 0) { selected.clear(); render(); return; }
      onQuit(); return;
    }

    if (k === "/") { openSearch(); return; }

    if (k === "o") {
      if (cursorIsDir()) { enterBrowse(); return; }
      if (cursorIsImage()) { openImageWithFeh(pvState.path); return; }
      if (pvState.content?.kind === "text") { enterPreviewMode(); return; }
      return;
    }

    if (k === "s") { doSort(); return; }
    if (k === "n") { doMkdir(); return; }
    if (k === "t") { doTouch(); return; }
    if (k === "b") { doBookmarkToggle(); return; }
    if (k === "\x02") { openBookmarks(); return; }
    if (k === "p") { togglePreviewPref(); fullRedraw(); return; }
    if (k === "\t") { goParent(); return; }
    if (k === " ") { toggleSelect(); render(); return; }
    if (k === "a") { selectAll(); render(); return; }
    if (k === "c") { doCopy(); return; }
    if (k === "x") { doCut(); return; }
    if (k === "v") { doPaste(); return; }
    if (k === "r") { doRename(); return; }
    if (k === "m") { doMoveInit(); return; }
    if (k === ".") { toggleHidden(); return; }
    if (k === "d" || k === "D") { if (entries.length) showDeleteConfirm(); return; }

    if (k === "\u001b[5~" || k === "\u001b[6~") {
      const pvW = isSplit() ? C() - effectiveListW() - 1 : C() - 2;
      const visH = isSplit() ? Math.max(1, R() - NR() - 3 - 1) : Math.max(1, OVERLAY_LINES - 1);
      const headerLines = getPreviewHeaderLength(pvState.content!);
      const bodyVisH = Math.max(1, visH - headerLines);
      movePreviewCursor(pvState, k === "\u001b[5~" ? -5 : 5, 0, bodyVisH, Math.max(1, pvW - 5));
      renderPreview(); drawBottom(); return;
    }

    if (k === "\r") {
      if (!entries.length) return;

      const sel = entries[selIdx];

      const fullPath = path.resolve(currentDir, sel.name);

      if (sel.isDir) {
        try {
          fs.accessSync(fullPath, fs.constants.R_OK);

          currentDir = fullPath;
          process.chdir(currentDir);

          selected.clear();
          searchQuery = "";
          searchActive = false;
          gitStatusDir = "";

          pvState.path = "";
          pvState.content = null;

          reload();
          fullRedraw();
        } catch {
          showStatus("  cannot open directory", true);
        }
        return;
      }

      const ext = path.extname(fullPath).slice(1).toLowerCase();
      if (IMAGE_EXTS.has(ext)) {
        openImageWithFeh(fullPath);
        return;
      }
      if (VIDEO_EXTS.has(ext)) {
        showVideoNotSupportedPopup();
        return;
      }

      showEditorPicker(fullPath);
      return;
    }

    if (navigate(k)) render();
  }

  process.stdout.on("resize", onResize);
  if (stdin.isTTY) stdin.setRawMode(true); stdin.resume(); stdin.setEncoding("utf8"); stdin.on("data", onKey);
  refreshGitStatuses();
  reload(); clearScreen(); render();
}