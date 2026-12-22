import { Channel, invoke } from "@tauri-apps/api/core";
import { message } from "@tauri-apps/plugin-dialog";
import { createContext, useEffect, useRef, useState } from "react";
import { Event } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { applyPatches, Patch } from "immer";

import { commands, type File, type VfsPath } from "./bindings";

/// What a generated command resolves to; its bindings spell the union out.
export type Result<T, E> =
  { status: "ok"; data: T } | { status: "error"; error: E };

/// Settle a typed `commands.X(...)` promise into `{ ok: T } | { err: string }`.
/// tauri-specta's generated commands return `Result<T, string>` on user
/// errors but RE-THROW `Error` instances (transport failure, webview gone,
/// etc.). Both helpers here funnel through this so the wrappers below have
/// a single error-handling surface.
async function settle<T>(
  promise: Promise<Result<T, string>>,
): Promise<{ ok: T } | { err: string }> {
  try {
    const result = await promise;
    if (result.status === "error") return { err: result.error };
    return { ok: result.data };
  } catch (e) {
    return {
      err: e instanceof Error ? e.message : String(e),
    };
  }
}

/// Wrap a typed `commands.X(...)` call: on error, show a popup; return the
/// data on success or `null` on failure. Use for fire-and-handle: call sites
/// that don't otherwise inspect the return.
export const safe = async <T>(
  promise: Promise<Result<T, string>>,
): Promise<T | null> => {
  const r = await settle(promise);
  if ("err" in r) {
    await message(r.err, { kind: "error", title: "Error" });
    return null;
  }
  return r.ok;
};

/// Wrap a typed `commands.X(...)` call and return its error as a string
/// instead of popping up a toast. Use this when the caller wants to render
/// the error inline (e.g. inside a dialog form). Returns `null` on success.
export const tryRun = async <T>(
  promise: Promise<Result<T, string>>,
): Promise<string | null> => {
  const r = await settle(promise);
  return "err" in r ? r.err : null;
};

/// Wrap a typed `commands.X(...)` call: on error, log and return `null`. Use
/// for non-critical commands where the user shouldn't be interrupted.
export const safeSilent = async <T>(
  promise: Promise<Result<T, string>>,
): Promise<T | null> => {
  const r = await settle(promise);
  if ("err" in r) {
    console.error(r.err);
    return null;
  }
  return r.ok;
};

/// Unwrap a typed `commands.X(...)` call: throw on error, return data on
/// success. Use when the caller needs the data and is happy to let an
/// outer try/catch handle the error.
export const unwrap = async <T>(
  promise: Promise<Result<T, string>>,
): Promise<T> => {
  const r = await settle(promise);
  if ("err" in r) throw new Error(r.err);
  return r.ok;
};

/// Invoke a command taking `RawArgs` (`src-tauri/src/common.rs`): its JSON
/// arguments and `data` travel as one raw body, a `u32` length of the JSON
/// first.
async function invokeRaw<T>(
  cmd: string,
  args: object,
  data: Uint8Array,
): Promise<Result<T, string>> {
  const json = new TextEncoder().encode(JSON.stringify(args));
  const body = new Uint8Array(4 + json.length + data.length);
  new DataView(body.buffer).setUint32(0, json.length, true);
  body.set(json, 4);
  body.set(data, 4 + json.length);
  try {
    return { status: "ok", data: await invoke<T>(cmd, body) };
  } catch (e) {
    if (e instanceof Error) throw e;
    return { status: "error", error: e as string };
  }
}

/// The commands that carry bytes; their generated bindings take no
/// parameters.
export const rawCommands = {
  writeFile: (path: VfsPath, data: Uint8Array) =>
    invokeRaw<File>("write_file", { path }, data),
  terminalWrite: (handle: number, data: Uint8Array) =>
    invokeRaw<null>("terminal_write", { handle }, data),
  dndDragOut: (image: Uint8Array) =>
    invokeRaw<boolean>("dnd_drag_out", {}, image),
};

/// `unwrap` for a command returning `RawBytes` (`read_file`,
/// `read_file_range`): its result arrives as an `ArrayBuffer`.
export const unwrapBytes = async (
  promise: Promise<Result<unknown, string>>,
): Promise<Uint8Array> =>
  new Uint8Array((await unwrap(promise)) as ArrayBuffer);

// Dynamic-name escape hatches. Prefer the typed wrappers above; these
// stringly-typed shims exist for call sites that compute the command name at
// runtime (command-palette `cmd_<id>` dispatch, context menus) where TS can't
// statically narrow the args anyway.

export const safeCommand = async (
  command: string,
  args: object = {},
): Promise<void> => {
  try {
    await invoke(command, { ...args });
  } catch (e) {
    await message(String(e), { kind: "error", title: "Error" });
  }
};

