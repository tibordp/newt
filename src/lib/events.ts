/// Whether `e` happened inside `root` in the page. React bubbles an event
/// up the component tree it was rendered from, portals included, so a
/// handler on a container also hears events from the menus and popovers
/// it renders, which the page holds elsewhere.
export function ownsEvent(
  root: Element | null | undefined,
  e: { target: EventTarget | null },
): boolean {
  return !!root && e.target instanceof Node && root.contains(e.target);
}

/// The text selected where `e` was pressed: in the dialog holding its
/// target, or else in the target itself. Empty when there is none.
export function selectedTextAt(e: { target: EventTarget | null }): string {
  const selection = window.getSelection();
  if (!selection || !(e.target instanceof Element)) return "";
  const root = e.target.closest('[role="dialog"]') ?? e.target;
  return root.contains(selection.anchorNode) ? selection.toString() : "";
}
