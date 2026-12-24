import type { CopyMoveDefaults, CopyOptions } from "../../lib/bindings";

type Toggle = keyof CopyMoveDefaults;

// Which toggles the runtime state remembers is decided by the Rust
// `CopyMoveDefaults` struct; the explicit object keeps this in step with it.
const REMEMBERED: Record<Toggle, true> = {
  preserve_timestamps: true,
  preserve_permissions: true,
  ownership_by_name: true,
  preserve_owner: true,
  preserve_group: true,
  preserve_xattrs: true,
  preserve_acl: true,
  preserve_streams: true,
  preserve_hard_links: true,
  preserve_sparse: true,
  preserve_object_metadata: true,
  preserve_object_tags: true,
  preserve_object_access: true,
};
const TOGGLES = Object.keys(REMEMBERED) as Toggle[];

/** What to remember of the toggles changed since the dialog opened with
 *  `defaults`: the value, or null to go back to following `stock`. The rest
 *  keep what is remembered of them, since `stock` differs between
 *  filesystems and says nothing about a choice made on another one. */
export function changedToggles(
  options: CopyOptions,
  defaults: CopyOptions,
  stock: CopyOptions,
): [Toggle, boolean | null][] {
  return TOGGLES.filter((key) => options[key] !== defaults[key]).map((key) => [
    key,
    options[key] === stock[key] ? null : (options[key] ?? null),
  ]);
}

/** Whether a remembered toggle that lives behind the fold differs from
 *  what it is until changed. */
export function advancedToggleRemembered(
  defaults: CopyOptions,
  stock: CopyOptions,
): boolean {
  return TOGGLES.some(
    (key) =>
      key !== "preserve_timestamps" &&
      key !== "preserve_permissions" &&
      defaults[key] !== stock[key],
  );
}
