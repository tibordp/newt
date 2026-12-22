// Mode bits forced on and off; a bit in neither is left as each file has it.
export type ModeBits = { set: number; clear: number };

// The mode bits Apply sends. A recursive change gives the whole tree the
// permissions shown, unless only the ownership was edited; otherwise just the
// bits that were changed go out.
export function modeToApply(
  initial: ModeBits,
  shown: ModeBits,
  options: { recursive: boolean; ownershipChanged: boolean },
): ModeBits {
  const edited = shown.set !== initial.set || shown.clear !== initial.clear;
  if (options.recursive && (edited || !options.ownershipChanged)) return shown;
  return {
    set: shown.set & ~initial.set,
    clear: shown.clear & ~initial.clear,
  };
}
