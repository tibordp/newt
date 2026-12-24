import { useEffect, useRef, useState } from "react";

import { commands } from "../../../lib/bindings";
import { Result, tryRun } from "../../../lib/ipc";
import { UserCommandEntry } from "../../../lib/preferences";
import { withoutKey } from "./template";

/// Save `entry` over the user command at `index`, or as a new one. The
/// shortcut of `entry` runs one command, so any other gives it up.
export async function saveCommand(
  list: UserCommandEntry[],
  index: number | null,
  entry: UserCommandEntry,
): Promise<string | null> {
  if (entry.key) {
    const freed = withoutKey(list, entry.key, index);
    for (const [i, other] of freed.entries()) {
      if (other === list[i]) continue;
      const failure = await tryRun(commands.updateUserCommandEntry(i, other));
      if (failure !== null) return failure;
    }
  }
  return tryRun(
    index === null
      ? commands.addUserCommandEntry(entry, null)
      : commands.updateUserCommandEntry(index, entry),
  );
}

/// The user commands, and changes to them. A change shows at once: the
/// settings come back with it only after it is written.
export function useCommandList(saved: UserCommandEntry[]) {
  const [held, setHeld] = useState<UserCommandEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const list = held ?? saved;
  const latest = useRef(list);
  latest.current = list;
  const writing = useRef(0);
  const last = useRef<Promise<unknown>>(Promise.resolve());

  // Settings that come in once nothing is being written have it all.
  useEffect(() => {
    if (writing.current === 0) setHeld(null);
  }, [saved]);

  // One at a time: each names a command by its place in the list the one
  // before it left.
  const write = (
    next: UserCommandEntry[],
    call: () => Promise<Result<null, string>>,
  ) => {
    latest.current = next;
    setHeld(next);
    writing.current += 1;
    last.current = last.current.then(async () => {
      const failure = await tryRun(call());
      writing.current -= 1;
      setError(failure);
      if (failure !== null) setHeld(null);
    });
  };

  const update = (index: number, entry: UserCommandEntry) => {
    const next = [...latest.current];
    next[index] = entry;
    write(next, () => commands.updateUserCommandEntry(index, entry));
  };

  /// A shortcut runs one command, so the others give up `entry`'s.
  const takeKey = (entry: UserCommandEntry, keeper: number | null) => {
    if (!entry.key) return;
    const before = latest.current;
    withoutKey(before, entry.key, keeper).forEach((other, i) => {
      if (other !== before[i]) update(i, other);
    });
  };

  return {
    list,
    error,
    /// The list with every change so far, before React has rendered it.
    current: () => latest.current,
    update(index: number, entry: UserCommandEntry) {
      if (entry.key !== latest.current[index]?.key) takeKey(entry, index);
      update(index, entry);
    },
    /// Returns where it went.
    add(entry: UserCommandEntry, at: number = latest.current.length): number {
      takeKey(entry, null);
      const next = [...latest.current];
      const last = at >= next.length;
      next.splice(at, 0, entry);
      write(next, () => commands.addUserCommandEntry(entry, last ? null : at));
      return at;
    },
    remove(index: number) {
      write(
        latest.current.filter((_, i) => i !== index),
        () => commands.removeUserCommandEntry(index),
      );
    },
    move(from: number, to: number) {
      const next = [...latest.current];
      next.splice(to, 0, ...next.splice(from, 1));
      write(next, () => commands.moveUserCommandEntry(from, to));
    },
  };
}
