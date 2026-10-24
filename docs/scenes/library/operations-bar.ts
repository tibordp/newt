import { mb, operation } from "../builders";
import { docsColumns } from "../demo";
import type { Scene } from "../types";
import pack from "./pack-to-s3";

/// Four operations in the background: a copy stopped on a conflict and a
/// failed move at the front, a pack and a delete getting on behind them.
const state = structuredClone(pack.window === "main" ? pack.state : null)!;
state.operations = Object.fromEntries(
  [
    operation({
      id: 3,
      position: -2,
      kind: "copy",
      description: "Copying 12 item(s) to /Volumes/Backup/newt",
      status: "waiting_for_input",
      total_bytes: mb(48.2),
      bytes_done: mb(31.7),
      issue: {
        issue_id: 1,
        kind: "AlreadyExists",
        message: "File already exists: README.md",
        detail: null,
        actions: ["skip", "overwrite"],
      },
    }),
    operation({
      id: 1,
      position: 1,
      kind: "pack",
      description:
        "Packing 1 item(s) to s3://demo.backup/newt/newt-agents-2026-07-28.tar.zst",
      total_bytes: mb(108.62),
      bytes_done: mb(26.61),
    }),
    operation({
      id: 2,
      position: 2,
      kind: "delete",
      description: "Deleting 3 item(s)",
      total_items: 2140,
      items_done: 1312,
    }),
    operation({
      id: 4,
      position: -1,
      kind: "move",
      description: "Moving 2 item(s) to /srv/releases",
      status: "failed",
      error: "Permission denied (os error 13)",
    }),
  ].map((op) => [String(op.id), { ...op, backgrounded: true }]),
);
state.foreground_operation_id = null;

const scene: Scene = {
  description:
    "Operations in the background: a conflict and a failure at the front of the bar",
  size: { width: 1200, height: 768 },
  ...docsColumns(1200),
  window: "main",
  state,
};

export default scene;
