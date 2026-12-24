import { useCallback, useEffect, useRef, useState } from "react";

import {
  commands,
  type CommandPreview,
  type PaneHandle,
  type PreviewTarget,
} from "../../../lib/bindings";
import { safeSilent } from "../../../lib/ipc";

export type Previews = {
  target: PreviewTarget;
  /// By command line.
  of: Map<string, CommandPreview>;
};

/// What each of `runs` would run as in the pane. While they change the
/// latest are asked for once the previous are here, which until then are
/// what this returns.
export function usePreviews(
  paneHandle: PaneHandle,
  runs: string[],
): Previews | null {
  const [previews, setPreviews] = useState<Previews | null>(null);
  const wanted = useRef<string[]>([]);
  const asking = useRef(false);

  const ask = useCallback(async () => {
    if (asking.current) return;
    asking.current = true;
    let asked: string[] | null = null;
    while (asked !== wanted.current) {
      asked = wanted.current;
      const result = await safeSilent(
        commands.previewUserCommands(paneHandle, asked),
      );
      if (result) {
        setPreviews({
          target: result.target,
          of: new Map(asked.map((run, i) => [run, result.commands[i]])),
        });
      }
    }
    asking.current = false;
  }, [paneHandle]);

  const key = JSON.stringify(runs);
  useEffect(() => {
    wanted.current = JSON.parse(key);
    void ask();
  }, [key, ask]);

  return previews;
}
