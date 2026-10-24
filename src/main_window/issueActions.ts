import type { IssueAction, IssueKind } from "../lib/bindings";

export const ACTION_LABELS: Record<IssueAction, string> = {
  skip: "Skip",
  overwrite: "Overwrite",
  merge: "Merge",
  overwrite_if_newer: "Overwrite if newer",
  overwrite_if_size_differs: "Overwrite if size differs",
  overwrite_if_size_or_date_differs: "Overwrite if size or date differs",
  retry: "Retry",
  delete_permanently: "Delete Permanently",
};

/// Conditional overwrites, offered from a menu on the Overwrite button.
export const OVERWRITE_VARIANTS: IssueAction[] = [
  "overwrite_if_newer",
  "overwrite_if_size_differs",
  "overwrite_if_size_or_date_differs",
];

/// Answers the copy/move dialog can give to conflicts up front.
export const CONFLICT_RESOLUTIONS: IssueAction[] = [
  "skip",
  "overwrite",
  ...OVERWRITE_VARIANTS,
];

/// How an answer reads for an issue: a folder is replaced, not overwritten.
export function actionLabel(action: IssueAction, kind: IssueKind): string {
  if (action === "overwrite" && kind === "FolderExists") return "Replace";
  return ACTION_LABELS[action] ?? action;
}

/// The letter that answers with `action` in the progress dialog. Unique
/// within any one issue's answers: Replace is a folder's Overwrite, and
/// Retry is never offered beside it.
export function actionKey(action: IssueAction, kind: IssueKind): string {
  switch (action) {
    case "skip":
      return "s";
    case "overwrite":
      return kind === "FolderExists" ? "r" : "o";
    case "merge":
      return "m";
    case "overwrite_if_newer":
      return "n";
    case "overwrite_if_size_differs":
      return "z";
    case "overwrite_if_size_or_date_differs":
      return "t";
    case "retry":
      return "r";
    case "delete_permanently":
      return "d";
  }
}