export const tryCommand = async (
  command: string,
  args: object = {},
): Promise<string | null> => {
  try {
    await invoke(command, { ...args });
    return null;
  } catch (e) {
    return String(e);
  }
};

export const safeCommandSilent = async (
  command: string,
  args: object = {},
): Promise<void> => {
  try {
    await invoke(command, { ...args });
  } catch (e) {
    console.error(e);
  }
};

export type ChangePayload<T> = {
  state?: T;
  patch?: Patch[];
  version: number;
};

export const TerminalData = createContext({});

export function deepUpdate(original: any, received: any): any {
  if (
    original === null ||
    received === null ||
    Array.isArray(original) !== Array.isArray(received) ||
    typeof original !== typeof received
  ) {
    return received;
  }

  let isChanged = false;
  let ret;
  if (Array.isArray(original)) {
    if (original.length !== received.length) {
      return received;
    }

    const result = Array(original.length);
    for (let i = 0; i < original.length; i++) {
      result[i] = deepUpdate(original[i], received[i]);
      isChanged = isChanged || result[i] !== original[i];
    }

    ret = isChanged ? result : original;
  } else if (typeof original === "object") {
    // Only received's keys survive — a key absent from received was
    // removed, not set to undefined (map-entry removals in full-state
    // payloads must actually delete, or Object.values grows holes).
    const keys = Object.keys(received);
    isChanged = keys.length !== Object.keys(original).length;

    const result: Record<string, any> = {};
    for (const key of keys) {
      result[key] = deepUpdate(original[key], received[key]);
      isChanged = isChanged || result[key] !== original[key];
    }
    ret = isChanged ? result : original;
  } else {
    ret = received;
  }

  return ret;
}

export const useRemoteState = <T>(
  event_name: string,
  deps: any[] = [],
): T | null => {
  const version = useRef<number | null>(null);
  const [state, setState] = useState<T | null>(null);

  useEffect(() => {
    const appWindow = getCurrentWebviewWindow();
    const listenPromise = appWindow.listen(
      `update:${event_name}`,
      (event: Event<ChangePayload<T>>) => {
        // State is serialized, so we perform a "deep" update (diff), updating
        // only the changed parts of the current state. This is to avoid losing
        // the reference to the state object, which would cause a re-render of
        // the entire component tree.
        setState((s) => {
          let ret: T | null = s;
          if (event.payload.patch) {
            if (
              version.current !== null &&
              event.payload.version === version.current + 1
            ) {
              version.current = event.payload.version;
              ret = applyPatches(s as any, event.payload.patch) as T;
            } else if (version.current !== null) {
              // this should never happen, but just in case
              console.warn("version mismatch, requesting full state...");
              invoke("ping", { name: event_name }).catch(() => {});
              ret = s;
            }
          } else {
            version.current = event.payload.version;
            ret = deepUpdate(s, event.payload.state!);
          }
          return ret;
        });
      },
    );
    listenPromise.then(() =>
      invoke("ping", { name: event_name }).catch(() => {}),
    );
    return () => {
      listenPromise.then((unlisten) => unlisten());
    };
  }, deps);

  // @ts-expect-error debug helper
  window.__NEWT_STATE = window.__NEWT_STATE ?? {};
  // @ts-expect-error debug helper
  window.__NEWT_STATE[event_name] = state;

  return state;
};

export type DataCallback = (data: Uint8Array) => void;

type TerminalDataListener = {
  messages: Uint8Array[];
  listener?: DataCallback;
  disconnected?: boolean;
};

export type TerminalDataState = {
  [handle: string]: TerminalDataListener;
};

export const useTerminalData = (deps: any[] = []): any => {
  const state = useRef<TerminalDataState>({});

  useEffect(() => {
    // Each message is a little-endian `u32` terminal handle, then output.
    const channel = new Channel<unknown>((message) => {
      const frame = message as ArrayBuffer;
      const handle = new DataView(frame).getUint32(0, true);
      const data = new Uint8Array(frame, 4);
      if (!(handle in state.current)) {
        state.current[handle] = { messages: [], listener: undefined };
      }
      const cur = state.current[handle];
      if (!cur.disconnected) {
        if (cur.listener) {
          cur.listener(data);
        } else {
          cur.messages.push(data);
        }
      }
    });
    safeSilent(commands.attachTerminalOutput(channel));
    return () => {
      channel.onmessage = () => {};
    };
  }, deps);

  return state.current;
};

export const registerTerminalDataHandler = (
  context: TerminalDataState,
  handle: number,
  listener: DataCallback,
): (() => void) => {
  if (!(handle in context)) {
    context[handle] = { messages: [], listener: listener };
  } else {
    if (context[handle].listener) {
      throw new Error("cannot have more than one listener per terminal");
    }
    context[handle].listener = listener;
    while (context[handle].messages.length > 0) {
      listener(context[handle].messages.shift()!);
    }
  }
  return () => {
    context[handle].disconnected = true;
  };
};
