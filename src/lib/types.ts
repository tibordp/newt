/// Re-exports of types that flow over IPC. The canonical definitions live in
/// `bindings.ts` (generated from Rust by tauri-specta); this module exists so
/// non-IPC code can import them without coupling to the generated path.
export type {
  PaneBreadcrumb,
  HistoryEntryView,
  HotPathCategory,
  HotPathEntry,
  VfsPath,
  VfsTarget,
} from "./bindings";

/// Rust sends every field of the values it pushes; the bindings make those
/// optional that it accepts being left out, as in a file it reads.
export const complete = <T extends object>(value: T) => value as Required<T>;
