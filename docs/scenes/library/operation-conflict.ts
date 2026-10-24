import type { Scene } from "../types";
import bar from "./operations-bar";
import { docsColumns } from "../demo";

/// operations-bar with the copy's conflict brought up: its answers with
/// their letters, and Next Operation for the others.
const state = structuredClone(bar.window === "main" ? bar.state : null)!;
state.operations["3"] = {
  ...state.operations["3"]!,
  backgrounded: false,
  issue: {
    ...state.operations["3"]!.issue!,
    actions: [
      "skip",
      "overwrite",
      "overwrite_if_newer",
      "overwrite_if_size_differs",
      "overwrite_if_size_or_date_differs",
    ],
  },
};
state.foreground_operation_id = 3;

const scene: Scene = {
  size: bar.size,
  ...docsColumns(bar.size.width),
  window: "main",
  description:
    "A copy's conflict in its dialog, each answer on a letter, with Next Operation for the others",
  state,
};

export default scene;
