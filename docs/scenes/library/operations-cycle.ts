import { docsColumns } from "../demo";
import type { Scene } from "../types";
import bar from "./operations-bar";

/// operations-bar with the pack brought back by Show Next Operation: its
/// dialog up and the others muted in the bar.
const state = structuredClone(bar.window === "main" ? bar.state : null)!;
state.operations["1"] = {
  ...state.operations["1"]!,
  backgrounded: false,
};
state.foreground_operation_id = 1;

const scene: Scene = {
  size: bar.size,
  ...docsColumns(bar.size.width),
  window: "main",
  description:
    "An operation brought back from the bar, its dialog up and the others muted in the bar",
  state,
};

export default scene;
